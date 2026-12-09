//! Native owner of the application control session. No initialization on load.
//! Register writes use the existing admitted executors, not the upstream mode loop.
#[cfg(test)]
#[path = "performance_contract_checks.rs"]
mod performance_contract_checks;
#[path = "startup_factory_mode.rs"]
mod startup_factory_mode;
#[path = "battery_policy.rs"]
mod battery_policy;
#[path = "tuning.rs"]
mod tuning;
use super::platform::{ac_online, check_conflicts, gm7tg0m_identity, OperationLock};
use crate::native_admission as admission;
use openrevo_core::driver::wmi_ec as ec;
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    fs::OpenOptions,
    io::Write,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::PathBuf,
};
pub use tuning::{FanPoint, TuningProfile, TuningSnapshot};
// Validated at the existing per-field checks, then serialized only at the
// native command/audit boundary. Reuse the native profile's fan-point type.
#[derive(Serialize)]
struct DeclaredProfileRequest {
    pl1: u64,
    pl2: u64,
    temperature: u64,
    custom_fans: bool,
    cpu_curve: Vec<openrevo_core::system::config::FanCurvePoint>,
    gpu_curve: Vec<openrevo_core::system::config::FanCurvePoint>,
}

#[path = "tuning_editor.rs"]
mod tuning_editor;
pub use tuning_editor::TuningEditor;
pub(crate) use tuning_editor::{tuning_command, TuningCommand};
#[cfg(test)]
pub(super) use tuning_editor::project_unverified_tuning;
#[path = "gpu_mode.rs"]
mod gpu_mode;
pub use gpu_mode::GpuControl;
#[path = "desktop.rs"]
mod desktop;
pub(super) use desktop::query as query_state;
pub use desktop::DesktopState;
#[path = "camera.rs"]
mod camera;
pub use camera::Camera;
#[path = "telemetry_hal.rs"]
mod telemetry_hal;
// The actor and panel lifetime workers share this append-only journal.
#[derive(Default)]
struct AuditState {
    sequence: u64,
    repeated: std::collections::HashMap<String, (Value, std::time::Instant, u32)>,
}
static AUDIT_WRITE: std::sync::OnceLock<std::sync::Mutex<AuditState>> = std::sync::OnceLock::new();

#[cfg(test)]
mod journal_tests {
    use super::*;
    #[test]
    fn audit_journal_bounds_rotation_and_omits_reply_payloads() {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let root = manifest.ancestors().nth(3).unwrap()
            .join("evidence/rc-108-lighting-diagnostics")
            .join(format!("audit-fixture-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        for index in 0..14 {
            HardwareSession::audit_at(&root, "fixture", json!({"index":index,"text":"x".repeat(300_000)})).unwrap();
        }
        HardwareSession::audit_at(&root, "receipt", json!({"outcome":"Unknown","message":"send failed",
            "payload":{"Maintenance":{"Report":"DO-NOT-DUPLICATE".repeat(1000)}}})).unwrap();
        for _ in 0..20 {
            HardwareSession::audit_at(&root, "resident.display-policy.failed", json!({"error":"same"})).unwrap();
        }
        HardwareSession::audit_at(&root, "resident.display-policy.failed", json!({"error":"changed"})).unwrap();
        let paths: Vec<_> = std::fs::read_dir(&root).unwrap().map(|entry| entry.unwrap().path()).collect();
        assert_eq!(paths.len(),4);
        for path in &paths { assert!(std::fs::metadata(path).unwrap().len() <= 1024*1024); }
        let text = std::fs::read_to_string(root.join("hardware-audit.jsonl")).unwrap();
        assert!(!text.contains("DO-NOT-DUPLICATE"));
        let events: Vec<Value> = text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        let reply = events.iter().find(|event| event["operation"] == "receipt").unwrap();
        assert_eq!(reply["state"]["message"],"send failed");
        assert_eq!(reply["state"]["payloadGroups"],json!(["Maintenance"]));
        let failures: Vec<_> = events.iter().filter(|event| event["operation"] == "resident.display-policy.failed").collect();
        assert_eq!(failures.len(),2);
        assert_eq!(failures[1]["suppressed"],19);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ControlState {
    pub project: u8,
    pub fan_clamp: u8,
    pub platform: u8,
    pub support1: u8,
    pub support2: u8,
    pub power_status: u8,
}
impl ControlState {
    fn read() -> Result<Self, String> {
        // Only shared identity, capability, fan and power fields belong here.
        // Battery registers are read separately even on the same EC transport.
        let bytes = ec::wmi_batch_read_ec_checked(&[
            ec::ADDR_PROJECT_ID, ec::ADDR_FAN_BOOST_CLAMP, ec::ADDR_PLATFORM_REAL_ID,
            ec::ADDR_SUPPORT_BYTE1, ec::ADDR_SUPPORT_BYTE2, 1996,
        ])
        .map_err(|address| format!("硬件读取失败 {address:#06x}"))?;
        let [project, fan_clamp, platform, support1, support2, power_status] = bytes[..] else {
            return Err("硬件读取失败：控制快照长度无效".into());
        };
        let state = Self { project, fan_clamp, platform, support1, support2, power_status };
        state.validate()?;
        Ok(state)
    }

    fn validate(&self) -> Result<(), String> {
        if matches!(self.project, 0 | 255) {
            return Err(format!("EC 项目无效：{}", self.project));
        }
        if matches!(self.platform, 4 | 5) {
            return Err(format!("平台覆盖状态不允许普通控制：{}", self.platform));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PerformanceState {
    tables: Vec<u8>,
    latch: u8,
    ap: u8,
    index: u8,
    silent: u8,
    custom: u8,
    isolated: u8,
    ramp: u8,
    clamp: u8,
    trigger: u8,
}
impl PerformanceState {
    fn read() -> Result<Self, String> {
        let mut addresses: Vec<u16> = (3840..3936).collect();
        addresses.extend([1990, 1857, 1963, 1115, 1798, 1989, 1927, 1873, 1895]);
        let mut tables = ec::wmi_batch_read_ec_checked(&addresses)
            .map_err(|address| format!("硬件读取失败 {address:#06x}"))?;
        let [latch, ap, index, silent, custom, isolated, ramp, clamp, trigger] = tables[96..]
        else {
            unreachable!("one byte per EC address")
        };
        tables.truncate(96);
        Ok(Self {
            tables,
            latch,
            ap,
            index,
            silent,
            custom,
            isolated,
            ramp,
            clamp,
            trigger,
        })
    }
    pub fn mode(&self, root: Option<&ControlState>) -> u8 {
        Self::decode_mode(
            self.custom,
            self.clamp,
            self.index,
            self.isolated,
            root.map(|r| (r.project, r.platform)),
        )
    }
    fn decode_mode(
        custom: u8,
        clamp: u8,
        index: u8,
        isolated: u8,
        project: Option<(u8, u8)>,
    ) -> u8 {
        if gm7tg0m_identity() && project == Some((16, 7)) && custom == 0 && index == 16 {
            match (clamp & !64, isolated) {
                (160, 0) => return 1,
                (0, 0 | 128) => return 2,
                (16, 0) => return 3,
                _ => {}
            }
        }
        admission::decode_classic_mode(custom, clamp, index)
    }
    fn read_mode(root: Option<&ControlState>) -> Option<u8> {
        let bytes = ec::wmi_batch_read_ec_checked(&[
            ec::ADDR_CUSTOM_MODE, ec::ADDR_FAN_BOOST_CLAMP, ec::ADDR_MODE_INDEX, ec::ADDR_FAN_ISOLATED,
        ]).ok()?;
        let [custom, clamp, index, isolated] = <[u8; 4]>::try_from(bytes).ok()?;
        Some(Self::decode_mode(
            custom, clamp, index, isolated, root.map(|r| (r.project, r.platform)),
        ))
    }
    fn matches(&self, other: &Self) -> bool {
        self.tables == other.tables
            && self.latch == other.latch
            && self.ap == other.ap
            && self.index == other.index
            && self.custom == other.custom
            && self.isolated == other.isolated
            && self.ramp == other.ramp
            && self.clamp == other.clamp
            && self.trigger & !40 == other.trigger & !40
    }
    fn recognized(&self, target: bool) -> bool {
        let mut bytes = self.tables.clone();
        bytes.extend([self.custom, self.latch, self.ap, self.isolated]);
        unsafe {
            admission::or_native_classic_fan_protocol(
                bytes.as_ptr(),
                bytes.len(),
                u32::from(target),
            ) == 1
        }
    }
    fn factory(&self, mode: u8) -> Result<Self, String> {
        let desired = Self {
            tables: admission::classic_factory_table(mode)
                .into_iter()
                .flatten()
                .collect(),
            latch: 4,
            ap: self.ap | 129,
            index: (self.index & !30) | if mode == 3 { 16 } else { 0 },
            silent: u8::from(mode == 1),
            custom: 64,
            isolated: self.isolated & !128,
            ramp: 131,
            clamp: (self.clamp & !176)
                | match mode {
                    1 => 160,
                    3 => 16,
                    _ => 0,
                },
            trigger: (self.trigger & !8) | 32 | if mode == 1 { 8 } else { 0 },
        };
        if !desired.recognized(true) {
            return Err("目标不是允许的工厂档位协议".into());
        }
        Ok(desired)
    }
}
fn read(address: u16) -> Result<u8, String> {
    ec::wmi_read_ec(address).ok_or_else(|| format!("硬件读取失败 {address:#06x}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Outcome {
    Applied,
    Skipped,
    Busy,
    Closing,
    Cancelled,
    Rejected,
    ReadbackConfirmed,
    CommandSent,
    ConfigurationSaved,
    ConfigurationSaveFailed,
    Unknown,
}
#[derive(Clone, Copy, Debug, Serialize)]
pub(in crate::resident) enum RequestSettlement {
    Completed, DeniedBusy, DeniedClosing, DeniedCancelled,
    WaitCancelledOrTimedOut, WaitChannelClosing, WaitChannelDisconnected,
}
#[derive(Clone, Copy, Debug, Serialize)]
pub(in crate::resident) enum DeviceExecution {
    NotRun, Skipped, CommandSent { readback_observed: Option<u8> },
    ReadbackConfirmed, Rejected, Unknown,
}
#[derive(Clone, Copy, Debug, Serialize)]
pub(in crate::resident) enum PersistenceTarget {
    BatteryTargetFile, GpuBootCheckpoint, GpuBootAndPreferences,
}
#[derive(Clone, Copy, Debug, Serialize)]
pub(in crate::resident) enum PersistenceFact {
    NotApplicable, NotAttempted, Saved(PersistenceTarget),
    Failed { target: PersistenceTarget, write_attempted: bool }, Unknown,
}
#[derive(Clone, Copy, Debug, Serialize)]
pub(in crate::resident) enum GpuReadback { Firmware, Runtime }
#[derive(Clone, Copy, Debug, Serialize)]
pub(in crate::resident) struct SettlementFacts {
    pub settlement: RequestSettlement,
    pub device: DeviceExecution,
    pub persistence: PersistenceFact,
    pub gpu_readback: Option<GpuReadback>,
    // A compatibility projection, not an inference about device execution.
    // Readback followed by a failing audit still projects the original Unknown.
    legacy_unknown: bool,
}
impl SettlementFacts {
    pub fn completed(device: DeviceExecution, persistence: PersistenceFact) -> Self {
        Self { settlement: RequestSettlement::Completed, device, persistence, gpu_readback: None, legacy_unknown: false }
    }
    pub fn denied(settlement: RequestSettlement) -> Self {
        Self { settlement, device: DeviceExecution::NotRun,
            persistence: PersistenceFact::NotAttempted, gpu_readback: None, legacy_unknown: false }
    }
    pub fn waiting(settlement: RequestSettlement) -> Self {
        Self { settlement, device: DeviceExecution::Unknown,
            persistence: PersistenceFact::Unknown, gpu_readback: None, legacy_unknown: false }
    }
    pub fn with_gpu_readback(mut self, readback: Option<GpuReadback>) -> Self {
        self.gpu_readback = readback;
        self
    }
    fn legacy_outcome(&self) -> Outcome {
        match self.settlement {
            RequestSettlement::DeniedBusy => return Outcome::Busy,
            RequestSettlement::DeniedClosing | RequestSettlement::WaitChannelClosing => return Outcome::Closing,
            RequestSettlement::DeniedCancelled | RequestSettlement::WaitCancelledOrTimedOut => return Outcome::Cancelled,
            RequestSettlement::WaitChannelDisconnected => return Outcome::Unknown,
            RequestSettlement::Completed => {}
        }
        if self.legacy_unknown { return Outcome::Unknown; }
        match self.device {
            DeviceExecution::NotRun | DeviceExecution::Rejected => Outcome::Rejected,
            DeviceExecution::Skipped => Outcome::Skipped,
            DeviceExecution::CommandSent { .. } => Outcome::CommandSent,
            DeviceExecution::ReadbackConfirmed => match self.persistence {
                PersistenceFact::Failed { target: PersistenceTarget::GpuBootAndPreferences, .. } => Outcome::Unknown,
                _ => Outcome::ReadbackConfirmed,
            },
            DeviceExecution::Unknown => Outcome::Unknown,
        }
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct Receipt {
    pub outcome: Outcome,
    pub mode: Option<u8>,
    pub message: Option<String>,
    pub warning: Option<String>,
    pub payload: Option<Value>,
    #[serde(skip)]
    facts: Option<SettlementFacts>,
}
#[derive(Clone, Copy)]
enum FactorySelection {
    Set(u8, bool),
    Cycle(u32),
}

impl Receipt {
    pub(in crate::resident) fn facts(&self) -> Option<&SettlementFacts> { self.facts.as_ref() }
    pub(in crate::resident) fn effective_outcome(&self) -> Outcome {
        self.facts.as_ref().map_or(self.outcome, SettlementFacts::legacy_outcome)
    }
    pub(in crate::resident) fn from_facts(facts: SettlementFacts) -> Self {
        Self { outcome: facts.legacy_outcome(), mode: None, message: None,
            warning: None, payload: None, facts: Some(facts) }
    }
    pub(in crate::resident) fn from_facts_error(facts: SettlementFacts, message: impl Into<String>) -> Self {
        Self { message: Some(message.into()), ..Self::from_facts(facts) }
    }
    fn with_facts(mut self, mut facts: SettlementFacts) -> Self {
        facts.legacy_unknown = matches!(self.outcome, Outcome::Unknown);
        debug_assert_eq!(facts.legacy_outcome(), self.outcome);
        self.outcome = facts.legacy_outcome();
        self.facts = Some(facts);
        self
    }
    fn record_persistence(&mut self, persistence: PersistenceFact) {
        if let Some(facts) = &mut self.facts {
            facts.persistence = persistence;
            self.outcome = facts.legacy_outcome();
        }
    }
    pub fn new(outcome: Outcome) -> Self {
        Self {
            outcome,
            mode: None,
            message: None,
            warning: None,
            payload: None,
            facts: None,
        }
    }
    pub fn error(outcome: Outcome, message: impl Into<String>) -> Self {
        Self {
            message: Some(message.into()),
            ..Self::new(outcome)
        }
    }
}
/// The actor's sole mutable control session. Producers send named commands;
/// admission is not a substitute for identity, power, expected-state, bit-preserving
/// writes and readback in this owner and the existing HAL executors.
pub struct HardwareSession {
    pub admission: Value,
    pub state: Option<ControlState>,
    battery_state: Option<battery_policy::BatteryState>,
    battery_faulted: bool,
    pub performance: Option<PerformanceState>,
    pub tuning_baseline: Option<(String, TuningSnapshot)>,
    pub faulted: bool,
    delegated_active: bool,
    pub allow_battery: bool,
    pub requested_boost: Option<bool>,
    pub mode: Option<u8>,
    root: PathBuf,
    plugin_authorization: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub temporary_office: Option<(PerformanceState, PerformanceState)>,
    last_performance: Option<(PerformanceState, PerformanceState)>,
}
impl HardwareSession {
    pub fn new(root: PathBuf, allow_battery: bool) -> Self {
        Self {
            admission: Value::Null,
            state: None,
            battery_state: None,
            battery_faulted: false,
            performance: None,
            tuning_baseline: None,
            faulted: false,
            delegated_active: false,
            allow_battery,
            requested_boost: None,
            mode: None,
            root,
            plugin_authorization: None,
            temporary_office: None,
            last_performance: None,
        }
    }
    pub fn active(&self) -> bool {
        !self.faulted && (self.state.is_some() || self.delegated_active)
    }
    pub fn classic(&self) -> bool {
        self.admission["classic_ec"] == true
    }
    pub fn supports(&self, key: &str) -> bool {
        self.admission["ready"] == true && self.admission["capabilities"][key] == true
            && (key != "battery" || !self.battery_faulted)
    }
    pub fn audit(&self, operation: &str, value: Value) -> Result<(), String> {
        Self::audit_at(&self.root, operation, value)
    }
    pub(super) fn audit_at(root: &std::path::Path, operation: &str, mut value: Value) -> Result<(), String> {
        let mut journal = AUDIT_WRITE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
        // Receipts carry large UI snapshots (even exported reports). They are not
        // a second journal: keep the outcome/error and the names of returned groups.
        if let Some(fields) = value.as_object_mut().filter(|fields| fields.contains_key("outcome")) {
            if let Some(payload) = fields.remove("payload") {
                let groups: Vec<_> = payload.as_object().map(|object| object.keys().cloned().collect()).unwrap_or_default();
                fields.insert("payloadGroups".into(), json!(groups));
            }
        }
        let mut suppressed = 0;
        if matches!(operation, "resident.display-policy.failed" | "resident.power-request.failed" | "modekey.listener.failed") {
            if let Some((prior, at, count)) = journal.repeated.get_mut(operation) {
                if *prior == value && at.elapsed() < std::time::Duration::from_secs(30) {
                    *count += 1;
                    return Ok(());
                }
                suppressed = *count;
            }
            journal.repeated.insert(operation.into(), (value.clone(), std::time::Instant::now(), 0));
        }
        super::platform::validate_directory(root)?;
        let path = root.join("hardware-audit.jsonl");
        let mut file = OpenOptions::new()
            .custom_flags(0x00200000)
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| e.to_string())?;
        let metadata = file.metadata().map_err(|e| e.to_string())?;
        if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 {
            return Err("硬件审计目标不是普通文件".into());
        }
        journal.sequence += 1;
        static SESSION: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
        let session = SESSION.get_or_init(|| super::platform::unix_ms() as i64);
        let failed = operation.ends_with("failed") || value.get("error").is_some()
            || matches!(value["outcome"].as_str(), Some("Unknown" | "Rejected" | "ConfigurationSaveFailed"));
        let level = if failed { "error" } else if value.get("warning").is_some_and(|v| !v.is_null()) { "warning" } else { "info" };
        let mut line = serde_json::to_vec(&json!({"schema":2,"level":level,"operation":operation,
            "atUnixMs":super::platform::unix_ms(),"pid":std::process::id(),"sessionStartedAt":session,
            "sequence":journal.sequence,"suppressed":suppressed,"state":value})).map_err(|e| e.to_string())?;
        line.push(b'\n');
        if metadata.len() + line.len() as u64 > 1024 * 1024 {
            drop(file);
            // All generations stay beside the data-root journal. Never follow a
            // replacement reparse point while rotating privileged diagnostics.
            for generation in 1..=3 {
                let backup = path.with_extension(format!("jsonl.{generation}"));
                if let Ok(meta) = std::fs::symlink_metadata(&backup) {
                    if !meta.is_file() || meta.file_attributes() & 0x400 != 0 {
                        return Err("审计归档目标不是普通文件".into());
                    }
                }
            }
            let oldest = path.with_extension("jsonl.3");
            if oldest.exists() { std::fs::remove_file(oldest).map_err(|e| e.to_string())?; }
            for generation in (1..=2).rev() {
                let source = path.with_extension(format!("jsonl.{generation}"));
                if source.exists() {
                    std::fs::rename(source, path.with_extension(format!("jsonl.{}", generation + 1))).map_err(|e| e.to_string())?;
                }
            }
            std::fs::rename(&path, path.with_extension("jsonl.1")).map_err(|e| e.to_string())?;
            file = OpenOptions::new().custom_flags(0x00200000).create_new(true).append(true)
                .open(&path).map_err(|e| e.to_string())?;
        }
        file.write_all(&line).map_err(|e| e.to_string())
    }
    fn guard(&self) -> Result<(), String> {
        check_conflicts()?;
        if self.admission["ready"] != true {
            return Err("Core驱动尚未就绪".into());
        }
        if self.classic()
            && admission::project().map(u64::from) != self.admission["project"].as_u64()
        {
            return Err("EC 项目与接管身份已变化".into());
        }
        Ok(())
    }
    pub fn takeover(&mut self) -> Receipt {
        self.takeover_core(false)
    }
    pub fn takeover_at_startup(&mut self) -> Receipt {
        self.takeover_core(true)
    }
    fn takeover_core(&mut self, recover_battery: bool) -> Receipt {
        let result: Result<(), String> = (|| {
            let _lock = OperationLock::enter()?;
            self.admission = admission::probe_for_resident(gm7tg0m_identity());
            self.guard()?;
            self.battery_state = None;
            self.battery_faulted = false;
            if !self.classic() {
                self.delegated_active = true;
                self.state = None;
                self.performance = None;
                self.mode = self.admission["mode"].as_u64().map(|v| v as u8);
            } else {
                let root = ControlState::read()?;
                if Some(u64::from(root.project)) != self.admission["project"].as_u64() {
                    return Err("接管项目不匹配".into());
                }
                let performance = PerformanceState::read()?;
                self.mode = Some(performance.mode(Some(&root)));
                self.admission["fan_boost"] = json!(root.fan_clamp & ec::FAN_BOOST_CLAMP_BIT != 0);
                self.state = Some(root);
                self.performance = Some(performance);
                self.delegated_active = false;
            }
            self.tuning_baseline = None;
            self.faulted = false;
            self.temporary_office = None;
            self.last_performance = None;
            self.requested_boost = None;
            self.audit("takeover-read-only",
                json!({"admission":self.admission,"control":self.state,"performance":self.performance,
                    "identity":{"board":super::platform::bios_string("BaseBoardProduct"),
                        "product":super::platform::bios_string("SystemProductName"),
                        "bios":super::platform::bios_string("BIOSVersion")},
                    "build":{"public":env!("OPENREVO_PUBLIC_VERSION"),"internal":env!("OPENREVO_INTERNAL_VERSION")}}))?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                let battery = self.synchronize_battery(recover_battery);
                let mut receipt = Receipt { mode: self.mode, ..Receipt::new(Outcome::ReadbackConfirmed) };
                receipt.warning = battery.message.or(battery.warning);
                receipt
            }
            Err(e) => {
                let _ = self.audit("takeover-rejected", json!({"error":e,"admission":self.admission}));
                self.release();
                Receipt::error(Outcome::Rejected, e)
            }
        }
    }
    pub fn release(&mut self) {
        self.tuning_baseline = None;
        self.state = None;
        self.battery_state = None;
        self.battery_faulted = false;
        self.performance = None;
        self.delegated_active = false;
        self.faulted = false;
        self.mode = None;
        self.requested_boost = None;
        self.temporary_office = None;
        self.last_performance = None;
    }
    fn ready(&self, key: &str) -> Result<(), String> {
        if !self.active() || !self.supports(key) {
            return Err("当前未接管硬件或机型未声明此功能；错误后需重新读取接管".into());
        }
        self.guard()
    }
    fn check_root(&self, before: &ControlState) -> Result<(), String> {
        let expected = self.state.as_ref().ok_or("缺少接管快照")?;
        if expected.project != before.project || expected.platform != before.platform {
            return Err("设备或平台状态已变化，请重新接管".into());
        }
        Ok(())
    }
    fn authorized(&self) -> Result<(), String> {
        if self
            .plugin_authorization
            .as_ref()
            .is_some_and(|v| !v.load(std::sync::atomic::Ordering::Acquire))
        {
            Err("插件授权已撤销".into())
        } else {
            Ok(())
        }
    }
    pub fn plugin_action(
        &mut self,
        active: std::sync::Arc<std::sync::atomic::AtomicBool>,
        action: &super::plugins::Action,
    ) -> Receipt {
        self.plugin_authorization = Some(active);
        let receipt = match action.action.as_str() {
            "performance.set" => {
                self.select_factory(action.arguments["mode"].as_u64().unwrap_or(0) as u8, true)
            }
            "fanBoost.set" => self.boost(action.arguments["enabled"] == true),
            "battery.limit.set" => {
                self.battery(action.arguments["percent"].as_u64().and_then(|value| u8::try_from(value).ok()).unwrap_or(0))
            }
            _ => Receipt::new(Outcome::Rejected),
        };
        self.plugin_authorization = None;
        receipt
    }
    pub fn battery(&mut self, upper: u8) -> Receipt {
        if !matches!(upper, 60 | 80 | 100) {
            return Receipt::from_facts_error(SettlementFacts::completed(DeviceExecution::Rejected, PersistenceFact::NotAttempted), "仅支持 60 / 80 / 100 三档");
        }
        if self.battery_faulted {
            return Receipt::from_facts_error(SettlementFacts::completed(DeviceExecution::Rejected, PersistenceFact::NotAttempted), "上次限充写入未确认，请重新接管后读取限充");
        }
        if let Err(error) = self.authorized() {
            return Receipt::from_facts_error(SettlementFacts::completed(DeviceExecution::Rejected, PersistenceFact::NotAttempted), error);
        }
        if self.classic() {
            self.set_classic_battery(upper)
        } else {
            self.declared_control("battery", 1, u32::from(upper))
        }
    }
    pub fn boost(&mut self, enabled: bool) -> Receipt {
        if !self.classic() {
            return self.declared_control("fan_boost", 2, u32::from(enabled));
        }
        let mut attempted = false;
        let result = (|| {
            let _lock = OperationLock::enter()?;
            self.ready("fan_boost")?;
            let before = ControlState::read()?;
            self.check_root(&before)?;
            let expected = self.state.as_ref().ok_or("缺少接管快照")?;
            if expected.fan_clamp != before.fan_clamp {
                return Err("硬件状态已变化，请重新读取接管".into());
            }
            if before.support1 & 128 == 0 {
                return Err("EC 未声明支持强冷".into());
            }
            let mut desired = before.clone();
            desired.fan_clamp = if enabled { before.fan_clamp | 64 } else { before.fan_clamp & !64 };
            self.audit("control-intent", json!({"before":before,"desired":desired}))?;
            self.guard()?;
            self.authorized()?;
            attempted = true;
            admission::apply_classic_transaction(json!({"kind":"boost","project":before.project,
                "before":before.fan_clamp,"after":desired.fan_clamp}))?;
            let after = ControlState::read()?;
            self.check_root(&after)?;
            if desired.fan_clamp != after.fan_clamp {
                return Err("最终控制状态未保持目标值".into());
            }
            self.state = Some(after.clone());
            self.audit("control-confirmed", json!({"before":before,"after":after}))?;
            Ok(Outcome::ReadbackConfirmed)
        })();
        self.finish(result, attempted)
    }

    fn declared_control(&mut self, key: &str, feature: u32, target: u32) -> Receipt {
        let mut attempted = false;
        let mut sent = false;
        let result = (|| {
            let _lock = OperationLock::enter()?;
            self.ready(key)?;
            self.authorized()?;
            attempted = true;
            let code = admission::or_native_declared_control(feature, target);
            if code != 0 {
                return Err(format!("Core 声明式控制失败 ({code})"));
            }
            sent = true;
            let (upper, boost) = if feature == 1 { (Some(target), None) } else { (None, Some(target == 1)) };
            if boost.is_some() {
                self.requested_boost = boost;
            }
            self.audit("declared-command-sent", json!({"feature":key,"upper":upper,"boost":boost}))?;
            Ok(Outcome::CommandSent)
        })();
        if feature == 1 {
            let device = if sent { DeviceExecution::CommandSent { readback_observed: None } }
                else if attempted { DeviceExecution::Unknown } else { DeviceExecution::Rejected };
            self.finish_battery(result, attempted, None)
                .with_facts(SettlementFacts::completed(device, PersistenceFact::NotApplicable))
        } else {
            self.finish(result, attempted)
        }
    }

    pub fn select_factory(&mut self, mode: u8, dc_confirmed: bool) -> Receipt {
        self.select_and_remember(FactorySelection::Set(mode, dc_confirmed))
    }
    pub fn cycle_factory(&mut self, code: u32) -> Receipt {
        self.select_and_remember(FactorySelection::Cycle(code))
    }
    fn select_and_remember(&mut self, selection: FactorySelection) -> Receipt {
        let mut receipt = self.apply_factory(selection);
        if matches!(receipt.outcome, Outcome::ReadbackConfirmed)
            && receipt.mode.is_some_and(|confirmed| match selection {
                FactorySelection::Set(mode, _) => mode == confirmed,
                FactorySelection::Cycle(_) => (1..=3).contains(&confirmed),
            })
        {
            self.remember_factory_mode(receipt.mode, &mut receipt);
        }
        receipt
    }
    fn apply_factory(&mut self, selection: FactorySelection) -> Receipt {
        let receipt = self.change_performance(selection, None, None, true, true);
        openrevo_core::driver::nvapi::release_session();
        receipt
    }
    pub fn sleep_office(&mut self, sleeping: bool, enabled: bool) -> Receipt {
        if !self.active() || !self.classic() {
            return Receipt::new(Outcome::Skipped);
        }
        if sleeping {
            if !enabled || self.temporary_office.is_some() {
                return Receipt::new(Outcome::Skipped);
            }
            match self.refresh_mode() {
                Ok(Some(1)) => return Receipt::new(Outcome::Skipped),
                Err(error) => return Receipt::error(Outcome::Unknown, error),
                _ => {}
            }
            let result =
                self.change_performance(FactorySelection::Set(1, false), None, None, false, false);
            if matches!(result.outcome, Outcome::ReadbackConfirmed) {
                self.temporary_office = self.last_performance.clone();
            }
            result
        } else if let Some((before, after)) = self.temporary_office.take() {
            let mode = before.mode(self.state.as_ref());
            self.change_performance(
                FactorySelection::Set(mode, true),
                Some(after),
                Some(before),
                false,
                false,
            )
        } else {
            Receipt::new(Outcome::Skipped)
        }
    }
    fn check_power(&self, mode: u8, dc_confirmed: bool) -> Result<(), String> {
        if mode != 3 {
            return Ok(());
        }
        let power = read(1996)?;
        if !self.turbo_allowed(dc_confirmed, power) {
            return Err("狂暴模式需要原装 DC 确认及交流供电；解除离电限制须在设置页确认".into());
        }
        Ok(())
    }
    fn turbo_allowed(&self, dc_confirmed: bool, power: u8) -> bool {
        self.allow_battery
            || dc_confirmed && ac_online() == Some(true) && (power & 62 == 0 || power & 1 != 0)
    }
    fn controls(&self, project: u8, steps: &[(u16, u8, u8)]) -> Result<(), String> {
        self.guard()?;
        admission::apply_classic_transaction(json!({"kind":"fan_controls","project":project,
            "steps":steps.iter().map(|(address,value,ignore)|json!({"address":address,"value":value,"ignore":ignore})).collect::<Vec<_>>()}))
    }
    fn change_performance(
        &mut self,
        selection: FactorySelection,
        required: Option<PerformanceState>,
        target: Option<PerformanceState>,
        replace_oem: bool,
        reset_gpu: bool,
    ) -> Receipt {
        let started = std::time::Instant::now();
        if matches!(selection, FactorySelection::Set(mode, _) if !(1..=3).contains(&mode)) {
            return Receipt::error(Outcome::Rejected, "原厂档位范围为 1..3");
        }
        let mut attempted = false;
        let mut warning = None;
        let result = (|| {
            let _lock = OperationLock::enter()?;
            self.ready("performance")?;
            if !self.classic() {
                let FactorySelection::Set(mode, _) = selection else {
                    return Err("当前机型不支持经典实体档位键".into());
                };
                if mode == 3 && !self.allow_battery && ac_online() != Some(true) {
                    return Err("狂暴模式需要交流供电".into());
                }
                let before = admission::declared_mode().ok_or("Core 未提供当前档位")?;
                self.audit("core-mode-intent", json!({"before":before,"target":mode}))?;
                self.guard()?;
                if !attempted {
                    self.authorized()?;
                }
                attempted = true;
                let code =
                    admission::or_native_declarative_mode_set(u32::from(before), u32::from(mode));
                if code != 0 {
                    return Err(format!("Core 档位控制未确认 ({code})"));
                }
                self.admission["mode"] = json!(mode);
                self.mode = Some(mode);
                warning = self
                    .audit("core-mode-confirmed", json!({"before":before,"after":mode}))
                    .err()
                    .map(|error| format!("档位已确认，审计记录写入失败（{error}）"));
                return Ok(Outcome::ReadbackConfirmed);
            }
            let root = ControlState::read()?;
            self.check_root(&root)?;
            let before = PerformanceState::read()?;
            let before_mode = before.mode(Some(&root));
            let (mode, dc) =
                match selection {
                    FactorySelection::Set(mode, dc) => (mode, dc),
                    FactorySelection::Cycle(code) => {
                        let limited = !self.turbo_allowed(true, root.power_status);
                        let mode = match before_mode {
                            1 => 2,
                            2 if !limited => 3,
                            _ => 1,
                        };
                        let _ = self.audit("modekey.intent", json!({
                        "code":code,"before":before_mode,"target":mode,"batteryLimited":limited
                    }));
                        (mode, true)
                    }
                };
            if !replace_oem && !before.recognized(false) {
                return Err("当前不是已验证的风扇表协议，未修改性能".into());
            }
            if required.as_ref().is_some_and(|r| !r.matches(&before)) {
                return Err("性能状态已被外部修改，未继续恢复档位".into());
            }
            self.check_power(mode, dc)?;
            let desired = match target {
                Some(value) if value.recognized(true) => value,
                Some(_) => return Err("恢复目标不是允许的原厂协议".into()),
                None => before.factory(mode)?,
            };
            let offsets = if reset_gpu && self.admission["discrete_gpu"] != false {
                super::gpu::factory_offsets(before_mode == 4)?
            } else {
                None
            };
            self.audit(
                "performance-intent",
                json!({"before":before,"desired":desired,"replaceOem":replace_oem}),
            )?;
            self.guard()?;
            self.check_power(mode, dc)?;
            if let Some((core, memory)) = offsets {
                if !attempted {
                    self.authorized()?;
                }
                attempted = true;
                let code = crate::or_native_clock_offsets_set(core, memory, 0, 0);
                if code != 0 {
                    return Err(format!("GPU 频偏复位未确认 ({code})"));
                }
                if !PerformanceState::read()?.matches(&before) {
                    return Err("显卡复位后档位已变化，未继续写入".into());
                }
            }
            self.guard()?;
            self.check_power(mode, dc)?;
            if !attempted {
                self.authorized()?;
            }
            attempted = true;
            self.controls(
                root.project,
                &[(1990, 4, 0), (1990, 0, 0), (1857, desired.ap, 0)],
            )?;
            self.guard()?;
            admission::apply_classic_transaction(
                json!({"kind":"fan_tables","project":root.project,"factory":true,"values":desired.tables}),
            )?;
            self.check_power(mode, dc)?;
            self.controls(
                root.project,
                &[
                    (1798, desired.custom, 0),
                    (1989, desired.isolated, 0),
                    (1927, desired.ramp, 0),
                    (1963, desired.index, 0),
                    (1115, desired.silent, 1),
                    (1895, desired.trigger, 40),
                    (1990, desired.latch, 0),
                    (1873, desired.clamp, 0),
                ],
            )?;
            let after = PerformanceState::read()?;
            if !desired.matches(&after) {
                return Err("最终档位或风扇表回读不一致".into());
            }
            self.state = Some(ControlState::read()?);
            self.mode = Some(after.mode(self.state.as_ref()));
            self.performance = Some(after.clone());
            self.last_performance = Some((before.clone(), after.clone()));
            self.tuning_baseline = None;
            let audit_error = self
                .audit(
                    "performance-confirmed",
                    json!({"before":before,"after":after,"transactionMs":started.elapsed().as_millis() as u64}),
                )
                .err();
            // Indicator failure must not invalidate a confirmed performance transaction.
            let code = self.synchronize_indicator();
            if code != 0 {
                warning = Some(format!("性能已确认，模式指示灯未同步 ({code})"));
            }
            if let Some(error) = audit_error {
                let detail = format!("档位已确认，审计记录写入失败（{error}）");
                warning = Some(match warning.take() {
                    Some(message) => format!("{message}。{detail}"),
                    None => detail,
                });
            }
            Ok(Outcome::ReadbackConfirmed)
        })();
        let mut receipt = self.finish(result, attempted);
        receipt.warning = warning;
        receipt
    }
    fn synchronize_indicator(&self) -> i32 {
        let result = (|| -> Result<(), String> {
            self.guard()?;
            let steps = [(1830u16, 128u8), (1831u16, 64u8)]
                .into_iter()
                .map(|(address, mask)| {
                    let before = read(address)?;
                    let target = if self.mode == Some(4) {
                        before | mask
                    } else {
                        before & !mask
                    };
                    Ok((address, before, target))
                })
                .collect::<Result<Vec<_>, String>>()?;
            for (address, before, target) in steps {
                if before != target
                    && admission::or_native_ec_write(
                        u32::from(address),
                        u32::from(before),
                        u32::from(target),
                    ) != 0
                {
                    return Err("指示灯写入失败".into());
                }
                if read(address)? != target {
                    return Err("指示灯回读不一致".into());
                }
            }
            Ok(())
        })();
        if result.is_ok() {
            0
        } else {
            -4
        }
    }
    pub fn refresh_mode(&mut self) -> Result<Option<u8>, String> {
        let _lock = OperationLock::enter()?;
        self.guard()?;
        if self.classic() {
            let current = PerformanceState::read()?;
            self.mode = Some(current.mode(self.state.as_ref()));
            self.performance = Some(current);
        } else {
            self.mode = admission::declared_mode();
            self.admission["mode"] = json!(self.mode);
        }
        Ok(self.mode)
    }
    pub fn enforce_battery_guard(&mut self) -> Receipt {
        if self.allow_battery || !self.active() {
            return Receipt::new(Outcome::Skipped);
        }
        let lock = match OperationLock::enter() {
            Ok(lock) => lock,
            Err(e) => return Receipt::error(Outcome::Rejected, e),
        };
        let current = if self.classic() {
            PerformanceState::read_mode(self.state.as_ref())
        } else {
            admission::declared_mode()
        };
        let result = if matches!(current, Some(3 | 4)) {
            self.apply_factory(FactorySelection::Set(2, false))
        } else {
            Receipt::new(Outcome::Skipped)
        };
        drop(lock);
        result
    }
    pub fn apply_declared(&mut self, preset: &Value) -> Receipt {
        let mut attempted = false;
        let result = (|| {
            let _lock = OperationLock::enter()?;
            self.guard()?;
            if !self.active()
                || self.classic()
                || !self.admission["declared_tuning"].is_object()
                || preset["Manifest"] != self.admission["manifest"]
            {
                return Err("Core 未声明此设备的 CPU 调校".into());
            }
            let caps = &self.admission["declared_tuning"];
            let number = |key: &str| {
                preset[key]
                    .as_u64()
                    .ok_or_else(|| format!("调校参数 {key} 无效"))
            };
            let (pl1, pl2, temp) = (number("Pl1")?, number("Pl2")?, number("Temperature")?);
            for (value, key) in [(pl1, "pl1"), (pl2, "pl2")] {
                let min = caps[key]["min"].as_u64().ok_or("机型调校范围缺失")?;
                let max = caps[key]["max"].as_u64().ok_or("机型调校范围缺失")?;
                if !(min..=max).contains(&value) {
                    return Err("功耗不在本机声明范围".into());
                }
            }
            if pl1 > pl2 || temp != 0 && !(70..=100).contains(&temp) {
                return Err("功耗顺序或温度范围无效".into());
            }
            let custom = preset["CustomFans"].as_bool().ok_or("缺少风扇控制声明")?;
            if custom && caps["fan_curve"] != true {
                return Err("Core 未声明风扇曲线控制".into());
            }
            let convert = |key: &str| -> Result<Vec<openrevo_core::system::config::FanCurvePoint>, String> {
                if !custom {
                    return Ok(Vec::new());
                }
                let points = preset[key]
                    .as_array()
                    .filter(|p| p.len() == 8)
                    .ok_or("风扇曲线须有八点")?;
                let mut previous = None;
                let mut values = Vec::new();
                for point in points {
                    let t = point["Celsius"]
                        .as_u64()
                        .filter(|n| (30..=100).contains(n))
                        .ok_or("曲线温度无效")?;
                    let p = point["Percent"]
                        .as_u64()
                        .filter(|n| *n <= 100)
                        .ok_or("曲线转速无效")?;
                    if previous.is_some_and(|(pt, pp)| t <= pt || p < pp) {
                        return Err("曲线必须单调".into());
                    }
                    previous = Some((t, p));
                    values.push(openrevo_core::system::config::FanCurvePoint { temp: t as u8, duty: p as u8 });
                }
                if previous.is_none_or(|(t, p)| t > 95 || p != 100) {
                    return Err("曲线末点须不高于95度且100%".into());
                }
                Ok(values)
            };
            let request = json!(DeclaredProfileRequest { pl1, pl2, temperature: temp, custom_fans: custom,
                cpu_curve: convert("CpuCurve")?, gpu_curve: convert("GpuCurve")? });
            if !self.allow_battery && ac_online() != Some(true) {
                return Err("CPU 调校需要交流供电".into());
            }
            self.audit("core-cpu-profile-intent", request.clone())?;
            self.guard()?;
            attempted = true;
            admission::apply_declared_cpu_profile(request.clone())?;
            self.audit("core-cpu-profile-sent", request)?;
            Ok(Outcome::CommandSent)
        })();
        self.finish(result, attempted)
    }
    fn finish(&mut self, result: Result<Outcome, String>, attempted: bool) -> Receipt {
        match result {
            Ok(outcome) => Receipt {
                mode: self.mode,
                ..Receipt::new(outcome)
            },
            Err(error) => {
                if attempted {
                    self.faulted = true;
                    let _ = self.audit("failed-stop", json!({"error":error,"attemptedWrite":true}));
                }
                Receipt::error(
                    if attempted {
                        Outcome::Unknown
                    } else {
                        Outcome::Rejected
                    },
                    if attempted {
                        format!("操作已停收，可能部分生效；请重新读取并接管。{error}")
                    } else {
                        error
                    },
                )
            }
        }
    }
}

impl HardwareSession {
    pub fn overview_switch(&mut self, id: u32, expected: bool, target: bool) -> Receipt {
        let mut attempted = false;
        let result = (|| -> Result<Outcome, String> {
            let _lock = OperationLock::enter()?;
            if !self.active() || !matches!(id, 3 | 4) {
                return Err("当前未接管硬件或开关无效".into());
            }
            self.guard()?;
            let key = if id == 3 { "touchpad" } else { "fn_lock" };
            if id == 4 && !self.supports("fn_lock")
                || id == 3 && !self.classic() && self.admission["touchpad_control"] != true
            {
                return Err("Core未声明此开关".into());
            }
            let before = if self.classic() {
                Some(ControlState::read()?)
            } else {
                None
            };
            if let Some(before) = &before {
                self.check_root(before)?;
            }
            let (address, mask) = if id == 3 { (1958, 8) } else { (1870, 16) };
            let desired = if before.is_some() {
                let raw = read(address)?;
                if id == 4 && (raw & mask != 0) != expected {
                    return Err("Fn状态已变化，请重读".into());
                }
                Some(if target { raw | mask } else { raw & !mask })
            } else {
                None
            };
            if crate::native_overview::switch_read(id) != Some(expected) {
                return Err("设备状态已变化，请重读".into());
            }
            self.audit(
                "overview-switch-intent",
                json!({"key":key,"before":expected,"target":target}),
            )?;
            self.guard()?;
            attempted = true;
            let code = crate::native_overview::or_native_switch_set(
                id,
                u32::from(expected),
                u32::from(target),
            );
            if code != 0 {
                return Err(format!("设备回读未确认 ({code})"));
            }
            if let (Some(expected), Some(desired)) = (before, desired) {
                let after = ControlState::read()?;
                if read(address)? != desired || after != expected {
                    return Err("开关或无关硬件位回读不一致".into());
                }
                self.state = Some(after);
                if id == 3 {
                    self.update_battery_touchpad_bit(desired);
                }
            }
            self.audit(
                "overview-switch-confirmed",
                json!({"key":key,"target":target,"windowsReadback":id==3}),
            )?;
            Ok(Outcome::ReadbackConfirmed)
        })();
        self.finish(result, attempted)
    }
    pub fn declared_fn_lock(&mut self, enabled: bool) -> Receipt {
        let mut attempted = false;
        let result = (|| {
            let _lock = OperationLock::enter()?;
            self.ready("fn_lock")?;
            if self.classic()
                || self.admission["fn_lock_readback"] == true
                || self.admission["fn_lock_via_ec"] == true
            {
                return Err("Fn锁应走可回读入口".into());
            }
            self.audit("declared-fn-lock-intent", json!({"enabled":enabled}))?;
            self.guard()?;
            attempted = true;
            let code = admission::or_native_declared_control(3, u32::from(enabled));
            if code != 0 {
                return Err(format!("Fn锁发送失败 ({code})"));
            }
            self.audit("declared-fn-lock-sent", json!({"enabled":enabled}))?;
            Ok(Outcome::CommandSent)
        })();
        self.finish(result, attempted)
    }
    pub fn adopt_saved_color(&self) -> Result<(), String> {
        let _lock = OperationLock::enter()?;
        use openrevo_core::system::display_tuning;
        if !display_tuning::load_display_tuning_config().enabled {
            return Ok(());
        }
        let saved = display_tuning::get_current_tuning_state();
        if !saved.enabled || display_tuning::native_active() {
            return Ok(());
        }
        self.guard()?;
        // This process must own the configured desktop filter while the panel
        // is absent. Do not rewrite the preference file on adoption.
        openrevo_core::system::native_services::validate_color(&saved.active_preset)?;
        display_tuning::apply_color_preset(&saved.active_preset)
    }
}

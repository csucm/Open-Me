//! A live report is one authenticated, bounded page. Never forward wire text
//! as file content. Only the closed records below can cross the export boundary.
use super::*;

pub const HISTORY: usize = 64;
const LIMIT: usize = 48 * 1024;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Machine {
    pub model: Option<String>,
    pub product: Option<String>,
    pub board: Option<String>,
    pub bios: Option<String>,
    pub cpu: Option<String>,
    pub os: Option<String>,
    pub keyboard_bus: Option<KeyboardBus>,
    pub ec_features: Option<[u8; 4]>,
    pub startup_mode_gap: Option<ModeGap>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModeGap {
    Incomplete,
    LegacyUnreadable,
    LegacyConflict,
    ConflictingFlags,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyboardBus {
    NoIte,
    FourZone,
    PerKey,
    Unknown,
}

// Only fixed platform descriptors, never a user label, identifier or path.
// Drop malformed values in full instead of exporting their first N characters.
pub fn descriptor(raw: &str) -> Option<String> {
    let s = raw.trim_matches(' ');
    let lower = s.to_ascii_lowercase();
    (!s.is_empty()
        && s.len() <= 96
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b" ._()-+".contains(&c))
        && !s.contains("..")
        && ![
            "serial",
            "username",
            "hostname",
            "computername",
            "device_key",
            "to be filled",
            "default string",
        ]
        .iter()
        .any(|bad| lower.contains(bad))
        && !s.split(|c: char| !c.is_ascii_digit()).any(|v| v.len() > 8)
        && !s.split_whitespace().any(|v| v.len() > 32))
    .then(|| s.to_owned())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Activity {
    Boot,
    BasicPanel,
    UnknownMode,
    RestoreMode,
    FanDetection,
    GpuDetection,
    Keyboard,
    Attach,
    Present,
    Disconnect,
    Release,
    Drain,
    Settings,
    Update(CommunityPhase),
    Check,
    Download,
    Cancel,
    Sleep,
    SleepOffice,
    Resume,
    ResumeMode,
    Plug,
    Unplug,
    Topology,
    Battery,
    Mode,
    Gpu,
    Brightness,
    Refresh,
    Lighting,
    Toggle,
    ReadTuning,
    GpuPower,
    ClockApply,
    ClockRestore,
    Tuning,
    TuneSeed,
    TuneMode,
    TuneFans,
    TuneCpu,
    TuneThermal,
    TuneRamp,
    TuneGpu,
    TuneTrigger,
    TuneVerify,
    CoolingRecovery,
    Power,
    PlanRepair,
    Color,
    Icc,
    Acm,
    Shutdown,
    ModeListener,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResultCode {
    Ok,
    Failed,
    Applied,
    Confirmed,
    Cached,
    ReadOnly,
    Skipped,
    Sent,
    Rejected,
    Busy,
    Unknown,
    Detached,
    TrialStarted,
    Saved,
    SaveFailed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub rel_ms: u64,
    pub operation: Activity,
    pub outcome: ResultCode,
    pub suppressed: u64,
}
impl Event {
    pub fn enabled(&self, level: usize, module: usize) -> bool {
        use Activity::*;
        use ResultCode::*;
        let group = match self.operation {
            Attach | Present | Disconnect | Release | Drain | Settings => 1,
            Update(_) | Check | Download | Cancel => 2,
            _ => 3,
        };
        let minimum = match self.outcome {
            Failed | Rejected | Unknown | SaveFailed => 1,
            Busy | Cached | Skipped | Sent | ReadOnly | TrialStarted => 3,
            _ if matches!(
                self.operation,
                Present | ReadTuning | Topology | Toggle | Settings
            ) =>
            {
                3
            }
            _ => 2,
        };
        (minimum..=3).contains(&level) && (module == 0 || module == group)
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Summary {
    pub route: SupportRoute,
    pub model_channel: Option<PanelRoute>,
    pub mode_probe: ChannelState,
    pub touchpad_probe: ChannelState,
    pub light_probe: ChannelState,
    pub fn_probe: ChannelState,
    pub rpm_probe: [ChannelState; 2],
    pub temperature_probe: ChannelState,
    pub battery_probe: ChannelState,
    pub supply_probe: ChannelState,
    pub control: HardwareControl,
    pub version: [u8; 3],
    pub build: String,
    pub frontend: u16,
    pub device: u16,
    pub disk_max: u8,
    pub isolated: bool,
    pub installed: bool,
    pub full: bool,
    pub basic_panel: bool,
    pub plans: usize,
    pub scanned_plugins: Option<u16>,
    pub static_theme_active: bool,
    pub fans: FanTopology,
    pub keyboard: KeyboardCapability,
    pub fn_lock: Option<bool>,
    pub mode: Option<usize>,
    pub mode_pending: bool,
    pub gpu_selected: Option<usize>,
    pub gpu_running: Option<usize>,
    pub gpu_status: Option<GpuStatus>,
    pub charge_limit: Option<u8>,
    pub charge: crate::ChargeState,
    pub startup: StartupAccess,
    pub log_level: usize,
    pub module: usize,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportRoute {
    Native,
    Declared,
    External,
    Unsupported,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelState {
    Unavailable,
    NotSampled,
    Stopped,
    NoValidReading,
    Confirmed,
}
impl ChannelState {
    fn read(expected: bool, observed: bool) -> Self {
        if observed {
            Self::Confirmed
        } else if expected {
            Self::NoValidReading
        } else {
            Self::Unavailable
        }
    }
}
impl Summary {
    pub fn capture(build: &str, s: &Snapshot) -> Self {
        let p = s.options.panel;
        let gpu = !s.declarative && s.switching.status.confirmed();
        Self {
            version: [0, 7, 5],
            build: build.to_owned(),
            frontend: FRONTEND_CONTRACT,
            device: DEVICE_PROTOCOL,
            disk_max: 10,
            route: match s.panel_route {
                Some(PanelRoute::Windows) => SupportRoute::Unsupported,
                Some(PanelRoute::External) => SupportRoute::External,
                Some(_) => SupportRoute::Declared,
                None if s.declarative => SupportRoute::Unsupported,
                None => SupportRoute::Native,
            },
            model_channel: s.panel_route,
            control: s.hardware,
            mode_probe: ChannelState::read(
                !s.declarative || s.panel_route.is_some_and(PanelRoute::wmi),
                (!s.declarative || s.panel_route.is_some_and(PanelRoute::wmi))
                    && s.mode <= 3
                    && !s.mode_pending,
            ),
            touchpad_probe: ChannelState::read(
                s.panel_route.is_some_and(PanelRoute::bld),
                s.toggle_caps[0],
            ),
            light_probe: ChannelState::read(
                matches!(s.panel_route, Some(PanelRoute::T140 | PanelRoute::Ip3)),
                s.lighting.keyboard != Default::default(),
            ),
            fn_probe: ChannelState::read(s.panel_route == Some(PanelRoute::T140), s.toggle_caps[2]),
            rpm_probe: [if s.panel_route.is_some_and(PanelRoute::rpm) {
                ChannelState::NotSampled
            } else {
                ChannelState::Unavailable
            }; 2],
            temperature_probe: if s.panel_route.is_some_and(PanelRoute::bld) {
                ChannelState::NotSampled
            } else {
                ChannelState::Unavailable
            },
            battery_probe: ChannelState::NotSampled,
            supply_probe: ChannelState::NotSampled,
            isolated: false,
            installed: s.startup_access != StartupAccess::NotInstalled,
            full: p.scope == 1,
            basic_panel: s.declarative,
            plans: s.power.plans.len(),
            scanned_plugins: None,
            static_theme_active: s.active_theme.is_some(),
            fans: s.fans,
            keyboard: s.lighting.keyboard,
            fn_lock: s.toggle_caps[2].then_some(s.toggles[2]),
            mode: ((!s.declarative || s.panel_route.is_some_and(PanelRoute::wmi))
                && !s.mode_unknown())
            .then_some(s.mode),
            mode_pending: s.mode_pending,
            gpu_selected: gpu.then_some(s.gpu),
            gpu_running: gpu.then_some(s.prefs.running_gpu),
            gpu_status: (!s.declarative).then_some(s.switching.status),
            charge_limit: s.percent,
            charge: s.charge,
            startup: s.startup_access,
            log_level: p.log_level,
            module: p.module,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SupportReport {
    pub summary: Summary,
    pub machine: Machine,
    pub audit: Vec<Event>,
    pub debug: Vec<Event>,
    pub dropped: u64,
}
impl SupportReport {
    fn validate(&self, full: bool) -> Checked<()> {
        let s = &self.summary;
        let m = &self.machine;
        let route = match s.model_channel {
            Some(PanelRoute::External) => SupportRoute::External,
            Some(PanelRoute::Windows) => SupportRoute::Unsupported,
            Some(_) => SupportRoute::Declared,
            None if s.basic_panel => SupportRoute::Unsupported,
            None => SupportRoute::Native,
        };
        if s.isolated
            || s.route != route
            || (s.model_channel.is_some() && !s.basic_panel)
            || s.full != full
            || s.version != [0, 7, 5]
            || s.frontend != FRONTEND_CONTRACT
            || s.device != DEVICE_PROTOCOL
            || s.disk_max != 10
            || s.build.len() != 32
            || !s
                .build
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || s.installed != (s.startup != StartupAccess::NotInstalled)
            || s.plans > 64
            || s.scanned_plugins
                .is_some_and(|n| n > 128 || n == 0 && s.static_theme_active)
            || s.log_level > 3
            || s.module > 3
            || s.mode.is_some_and(|v| v > 3)
            || (s.basic_panel
                && (s
                    .mode
                    .is_some_and(|m| m > 2 || !s.model_channel.is_some_and(PanelRoute::wmi))
                    || s.gpu_status.is_some()))
            || [s.gpu_running, s.gpu_selected].iter().any(|v| {
                v.is_some_and(|n| n > 2)
                    || v.is_some() != s.gpu_status.is_some_and(|g| g.confirmed())
            })
            || !s.charge.valid(s.basic_panel, s.charge_limit)
            || [&m.model, &m.product, &m.board, &m.bios, &m.cpu, &m.os]
                .into_iter()
                .flatten()
                .any(|v| descriptor(v).as_ref() != Some(v))
            || (s.basic_panel
                && (m.ec_features.is_some()
                    || m.keyboard_bus.is_some()
                    || m.startup_mode_gap.is_some()))
            || self.audit.len() > HISTORY
            || self.debug.len() > HISTORY
            || (!full && (!self.audit.is_empty() || !self.debug.is_empty() || self.dropped != 0))
            || self.debug.iter().any(|e| !e.enabled(s.log_level, s.module))
        {
            return Err("invalid support report");
        }
        Ok(())
    }
    pub fn page(&self) -> Checked<PagePayload> {
        self.validate(self.summary.full)?;
        let text = serde_json::to_string(self).map_err(|_| "report encoding")?;
        if text.len() > LIMIT {
            return Err("report size");
        }
        Ok(PagePayload::Diagnostics { text, more: false })
    }
    pub fn jsonl(payload: PagePayload, full: bool) -> Checked<Vec<u8>> {
        let PagePayload::Diagnostics { text, more: false } = payload else {
            return Err("wrong live report");
        };
        if text.len() > LIMIT {
            return Err("report size");
        }
        let report: Self = serde_json::from_str(&text).map_err(|_| "report fields")?;
        report.validate(full)?;
        #[derive(Serialize)]
        #[serde(rename_all = "snake_case")]
        enum Row<'a> {
            Summary(&'a Summary),
            Machine(&'a Machine),
            Dropped(u64),
            Audit(&'a Event),
            Debug(&'a Event),
        }
        let mut out = Vec::new();
        let mut line = |v: Row<'_>| -> Checked<()> {
            serde_json::to_writer(&mut out, &v).map_err(|_| "report encoding")?;
            out.push(b'\n');
            if out.len() > LIMIT {
                return Err("report size");
            }
            Ok(())
        };
        line(Row::Summary(&report.summary))?;
        line(Row::Machine(&report.machine))?;
        if full {
            line(Row::Dropped(report.dropped))?;
            for event in &report.audit {
                line(Row::Audit(event))?;
            }
            for event in &report.debug {
                line(Row::Debug(event))?;
            }
        }
        Ok(out)
    }
}

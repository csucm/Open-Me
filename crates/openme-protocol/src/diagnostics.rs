//! A live report is one authenticated, bounded page. Never forward wire text
//! as file content. Only the closed records below can cross the export boundary.
use super::*;

pub const HISTORY: usize = 64;
pub const REPORT_LIMIT: usize = 48 * 1024;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Machine {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native: Option<NativeReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turbo_submode: Option<TurboReport>,
    pub factory: Option<FactoryReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unrecognized_mode: Option<UnrecognizedMode>,
    pub model: Option<String>,
    pub product: Option<String>,
    pub board: Option<String>,
    pub bios: Option<String>,
    pub cpu: Option<String>,
    pub os: Option<String>,
    pub keyboard_bus: Option<KeyboardBus>,
    pub ec_features: Option<[u8; 4]>,
    pub startup_mode_gap: Option<ModeGap>,
    pub profile_match: ProfileMatch,
    pub startup_flags: Option<ModeFlags>,
    pub startup_charge: Option<ChargeCheck>,
    pub startup_retry: bool,
    pub reference_tables: bool,
    pub thermal_encoding_known: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeDetail {
    Worker,
    Connect,
    Class,
    Method,
    Signature,
    Query,
    Instance,
    MultipleInstances,
    UniqueInstance,
    InstancePath,
    Input,
    Execute,
    Output,
    ReturnType,
    ReturnValue,
    TopologyChanged,
    Deadline,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MailboxStep {
    Provider,
    Project,
    Store,
    ReadLimit,
    Blocked,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurboProbe {
    NotProbed,
    Unavailable,
    Timeout,
    Invalid,
    Returned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurboReport {
    pub probe_status: TurboProbe,
    pub probe_detail: Option<ProbeDetail>,
    pub probe_low_byte: Option<u8>,
    pub ec_1832: Option<u8>,
    pub active: Option<openme_model::TurboSubmode>,
    pub variant_changed: bool,
}
impl TurboReport {
    pub fn for_snapshot(
        mut self,
        mode: usize,
        pending: bool,
        active: Option<openme_model::TurboSubmode>,
    ) -> Self {
        self.active = active.filter(|_| mode == 2 && !pending);
        if self.active.is_none() {
            self.ec_1832 = None;
        }
        self
    }
    pub fn valid(&self, mode: Option<usize>, pending: bool) -> bool {
        (self.probe_status == TurboProbe::Returned) == self.probe_low_byte.is_some()
            && match self.probe_detail {
                Some(ProbeDetail::UniqueInstance) => self.probe_status == TurboProbe::Returned,
                Some(_) => self.probe_status != TurboProbe::Returned,
                None => true,
            }
            && (self.probe_low_byte == Some(0x55)
                || (self.ec_1832.is_none() && !self.variant_changed))
            && self.active.is_none_or(|active| {
                mode == Some(2)
                    && !pending
                    && self.probe_low_byte == Some(0x55)
                    && self.ec_1832.is_some_and(|v| {
                        (v & 1 != 0) == (active == openme_model::TurboSubmode::Silent)
                    })
            })
    }
}

#[test]
fn r28_turbo_diagnostic_rejects_unconfirmed_and_inconsistent_states() {
    use openme_model::TurboSubmode::*;
    let mut row = TurboReport {
        probe_status: TurboProbe::Returned,
        probe_detail: None,
        probe_low_byte: Some(0x55),
        ec_1832: Some(0xf1),
        active: Some(Silent),
        variant_changed: false,
    };
    assert!(row.valid(Some(2), false));
    row.probe_detail = Some(ProbeDetail::UniqueInstance);
    assert!(row.valid(Some(2), false));
    row.probe_detail = Some(ProbeDetail::MultipleInstances);
    assert!(!row.valid(Some(2), false));
    row.probe_detail = None;
    for (mode, pending, active) in [
        (0, false, Some(Silent)),
        (1, false, Some(Silent)),
        (3, false, Some(Silent)),
        (2, true, Some(Silent)),
        (2, false, None),
    ] {
        let redacted = row.for_snapshot(mode, pending, active);
        assert!(redacted.ec_1832.is_none() && redacted.active.is_none());
    }
    assert!(!row.valid(Some(1), false));
    assert!(!row.valid(Some(2), true));
    row.active = Some(High);
    assert!(!row.valid(Some(2), false));
    row.ec_1832 = Some(0xfe);
    assert!(row.valid(Some(2), false));
    row.probe_low_byte = Some(0x54);
    assert!(!row.valid(Some(2), false));
    row.active = None;
    row.ec_1832 = None;
    row.probe_status = TurboProbe::Timeout;
    assert!(!row.valid(None, false));
    row.probe_low_byte = None;
    assert!(row.valid(None, false));
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileMatch {
    #[default]
    NotChecked,
    EcVerified,
    EcAmbiguous,
    Exact,
    BoardReference,
    Ambiguous,
    NoMatch,
    Manifest,
    External,
    Windows,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChargeCheck {
    Confirmed,
    ManualOnly,
    Legacy,
    IdentityOrController,
    MissingNvram,
    MissingRead,
    ResetUnproven,
    UnknownThreshold,
    SelectorMismatch,
    InvalidReset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModeFlags {
    pub latched: bool,
    pub custom: bool,
    pub ramp: bool,
    pub index: u8,
    pub clamp: u8,
    pub isolated: bool,
    pub table_latched: bool,
    pub trigger_known: bool,
    pub custom_known: bool,
    pub fan_flags_known: bool,
    pub silent_known: bool,
    pub ramp_rate: RampRate,
    pub ap_oem_bit7: bool,
    pub boost: bool,
    pub silent: bool,
    pub trigger_bit3: bool,
    pub trigger_bit5: bool,
    pub table_known: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RampRate {
    Zero,
    R81,
    R83,
    Other,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExitKind {
    Query,
    Cancelled,
    Stop,
    EndSession,
    Abort,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExitTrace {
    pub kind: ExitKind,
    pub sleep_office_enabled: Option<bool>,
    pub last_sleep_office_attempted: Option<bool>,
    pub last_sleep_office_confirmed: Option<bool>,
    pub ap_owned_before: Option<bool>,
    pub return_key_called: bool,
    pub shutdown_recorded: bool,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Summary {
    pub route_reason: RouteReason,
    pub display_topology: DisplayTopology,
    pub integrated_telemetry: bool,
    pub vendor_transport: VendorTransport,
    pub protocol_match: VendorProtocol,
    pub vendor_access: VendorAccess,
    pub startup_vendor_mode: Option<u8>,
    pub startup_white: Option<u8>,
    pub startup_fn_lock: Option<bool>,
    pub startup_mux: Option<bool>,
    pub route: SupportRoute,
    pub model_channel: Option<PanelRoute>,
    pub mode_probe: ChannelState,
    pub native_modes: bool,
    pub custom_slot: bool,
    pub mode_gate: ModeGate,
    pub gpu_switch_mask: u8,
    pub charge_writable: bool,
    pub camera_control: CameraControl,
    pub camera_probe: CameraProbe,
    pub camera_enabled: Option<bool>,
    pub touchpad_probe: ChannelState,
    pub light_probe: ChannelState,
    pub fn_probe: ChannelState,
    pub rpm_probe: [ChannelState; 2],
    pub temperature_probe: ChannelState,
    pub battery_probe: ChannelState,
    pub supply_probe: ChannelState,
    /// Windows ACLineStatus at export. Unknown is never treated as battery.
    pub ac_online: Option<bool>,
    pub last_mode_request: Option<ModeRequest>,
    pub last_mode_key: Option<ModeKeyReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_exit: Option<ExitTrace>,
    pub mode_key_worker: Option<bool>,
    pub mode_key_events: Option<u32>,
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
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModeRequest {
    pub rel_ms: u64,
    pub target: u8,
    pub ac_online: Option<bool>,
    pub outcome: ResultCode,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModeKeyReport {
    pub rel_ms: u64,
    pub target: Option<u8>,
    pub ac_online: Option<bool>,
    pub dispatch: KeyDispatch,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyDispatch {
    Busy,
    NoTarget,
    Rejected,
    Forwarded,
    Resident,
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
pub enum ModeGate {
    Released,
    Unavailable,
    Unknown,
    Pending,
    Vendor,
    Native,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraControl {
    Unavailable,
    NativeEc,
    WindowsDevice,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RouteReason {
    Native,
    Manifest,
    ExternalIsolated,
    WindowsFallback,
    Unavailable,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VendorTransport {
    NotProbed,
    Rejected,
    MiCommon,
    Ip3,
    Oem,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VendorAccess {
    None,
    ReadOnly,
    Stock,
}
fn routing(
    route: SupportRoute,
    panel: Option<PanelRoute>,
    p: PanelRead,
) -> (RouteReason, VendorTransport, VendorAccess, bool) {
    let reason = match route {
        SupportRoute::Native => RouteReason::Native,
        SupportRoute::Declared => RouteReason::Manifest,
        SupportRoute::External => RouteReason::ExternalIsolated,
        SupportRoute::Unsupported if panel.is_some() => RouteReason::WindowsFallback,
        SupportRoute::Unsupported => RouteReason::Unavailable,
    };
    let transport = match panel {
        Some(PanelRoute::T140 | PanelRoute::Mrid6) => VendorTransport::MiCommon,
        Some(PanelRoute::Ip3) => VendorTransport::Ip3,
        Some(PanelRoute::P916) => VendorTransport::Oem,
        _ if p.sensors() => VendorTransport::MiCommon,
        _ if p.vendor == VendorProtocol::TransportRejected => VendorTransport::Rejected,
        _ => VendorTransport::NotProbed,
    };
    let access = if panel.is_some_and(PanelRoute::wmi) {
        VendorAccess::Stock
    } else if p.sensors() {
        VendorAccess::ReadOnly
    } else {
        VendorAccess::None
    };
    (
        reason,
        transport,
        access,
        p.integrated() || panel.is_some_and(PanelRoute::integrated),
    )
}
impl Summary {
    pub fn capture(build: &str, s: &Snapshot) -> Self {
        let p = s.options.panel;
        let route = match s.panel_route {
            Some(PanelRoute::Windows) => SupportRoute::Unsupported,
            Some(PanelRoute::External) => SupportRoute::External,
            Some(_) => SupportRoute::Declared,
            None if s.declarative => SupportRoute::Unsupported,
            None => SupportRoute::Native,
        };
        let read = s.panel_read;
        let (route_reason, vendor_transport, vendor_access, integrated_telemetry) =
            routing(route, s.panel_route, read);
        let gpu = !s.declarative && s.switching.status.confirmed();
        Self {
            version: [0, 7, 7],
            build: build.to_owned(),
            frontend: FRONTEND_CONTRACT,
            device: DEVICE_PROTOCOL,
            disk_max: 10,
            route,
            route_reason,
            display_topology: read.display,
            integrated_telemetry,
            vendor_transport,
            protocol_match: read.vendor,
            vendor_access,
            startup_vendor_mode: read.mode,
            startup_white: read.white,
            startup_fn_lock: read.fn_lock,
            startup_mux: read.mux,
            model_channel: s.panel_route,
            control: s.hardware,
            native_modes: !s.declarative && s.native_modes,
            custom_slot: !s.declarative && s.custom_slot,
            mode_gate: if s.released() {
                ModeGate::Released
            } else if s.hardware == HardwareControl::Unavailable
                || s.declarative && !s.panel_route.is_some_and(PanelRoute::wmi)
            {
                ModeGate::Unavailable
            } else if s.mode_unknown() {
                ModeGate::Unknown
            } else if s.mode_pending {
                ModeGate::Pending
            } else if s.declarative {
                ModeGate::Vendor
            } else {
                ModeGate::Native
            },
            gpu_switch_mask: if s.declarative || s.released() {
                0
            } else {
                s.switching.writable
            },
            charge_writable: !s.released() && s.charge.writable(),
            mode_probe: ChannelState::read(
                !s.declarative || s.panel_route.is_some_and(PanelRoute::wmi),
                (!s.declarative || s.panel_route.is_some_and(PanelRoute::wmi))
                    && s.mode <= 3
                    && !s.mode_pending,
            ),
            camera_control: if s.declarative && s.panel_route.is_some() {
                CameraControl::WindowsDevice
            } else if !s.declarative && s.toggle_caps[3] {
                CameraControl::NativeEc
            } else {
                CameraControl::Unavailable
            },
            camera_probe: if s.declarative {
                s.windows_camera
            } else if s.toggle_caps[3] {
                CameraProbe::Available
            } else {
                CameraProbe::NotProbed
            },
            camera_enabled: (s.toggle_caps[3] && (!s.declarative || s.panel_route.is_some()))
                .then_some(s.toggles[3]),
            touchpad_probe: ChannelState::read(
                s.panel_route.is_some_and(PanelRoute::bld),
                s.toggle_caps[0],
            ),
            light_probe: ChannelState::read(
                matches!(s.panel_route, Some(PanelRoute::T140 | PanelRoute::Ip3)),
                s.lighting.keyboard != Default::default(),
            ),
            fn_probe: ChannelState::read(s.panel_route == Some(PanelRoute::T140), s.toggle_caps[2]),
            rpm_probe: std::array::from_fn(|i| {
                if read.sensors()
                    || s.panel_route.is_some_and(PanelRoute::rpm)
                    || (!s.declarative && i < s.fans.count())
                {
                    ChannelState::NotSampled
                } else {
                    ChannelState::Unavailable
                }
            }),
            temperature_probe: if read.sensors()
                || !s.declarative
                || s.panel_route.is_some_and(PanelRoute::bld)
            {
                ChannelState::NotSampled
            } else {
                ChannelState::Unavailable
            },
            battery_probe: ChannelState::NotSampled,
            supply_probe: ChannelState::NotSampled,
            ac_online: None,
            last_mode_request: None,
            last_mode_key: None,
            previous_exit: None,
            mode_key_worker: None,
            mode_key_events: None,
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
            gpu_selected: (gpu && s.switching.status != GpuStatus::RunningOnly).then_some(s.gpu),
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
        let reads = PanelRead {
            display: s.display_topology,
            vendor: s.protocol_match,
            mode: s.startup_vendor_mode,
            white: s.startup_white,
            fn_lock: s.startup_fn_lock,
            mux: s.startup_mux,
        };
        if s.previous_exit.is_some() && !s.full
            || (s.basic_panel || s.control != HardwareControl::Active)
            && (s.last_mode_request.is_some()
                || s.last_mode_key.is_some()
                || s.mode_key_worker.is_some()
                || s.mode_key_events.is_some())
            || s.mode_key_worker.is_some() != s.mode_key_events.is_some()
            || s.last_mode_request.is_some_and(|r| {
                r.target > 3
                    || !matches!(
                        r.outcome,
                        ResultCode::Confirmed
                            | ResultCode::Rejected
                            | ResultCode::Busy
                            | ResultCode::Unknown
                            | ResultCode::Failed
                            | ResultCode::Sent
                            | ResultCode::SaveFailed
                            | ResultCode::Applied
                            | ResultCode::Detached
                    )
            })
            || s.last_mode_key.is_some_and(|k| {
                k.target.is_some_and(|n| n > 2)
                    || k.target.is_none()
                        != matches!(k.dispatch, KeyDispatch::Busy | KeyDispatch::NoTarget)
            })
        {
            return Err("invalid mode request evidence");
        }
        if m.native.as_ref().is_some_and(|r| {
            route != SupportRoute::Native
                || s.control != HardwareControl::Active
                || m.ec_features.is_none()
                || !r.valid()
        }) || (s.custom_slot && !s.native_modes)
        {
            return Err("invalid native evidence");
        }
        if let Some(t) = m.turbo_submode {
            if s.basic_panel
                || route != SupportRoute::Native
                || s.control != HardwareControl::Active
                || m.ec_features.is_none()
                || !t.valid(s.mode, s.mode_pending)
            {
                return Err("invalid turbo observation");
            }
        }
        if let Some(raw) = &m.unrecognized_mode {
            if s.basic_panel
                || route != SupportRoute::Native
                || s.control != HardwareControl::Active
                || m.ec_features.is_none()
                || !raw.valid()
                || match raw.origin {
                    ModeOrigin::Startup => {
                        m.startup_mode_gap != Some(ModeGap::ConflictingFlags)
                            || m.startup_flags != Some(ModeFlags::from(raw.registers))
                    }
                    ModeOrigin::Reacquire => {
                        raw.stability != ModeStability::StablePair
                            || s.mode.is_some()
                            || !s.mode_pending
                    }
                }
            {
                return Err("invalid unrecognized mode evidence");
            }
        }
        if m.factory.as_ref().is_some_and(|f| {
            s.basic_panel
                || route != SupportRoute::Native
                || s.control != HardwareControl::Active
                || m.ec_features.is_none()
                || !f.valid()
                || f.sources
                    .iter()
                    .enumerate()
                    .any(|(n, v)| *v == CurveSource::Live && (s.mode != Some(n) || s.mode_pending))
        }) {
            return Err("invalid factory observation");
        }
        if s.camera_enabled.is_some() != (s.camera_probe == CameraProbe::Available)
            || !match s.camera_control {
                CameraControl::WindowsDevice => s.basic_panel && s.model_channel.is_some(),
                CameraControl::NativeEc => !s.basic_panel && s.camera_enabled.is_some(),
                CameraControl::Unavailable => {
                    s.model_channel.is_none() && s.camera_probe == CameraProbe::NotProbed
                }
            }
            || !reads.valid(s.model_channel)
            || routing(route, s.model_channel, reads)
                != (
                    s.route_reason,
                    s.vendor_transport,
                    s.vendor_access,
                    s.integrated_telemetry,
                )
            || s.isolated
            || s.route != route
            || (s.model_channel.is_some() && !s.basic_panel)
            || (s.basic_panel
                && matches!(
                    m.profile_match,
                    ProfileMatch::EcVerified
                        | ProfileMatch::EcAmbiguous
                        | ProfileMatch::Exact
                        | ProfileMatch::BoardReference
                        | ProfileMatch::NoMatch
                        | ProfileMatch::Ambiguous
                ))
            || (!s.basic_panel
                && matches!(
                    m.profile_match,
                    ProfileMatch::Manifest | ProfileMatch::External | ProfileMatch::Windows
                ))
            || s.full != full
            || s.version != [0, 7, 7]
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
            || s.gpu_switch_mask & !7 != 0
            || s.charge_writable != (s.control != HardwareControl::Released && s.charge.writable())
            || (s.basic_panel
                && (s.native_modes
                    || s.gpu_switch_mask != 0
                    || m.startup_charge.is_some()
                    || m.startup_flags.is_some()
                    || m.startup_retry
                    || m.reference_tables
                    || m.thermal_encoding_known))
            || m.startup_flags.is_some_and(|f| {
                m.startup_mode_gap != Some(ModeGap::ConflictingFlags)
                    || f.index & !0x1e != 0
                    || f.clamp & !0xb0 != 0
            })
            || (s.basic_panel
                && (s
                    .mode
                    .is_some_and(|m| m > 2 || !s.model_channel.is_some_and(PanelRoute::wmi))
                    || s.gpu_status.is_some()))
            || [s.gpu_running, s.gpu_selected]
                .into_iter()
                .flatten()
                .any(|v| v > 2)
            || (s.gpu_status == Some(GpuStatus::PanelOnly)
                && (s.gpu_switch_mask != 0
                    || s.control != HardwareControl::Active
                    || s.basic_panel))
            || s.gpu_running.is_some() != s.gpu_status.is_some_and(GpuStatus::confirmed)
            || s.gpu_selected.is_some()
                != s.gpu_status
                    .is_some_and(|g| g.confirmed() && g != GpuStatus::RunningOnly)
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
        if text.len() > REPORT_LIMIT {
            return Err("report size");
        }
        Ok(PagePayload::Diagnostics { text, more: false })
    }
    pub fn jsonl(payload: PagePayload, full: bool) -> Checked<Vec<u8>> {
        let PagePayload::Diagnostics { text, more: false } = payload else {
            return Err("wrong live report");
        };
        if text.len() > REPORT_LIMIT {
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
            if out.len() > REPORT_LIMIT {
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

/// Index order: office, balanced, turbo. PL1/PL2/PL4 in each triple.
/// Each curve is the exact 96-byte RAM image in lowercase hex.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FactoryReport {
    pub limits: Option<[u8; 9]>,
    pub limits_source: CurveSource,
    /// One bit per usable PL1/PL2/PL4 triplet. Raw bytes are kept even when
    /// firmware returns a missing or unordered triplet.
    pub limits_valid_mask: u8,
    pub limits_ordered_mask: u8,
    pub curves: [Option<String>; 3],
    pub sources: [CurveSource; 3],
    pub observed_mask: u8,
    pub complete: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CurveSource {
    Missing,
    Live,
    ObservedCache,
}
impl FactoryReport {
    pub fn valid_limits(limits: &[u8; 9]) -> bool {
        Self::ordered_mask(limits) == 7
    }
    pub fn limits_mask(limits: &[u8; 9]) -> u8 {
        use openme_model::baseline::LimitsSample;
        limits.chunks_exact(3).enumerate().fold(0, |mask, (n, v)| {
            let valid = matches!(
                LimitsSample::factory([v[0], v[1], v[2]]),
                LimitsSample::Observed(_)
            );
            mask | (u8::from(valid) << n)
        })
    }
    pub fn ordered_mask(limits: &[u8; 9]) -> u8 {
        limits.chunks_exact(3).enumerate().fold(0, |mask, (n, v)| {
            let valid = v[0] > 0 && v[0] <= v[1] && v[1] <= v[2] && v[2] < 255;
            mask | (u8::from(valid) << n)
        })
    }
    pub fn mark_cached(&mut self) {
        if self.limits.is_some() {
            self.limits_source = CurveSource::ObservedCache;
            for source in &mut self.sources {
                if *source == CurveSource::Live {
                    *source = CurveSource::ObservedCache;
                }
            }
        }
    }
    pub fn encode_curve(bytes: &[u8; 96]) -> Option<String> {
        use std::fmt::Write;
        let mut raw = String::with_capacity(192);
        for v in bytes {
            write!(raw, "{v:02x}").ok()?;
        }
        Self::valid_curve(&raw).then_some(raw)
    }
    pub fn valid_curve(s: &str) -> bool {
        s.len() == 192
            && s.bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            && !s.bytes().all(|c| c == b'0')
            && !s.bytes().all(|c| c == b'f')
    }
    pub fn valid(&self) -> bool {
        use CurveSource::*;
        (match self.limits {
            Some(v) => {
                self.limits_valid_mask == Self::limits_mask(&v)
                    && self.limits_ordered_mask == Self::ordered_mask(&v)
                    && (self.limits_source == Live
                        || self.limits_source == ObservedCache && !self.sources.contains(&Live))
            }
            None => {
                self.limits_valid_mask == 0
                    && self.limits_ordered_mask == 0
                    && self.limits_source == Missing
                    && !self.sources.contains(&ObservedCache)
            }
        }) && self.observed_mask <= 7
            && self.complete == (self.observed_mask == 7)
            && self.sources.iter().filter(|&&s| s == Live).count() <= 1
            && self.curves.iter().enumerate().all(|(n, c)| {
                let seen = self.observed_mask & (1 << n) != 0;
                seen == (self.sources[n] != Missing)
                    && match c {
                        Some(raw) => seen && Self::valid_curve(raw),
                        None => !seen,
                    }
            })
    }
}

impl From<[u8; 11]> for ModeFlags {
    fn from(bytes: [u8; 11]) -> Self {
        let [a, c, i, r, t, s, u, f, l, _, _] = bytes;
        ModeFlags {
            latched: a & 1 != 0,
            custom: u & 1 != 0,
            ramp: r & 128 != 0,
            index: i & 30,
            clamp: c & 0xb0,
            isolated: f & 128 != 0,
            table_latched: l == 4,
            trigger_known: matches!(t & 0x6f, 0 | 8 | 32 | 40),
            custom_known: matches!(u, 64 | 65),
            fan_flags_known: f & !0x88 == 0,
            silent_known: s <= 1,
            ramp_rate: {
                use RampRate::*;
                match r {
                    0 => Zero,
                    0x81 => R81,
                    0x83 => R83,
                    _ => Other,
                }
            },
            ap_oem_bit7: a & 128 != 0,
            boost: c & 64 != 0,
            silent: s == 1,
            trigger_bit3: t & 8 != 0,
            trigger_bit5: t & 32 != 0,
            table_known: matches!(l, 0 | 4),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Eligibility {
    #[default]
    NotObserved,
    Eligible,
    ManualOnly,
    Identity,
    FirmwareSize,
    Missing,
    Sentinel,
    Conflict,
    Unstable,
    Supply,
    FactoryLimits,
    CustomLimits,
    Encoding,
    ActiveThermal,
    NeedsTurbo,
    FanTopology,
    LinkedFans,
    Isolated,
    ForcedCooling,
    InvalidCurve,
    RecoveryUnavailable,
    Route,
    Selector,
    Acpi,
    Sleeping,
    Cached,
    Nvml,
    EcImage,
    Unsupported,
}
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilitiesReport {
    pub preset_mode: Eligibility,
    pub cpu_power: Eligibility,
    pub cpu_thermal: Eligibility,
    pub fan_curve: Eligibility,
    pub gpu_power: Eligibility,
    pub gpu_switch: Eligibility,
    pub battery_charge: Eligibility,
}
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoverySource {
    #[default]
    None,
    LiveFactory,
    PersistedFactory,
    FirmwareZero,
}
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApplyResult {
    #[default]
    NotAttempted,
    Rejected,
    ClockBlocked,
    CoolingConfirmed,
    CoolingUnconfirmed,
    Confirmed,
    ClockIncomplete,
}
/// Closed categories only. Never export raw driver or receipt text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClockFailure {
    Device,
    Display,
    Library,
    Api,
    Init,
    Driver,
    Pci,
    NvmlRead,
    P0Read,
    P0Layout,
    Set,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TuningRejection {
    VariantChanged,
    GpuOwnership,
    Clocks,
    Profile,
    Limits,
    Mode,
    Drift,
    GpuRoute,
    GpuPower,
    DeviceOrSupply,
    FanRecovery,
    FanControl,
    Baseline,
    Thermal,
    Other,
}
impl TuningRejection {
    pub fn classify(reason: &str) -> Self {
        match reason {
            "狂暴子模式已变化，请重新读取" => Self::VariantChanged,
            "显卡功耗归属未确认" => Self::GpuOwnership,
            "频偏恢复未确认" | "频偏能力或双路读数未确认" | "频偏目标缺失" | "频偏需要超级性能" => {
                Self::Clocks
            }
            "方案已变化，请保存后重新读取" => Self::Profile,
            "原厂功耗读数无效" | "CPU 功耗原值无效" => Self::Limits,
            "固件未提供自定义槽" | "请先切换到原厂狂暴档，再重新读取" => {
                Self::Mode
            }
            "设备状态已变化，请重新读取" | "设备或控制状态未确认，请重新读取" => {
                Self::Drift
            }
            "显卡运行模式未确认" => Self::GpuRoute,
            "GPU 功耗能力或设备状态已变化" | "显卡功耗基线已变化，请重新读取" => {
                Self::GpuPower
            }
            "设备或供电已变化，请重新读取" | "请确认供电或开启离电高性能后重新读取" => {
                Self::DeviceOrSupply
            }
            "未确认本机风扇恢复依据"
            | "风扇来源记录失败"
            | "风扇表来源记录保存失败，未应用曲线"
            | "尚未确认本机原厂恢复表，暂禁自定义风扇曲线" => {
                Self::FanRecovery
            }
            "当前风扇通道未确认独立控制"
            | "风扇通道未核验"
            | "强冷已开启，请关闭后再应用曲线"
            | "强冷优先，请关闭强冷后再应用曲线"
            | "双通道风扇未确认"
            | "自定义风扇表格式未确认"
            | "风扇表状态未确认，请重新读取" => Self::FanControl,
            "请重新读取调校状态" | "调校基线已失效，请重新读取" => {
                Self::Baseline
            }
            "温控原值或恢复源未确认"
            | "温控未确认，请保持原值"
            | "无法确认原温控安全，已禁止写入" => Self::Thermal,
            _ => Self::Other,
        }
    }
}
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TuningPass {
    pub custom: Option<[u8; 4]>,
    pub factory: Option<[u8; 9]>,
    pub turbo_tcc: Option<u8>,
    pub gpu_ec: Option<[u8; 4]>,
    pub fan_shape: Option<bool>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RangeSource {
    NvmlDerived,
    CachedNvmlDerived,
}
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TuningTrace {
    // Diagnostic samples never feed back into Evidence or the write grant.
    pub passes: [Option<TuningPass>; 2],
    pub range_source: Option<RangeSource>,
    pub custom_pl: Option<[u8; 3]>,
    pub custom_tcc: Option<u8>,
    pub turbo_tcc: Option<u8>,
    pub gpu_ec: Option<[u8; 4]>,
    pub nvml_range: Option<openme_model::baseline::GpuRange>,
    pub generation: Option<u8>,
    pub fresh: bool,
    pub mode: Option<[u8; 11]>,
    pub power: Option<u8>,
    pub shape_valid: Option<bool>,
    pub latch: Option<u8>,
    pub isolated: Option<u8>,
    pub recovery_source: RecoverySource,
    pub recovery_pinned: bool,
    pub last_apply: ApplyResult,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_rejection: Option<TuningRejection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal_cooling: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prior_clocks_restored: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_failure: Option<ClockFailure>,
    pub failed_stage: Option<crate::TuningStage>,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteEvidence {
    Topology,
    AcpiAndTopology,
    Conflict,
    Unavailable,
}
// Bounded observations only. No routes, permissions or restore records are
// ever constructed from this report. A missing sample is not a zero byte.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeReport {
    pub last_mode_check: Option<ModeCheck>,
    #[serde(default)]
    pub ap_exist_owned: bool,
    pub capabilities: CapabilitiesReport,
    pub tuning: TuningTrace,
    pub last_gpu: Option<GpuObservation>,
    pub startup_mode: Option<[u8; 11]>,
    pub startup_rpm: Option<[u16; 2]>,
    pub turbo_tcc: Option<u8>,
    pub startup_gpu: Option<GpuObservation>,
    pub startup_charge: ChargeBytes,
    pub startup_admission: Option<ChargeAdmission>,
    pub reacquire_admission: Option<ChargeAdmission>,
    pub startup_gate: Option<GateBytes>,
    pub reacquire_charge: Option<ChargeBytes>,
    pub reacquire_support6: Option<u8>,
    pub reacquire_mode: Option<[u8; 11]>,
    pub preset_capture_failed: [bool; 3],
    pub support6: Option<u8>,
    pub nvram_bytes: Option<u16>,
    pub battery: BatteryTrace,
    pub sampling: SensorTrace,
    /// Firmware fan sensor evidence only, separate from live CPU package readings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ec_cpu_043e: Option<EcCpuTrace>,
    pub presets: [Option<PresetSample>; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EcCpuTrace {
    pub first: EcCpuSample,
    pub second: Option<EcCpuSample>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EcCpuSample {
    ReadFailed,
    Invalid(u8),
    Celsius(u8),
}
impl EcCpuSample {
    pub fn classify(raw: Option<u8>) -> Self {
        match raw {
            None => Self::ReadFailed,
            Some(n @ 1..=124) => Self::Celsius(n),
            Some(n) => Self::Invalid(n),
        }
    }
    fn valid(self) -> bool {
        match self {
            Self::ReadFailed => true,
            Self::Invalid(n) | Self::Celsius(n) => self == Self::classify(Some(n)),
        }
    }
}

/// Last pre-write decision only. A passed check is not a mode receipt.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModeCheck {
    pub target: u8,
    pub before: Option<[u8; 11]>,
    pub ec_power: Option<u8>,
    pub gate: ModeGateReason,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModeGateReason {
    Identity,
    ReadFailed,
    Ownership,
    Changed,
    Supply,
    Recovery,
    Entered,
}

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SensorTrace {
    pub cpu_samples: u32,
    pub cpu_missing: u32,
    pub last_cpu_c: Option<u16>,
    pub last_rpm: [Option<u16>; 2],
    // Native HAL has no live package reader. Never substitute a thermal zone or 50 C.
    pub native_cpu: NativeCpu,
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeCpu {
    #[default]
    NotSampled,
    NoLiveReading,
    NativeReaderUnavailable,
    Sampled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresetSample {
    pub mode: [u8; 11],
    pub limits: [u8; 9],
    pub table_status: TableStatus,
    pub table_hex: Option<String>,
    pub variant_isolated: bool,
    pub software_table: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TableStatus {
    ModeUnstable,
    ReadFailed,
    Changed,
    AllZero,
    AllFf,
    Captured,
}
impl TableStatus {
    pub fn capture(table: Option<&[u8; 96]>) -> Self {
        match table {
            None => Self::ReadFailed,
            Some(t) if *t == [0; 96] => Self::AllZero,
            Some(t) if *t == [255; 96] => Self::AllFf,
            Some(_) => Self::Captured,
        }
    }
    fn valid(self, data: Option<&str>) -> bool {
        match data {
            Some(s) => self == Self::Captured && FactoryReport::valid_curve(s),
            None => self != Self::Captured,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirmwareError {
    Missing,
    Denied,
    Buffer,
    Other,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TopologyReason {
    Unobserved,
    DisplaySizes,
    DisplayQuery,
    InactiveTarget,
    UnknownOutput,
    MultiplePanels,
    PanelReadError,
    PanelInstanceError,
    NonPhysicalPanel,
    AdapterNameError,
    PnpList,
    PnpIncomplete,
    PnpInstance,
    PnpEncoding,
    MultipleNv,
    MultipleOther,
    UnexpectedDisplayDevice,
    PnpLimit,
    NoActivePanelPci,
    Ok,
    SourceMismatch,
    TopologyChanged,
    Ambiguous,
    Other,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CpuClass {
    Intel,
    Amd,
    IntelNoIntegrated,
    AmdNoIntegrated,
    Dual,
    RestrictedAmd,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirmwareVariable {
    Privilege,
    Oem,
    UniWill,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuProbeReason {
    Confirmed,
    Identity,
    Cpu,
    Firmware,
    Selector,
    Topology,
    TopologyChanged,
    MissingAcpi,
    Ambiguous,
    Deadline,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelSource {
    Nvidia,
    Integrated,
    NoActivePanel,
    Unknown,
    Mismatch,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GpuObservation {
    pub support_high: bool,
    pub state_high: bool,
    pub acpi_valid: bool,
    pub unexpected_display_count: u16,
    pub route_evidence: RouteEvidence,
    pub cold: Eligibility,
    pub hot: Eligibility,
    pub reason: GpuProbeReason,
    pub firmware_error: Option<FirmwareError>,
    pub variable: FirmwareVariable,
    pub topology_reason: TopologyReason,
    pub cpu_class: Option<CpuClass>,
    pub bytes: Option<u16>,
    pub ap67: Option<u8>,
    pub mode98: Option<u8>,
    pub support: Option<u8>,
    pub state: Option<u8>,
    pub stable: bool,
    pub native_dual: bool,
    pub source: PanelSource,
    pub nvidia: Option<bool>,
    pub other: Option<bool>,
    pub d_before: Option<u8>,
    pub d_after: Option<u8>,
    pub selected: Option<u8>,
    pub running: Option<u8>,
    pub writable: u8,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateBytes {
    pub slot: Option<u8>,
    pub gate: Option<u8>,
    pub storage: Option<u8>,
    pub power: Option<u8>,
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChargeBytes {
    pub upper_raw: Option<u8>,
    pub lower: Option<u8>,
    pub mode: Option<u8>,
}
impl ChargeBytes {
    pub fn from_read(pair: Option<[u8; 2]>, lower: Option<u8>) -> Self {
        Self {
            upper_raw: pair.map(|v| v[0]),
            lower,
            mode: pair.map(|v| v[1]),
        }
    }
}
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatteryTrace {
    pub read: Option<BatterySample>,
    // Newest first. Keep retries separate, including attempts at the same target.
    pub previous: [Option<BatteryAttempt>; 3],
    pub write: Option<BatterySample>,
    pub after_2s: Option<BatteryEffect>,
    pub after_7s: Option<BatteryEffect>,
    pub closing: Option<BatteryEffect>,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatteryAttempt {
    pub write: BatterySample,
    pub after_2s: Option<BatteryEffect>,
    pub after_7s: Option<BatteryEffect>,
    pub closing: Option<BatteryEffect>,
}
impl BatteryTrace {
    pub fn begin(&mut self, sample: BatterySample) {
        if let Some(write) = self.write.replace(sample) {
            self.previous.rotate_right(1);
            self.previous[0] = Some(BatteryAttempt {
                write,
                after_2s: self.after_2s,
                after_7s: self.after_7s,
                closing: self.closing,
            });
        }
        self.after_2s = None;
        self.after_7s = None;
        self.closing = None;
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatterySample {
    pub explicit: bool,
    pub issue: Option<ChargeIssue>,
    pub recheck: Option<ChargeBytes>,
    pub recheck_support6: Option<u8>,
    pub preference_saved: Option<bool>,
    pub before: ChargeBytes,
    pub after: ChargeBytes,
    pub target: Option<u8>,
    pub threshold_readback: Option<u8>,
    pub admission: ChargeAdmission,
    pub result: ChargeOutcome,
    pub support6: Option<u8>,
    pub gate: Option<u8>,
    pub slot: Option<u8>,
    pub storage: Option<u8>,
    pub power: Option<u8>,
    pub lower_sent: Option<bool>,
    pub restored: bool,
    pub owned: bool,
    pub mailbox: Option<MailboxOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mailbox_step: Option<MailboxStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mailbox_detail: Option<ProbeDetail>,
    pub gate_result: Option<GateOutcome>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChargeAdmission {
    Missing,
    CleanReset,
    Preset,
    ManualUnrecognized,
    Sentinel,
    Ineligible,
}
impl ChargeAdmission {
    pub fn eligibility(self) -> Eligibility {
        match self {
            Self::Preset | Self::CleanReset => Eligibility::Eligible,
            Self::ManualUnrecognized => Eligibility::ManualOnly,
            Self::Sentinel => Eligibility::Sentinel,
            Self::Missing => Eligibility::Missing,
            Self::Ineligible => Eligibility::Identity,
        }
    }
    pub fn manual_only(self) -> bool {
        matches!(self, Self::ManualUnrecognized)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChargeIssue {
    Busy,
    NotAdmitted,
    InvalidTarget,
    RecheckMissing,
    SampleChanged,
    CapabilityChanged,
    IdentityChanged,
    UpperWrite,
    SelectorChanged,
    SelectorWrite,
    ReadbackMissing,
    ReadbackMismatch,
    SharedBitsChanged,
    GateUnconfirmed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChargeOutcome {
    ReadOnly,
    Denied,
    Unconfirmed,
    Verified,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MailboxOutcome {
    Verified,
    Unavailable,
    Mismatch,
    IdentityConflict,
    Uncertain,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum GateOutcome {
    Native,
    Unowned,
    Owned,
    Retained { active: bool },
    Reverted,
    Failed,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BeforeRelease {
    pub raw: ChargeBytes,
    pub gate: u8,
    pub slot: u8,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatteryEffect {
    pub elapsed_ms: u32,
    pub before_release: Option<BeforeRelease>,
    pub reason: EffectReason,
    pub target: u8,
    pub holds_slot: bool,
    pub storage_verified: bool,
    pub raw: ChargeBytes,
    pub gate: Option<u8>,
    pub slot: Option<u8>,
    pub storage: Option<u8>,
    pub power: Option<u8>,
    pub phase: ChargePhase,
    pub ownership_saved: Option<bool>,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectReason {
    InactiveReleased,
    EvidenceLost,
    Signal,
    Waiting,
    ReleaseUnconfirmed,
    NoSignal,
}
impl BatterySample {
    fn valid(self) -> bool {
        [self.target, self.threshold_readback]
            .into_iter()
            .flatten()
            .all(|n| matches!(n, 60 | 80 | 100))
            && (self.mailbox.is_some()
                || (self.mailbox_step.is_none() && self.mailbox_detail.is_none()))
            && !(self.restored && (self.explicit || self.admission.manual_only()))
            && (!self.admission.manual_only()
                || (matches!(self.before.upper_raw, Some(0..=254))
                    && matches!(self.before.mode, Some(0..=254))))
            && (!self.admission.manual_only()
                || self.result != ChargeOutcome::Verified
                || self.explicit)
    }
}
fn effects_valid(write: Option<BatterySample>, effects: [Option<BatteryEffect>; 3]) -> bool {
    effects.into_iter().flatten().all(|e| {
        matches!(e.target, 60 | 80)
            && write.and_then(|v| v.target).is_none_or(|n| e.target == n)
            && e.before_release.is_none_or(|v| {
                e.holds_slot && v.slot == 4 && v.raw.upper_raw == Some(e.target) && v.gate & 4 == 0
            })
    })
}
impl NativeReport {
    fn valid(&self) -> bool {
        let b = self.battery;
        self.nvram_bytes.is_none_or(|v| v <= 512)
            && self.last_mode_check.is_none_or(|check| {
                let live = check.before.is_some();
                check.target < 3
                    && match check.gate {
                        ModeGateReason::Identity | ModeGateReason::ReadFailed => !live,
                        _ => live,
                    }
            })
            && self.sampling.cpu_missing <= self.sampling.cpu_samples
            && self
                .ec_cpu_043e
                .is_none_or(|t| t.first.valid() && t.second.is_none_or(EcCpuSample::valid))
            && (self.sampling.native_cpu != NativeCpu::NativeReaderUnavailable
                || (self.sampling.cpu_samples != 0
                    && self.sampling.cpu_missing == self.sampling.cpu_samples
                    && self.sampling.last_cpu_c.is_none()))
            && self.tuning.nvml_range.is_none_or(|r| r.valid())
            && self
                .tuning
                .generation
                .is_none_or(|v| matches!(v, 30 | 40 | 50))
            && self.tuning.range_source
                == self.tuning.nvml_range.map(|_| {
                    if self.tuning.fresh {
                        RangeSource::NvmlDerived
                    } else {
                        RangeSource::CachedNvmlDerived
                    }
                })
            && (!self.tuning.fresh || self.tuning.nvml_range.is_some())
            && (self.tuning.passes[1].is_none() || self.tuning.passes[0].is_some())
            && (self.tuning.last_rejection.is_none()
                || matches!(
                    self.tuning.last_apply,
                    ApplyResult::Rejected | ApplyResult::ClockBlocked
                ))
            && (self.tuning.refusal_cooling.is_none()
                && self.tuning.prior_clocks_restored.is_none()
                || self.tuning.last_rejection.is_some())
            && (self.tuning.failed_stage.is_some()
                == matches!(
                    self.tuning.last_apply,
                    ApplyResult::CoolingConfirmed | ApplyResult::CoolingUnconfirmed
                ))
            && [self.startup_gpu, self.last_gpu]
                .into_iter()
                .flatten()
                .all(|g| {
                    g.acpi_valid
                        == (matches!(g.support, Some(0x55 | 0xaa))
                            && matches!(g.state, Some(0x55 | 0xaa)))
                        && (!g.support_high || g.support.is_some())
                        && (!g.state_high || g.state.is_some())
                        && g.bytes.is_none_or(|v| v <= 512)
                        && g.writable & !7 == 0
                        && [g.selected, g.running]
                            .into_iter()
                            .flatten()
                            .all(|v| v <= 2)
                        && [g.d_before, g.d_after]
                            .into_iter()
                            .flatten()
                            .all(|v| v <= 3)
                })
            && b.read.is_none_or(|v| v.valid())
            && b.write.is_none_or(|v| v.valid())
            && effects_valid(b.write, [b.after_2s, b.after_7s, b.closing])
            && b.previous.into_iter().flatten().all(|a| {
                a.write.valid() && effects_valid(Some(a.write), [a.after_2s, a.after_7s, a.closing])
            })
            && self
                .presets
                .iter()
                .flatten()
                .all(|v| v.table_status.valid(v.table_hex.as_deref()))
    }
}

/// Report-only, never a factory slot or a source of restore parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnrecognizedMode {
    pub origin: ModeOrigin,
    pub stability: ModeStability,
    pub addresses: [u16; 11],
    pub registers: [u8; 11],
    pub table_status: TableStatus,
    pub table_hex: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModeOrigin {
    Startup,
    Reacquire,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModeStability {
    StablePair,
    Single,
    Unstable,
}
impl UnrecognizedMode {
    pub const KEYS: [u16; 11] = [
        1857, 1873, 1963, 1927, 1895, 1115, 1798, 1989, 1990, 1830, 1831,
    ];
    pub fn capture(
        origin: ModeOrigin,
        registers: [u8; 11],
        repeat: Option<[u8; 11]>,
        stable_table: Option<&[u8; 96]>,
    ) -> Self {
        let stability = match repeat {
            Some(v) if v == registers => ModeStability::StablePair,
            Some(_) => ModeStability::Unstable,
            None => ModeStability::Single,
        };
        let table_hex = stable_table
            .filter(|_| stability == ModeStability::StablePair)
            .and_then(FactoryReport::encode_curve);
        Self {
            origin,
            stability,
            addresses: Self::KEYS,
            registers,
            table_status: if stability == ModeStability::StablePair {
                TableStatus::capture(stable_table)
            } else {
                TableStatus::ModeUnstable
            },
            table_hex,
        }
    }
    fn valid(&self) -> bool {
        self.addresses == Self::KEYS
            && self.table_status.valid(self.table_hex.as_deref())
            && (self.stability == ModeStability::StablePair)
                == (self.table_status != TableStatus::ModeUnstable)
    }
}

#[test]
fn r27_raw_triplets_and_conflict_round_trip_without_identity_fields() {
    use CurveSource::*;
    let registers = [129, 16, 16, 131, 0, 1, 64, 0, 4, 0, 0];
    for mask in 0..=7 {
        let raw = std::array::from_fn(|i| {
            if mask & (1 << (i / 3)) != 0 {
                [30, 60, 90][i % 3]
            } else {
                [0, 255, 1][i % 3]
            }
        });
        let factory = FactoryReport {
            limits: Some(raw),
            limits_source: Live,
            limits_valid_mask: mask,
            limits_ordered_mask: mask,
            curves: Default::default(),
            sources: [Missing; 3],
            observed_mask: 0,
            complete: false,
        };
        assert!(factory.valid());
        assert_eq!(FactoryReport::valid_limits(&raw), mask == 7);
        let conflict = UnrecognizedMode::capture(
            ModeOrigin::Reacquire,
            registers,
            Some(registers),
            Some(&[42; 96]),
        );
        let machine = Machine {
            factory: Some(factory.clone()),
            unrecognized_mode: Some(conflict.clone()),
            ..Default::default()
        };
        let bytes = serde_json::to_vec(&machine).unwrap();
        let parsed: Machine = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(parsed.factory, Some(factory));
        assert_eq!(parsed.unrecognized_mode, Some(conflict));
        for key in ["device_key", "serial", "path"] {
            let mut bad = serde_json::to_value(&machine).unwrap();
            bad["unrecognized_mode"][key] = serde_json::json!("private");
            assert!(serde_json::from_value::<Machine>(bad).is_err());
        }
    }
}

#[test]
fn r29_factory_limits_keep_raw_and_distinguish_order_from_usability() {
    let raw = [0, 0, 0, 45, 65, 95, 145, 155, 145];
    assert_eq!(FactoryReport::limits_mask(&raw), 6);
    assert_eq!(FactoryReport::ordered_mask(&raw), 2);
    assert_eq!(FactoryReport::limits_mask(&[255; 9]), 0);
}

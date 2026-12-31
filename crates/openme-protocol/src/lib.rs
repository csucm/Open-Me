//! Unified client contract. No Win32, driver, hardware or installed Core imports.
#![forbid(unsafe_code)]
mod charge;
mod files;
pub use charge::*;
pub mod diagnostics;
mod icc;
pub use icc::*;
pub use openme_model::icc::*;
mod pages;
pub use files::*;
pub use openme_model::plugins::*;
pub use openme_model::service::*;
pub use openme_model::PluginPackageClass;
pub use pages::*;
mod facts;
mod gpu;
mod power;
pub use openme_model::power::{PolicyKey, PowerPlan, PowerSnapshot, Scheme};
pub use power::PowerCommand;
mod sampling;
pub use openme_model::mini::{Demand, MiniLayoutV1, MiniSource};
pub use openme_model::tiles::{TileId, TileOrder};
pub use openme_model::{
    KeyboardCapability, LightingCapabilities, LightingSample, ZoneEdit, ZoneId,
};
pub use sampling::*;
pub mod isolation;
mod session;
pub mod strict_json;
pub mod wire;
pub use facts::*;
pub use openme_model::{tuning_name, FanTopology, TuneBook, TuningAccess};
pub use openme_model::{ColorId, IccProfile, Preferences, Tuning, TurboSubmode};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
pub use session::*;

pub const PROFILE: &str = "V15UnifiedNative1";
pub use openme_model::baseline::GpuPower;
pub use openme_model::baseline::{Observation, Temperature, TuningBaseline};
pub use openme_model::{Choice, Custom, CustomPrompt, GpuStatus, GpuSwitch, IgpuLock};
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum PanelRoute {
    Windows,
    External,
    T140,
    Ip3,
    P916,
    Mrid6,
}
pub use openme_model::service::{PanelAction, PanelMux};
impl PanelRoute {
    pub fn wmi(self) -> bool {
        !matches!(self, Self::Windows | Self::External)
    }
    pub fn integrated(self) -> bool {
        matches!(self, Self::T140 | Self::Ip3 | Self::P916)
    }
    pub fn bld(self) -> bool {
        matches!(self, Self::T140 | Self::Mrid6)
    }
    pub fn rpm(self) -> bool {
        self.bld() || self == Self::P916
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum DisplayTopology {
    #[default]
    NotProbed,
    Integrated,
    Unconfirmed,
    Nvidia,
    Multiple,
    NoPanel,
    Unstable,
}
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum VendorProtocol {
    #[default]
    NotProbed,
    IdentityConflict,
    TopologyConflict,
    TransportRejected,
    T140Read,
    Mrid6Read,
}
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PanelRead {
    pub display: DisplayTopology,
    pub vendor: VendorProtocol,
    // Start-of-session observations, never writable targets.
    pub mode: Option<u8>,
    pub white: Option<u8>,
    pub fn_lock: Option<bool>,
    pub mux: Option<bool>,
}
impl PanelRead {
    pub fn integrated(self) -> bool {
        self.display == DisplayTopology::Integrated
    }
    pub fn sensors(self) -> bool {
        matches!(
            self.vendor,
            VendorProtocol::T140Read | VendorProtocol::Mrid6Read
        )
    }
    pub fn valid(self, route: Option<PanelRoute>) -> bool {
        if self == Self::default() {
            return true;
        }
        if !matches!(route, Some(PanelRoute::Windows | PanelRoute::External))
            || self.mode.is_some_and(|n| n > 2)
            || self.white.is_some_and(|v| v > 3)
        {
            return false;
        }
        match self.vendor {
            VendorProtocol::T140Read => {
                route == Some(PanelRoute::External) && self.integrated() && self.mux.is_none()
            }
            VendorProtocol::Mrid6Read => {
                route == Some(PanelRoute::External)
                    && self.display == DisplayTopology::Nvidia
                    && self.white.is_none()
                    && self.fn_lock.is_none()
            }
            _ => {
                self.mode.is_none()
                    && self.white.is_none()
                    && self.fn_lock.is_none()
                    && self.mux.is_none()
            }
        }
    }
}
/// Windows camera eligibility from the last acquisition. No device identifier
/// crosses the session boundary. The live switch state remains in toggles[3].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraProbe {
    #[default]
    NotProbed,
    Available,
    NoCamera,
    VirtualOnly,
    Ambiguous,
    ExternalOrUnproven,
    UnsupportedState,
    ProbeFailed,
}
pub const FRONTEND_CONTRACT: u16 = 72;
/// The panel must outwait the helper's bounded mutation and query.
pub const STARTUP_TASK_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);
pub const DEVICE_PROTOCOL: u16 = 15;
pub const RETIRED: &[&str] = &[
    "dual-role manifest",
    "Switch/op37",
    "ContentPrepared",
    "Yielding",
    "Full keepalive/15s",
];
pub type Checked<T> = Result<T, &'static str>;

// Internal only. A diagnostic is never authority to discard a fault.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DomainError {
    Peer(&'static str),
    Fatal(&'static str),
}
pub type DomainResult<T> = Result<T, DomainError>;

impl From<&'static str> for DomainError {
    fn from(reason: &'static str) -> Self {
        Self::Fatal(reason)
    }
}
impl DomainError {
    pub fn reason(self) -> &'static str {
        match self {
            Self::Peer(reason) | Self::Fatal(reason) => reason,
        }
    }
}
macro_rules! counter{
    ($($id:ident),*)=>{$(
        #[derive(Clone,Copy,Default,Debug,Serialize,Deserialize,Eq,PartialEq,Ord,PartialOrd)]
        pub struct $id(pub u64);
    )*}
}
counter!(SessionGeneration, WakeSequence, Revision, RequestId);
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct OperationLease {
    pub generation: SessionGeneration,
    pub serial: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Effect {
    Static,
    Rainbow,
    Off,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub enum TuneEdit {
    Select(String),
    Save(Tuning),
    Create(String, Tuning),
    Rename(String),
    Restore,
    RestoreDefaults,
    Delete,
    Ceilings([i32; 3]),
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub enum Command {
    #[cfg(feature = "candidate")]
    Panel {
        action: PanelAction,
        expected: PanelMux,
    },
    #[cfg(feature = "candidate")]
    Hardware {
        active: bool,
        expected: Revision,
    },
    TestOsd,
    Battery(u8),
    ReadGpu,
    SetIgpuUnlock(bool),
    Gpu {
        target: usize,
        expected: usize,
        running: usize,
        epoch: u64,
    },
    White(i32),
    Mode(usize),
    #[cfg(feature = "candidate")]
    TurboSubmode {
        target: TurboSubmode,
        expected: Revision,
    },
    /// Same transaction and receipt as Mode(2), without a standalone mode OSD.
    #[cfg(feature = "candidate")]
    PrepareCustomTurbo,
    Brightness(i32),
    BeginRefresh {
        display: String,
        expected_hz: u16,
        target_hz: u16,
    },
    ConfirmRefresh {
        trial_id: u64,
        display: String,
    },
    RestoreRefresh {
        trial_id: u64,
        display: String,
    },
    LowRefresh(bool),
    Color(usize),
    Lighting(Effect),
    RgbLevel(i32),
    Toggle(usize),
    Rename(String),
    Layout(TileOrder),
    Plugin(PluginEdit),
    SaveMini {
        layout: MiniLayoutV1,
        replace: Option<u64>,
    },
    MockLighting(LightingSample),
    Zone(ZoneId, ZoneEdit),
    MockProfile(usize),
    Preference(Preference),
    Update(UpdateOp),
    Maintain(Maintenance),
    Power(PowerCommand),
    Filter(bool),
    ReadIcc,
    SetAcm(bool),
    SelectIcc(IccId),
    RestoreIcc,
    ImportIcc {
        display_name: String,
        sha256: [u8; 32],
        #[serde(with = "icc::payload")]
        bytes: Vec<u8>,
    },
    SelectColor(ColorId),
    Calibrate {
        preset: ColorId,
        index: usize,
        value: i32,
    },
    ResetColor(ColorId),
    ImportColor {
        preset: ColorId,
        values: [i32; 7],
    },
    ReadTuning,
    ReadTuningAuto,
    Manage {
        active: String,
        edit: TuneEdit,
    },
    ApplyTuning(Tuning),
    /// Candidate-only CPU, cooling and EC power transaction. No clock offsets.
    ApplyCpuFans {
        active: String,
        baseline_id: u64,
        pl1: u8,
        pl2: u8,
        pl4: u8,
        thermal: CpuThermal,
        fans: CpuFans,
        gpu_power: GpuPower,
        offsets: Option<[i32; 2]>,
        ramp_smooth: bool,
        ramp_ms: u16,
    },
    Swatch(usize),
    CustomRgb(u32),
    // Reserved v16 spelling. No longer admitted or applied.
    UndoRgb,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub enum CpuThermal {
    Keep,
    Factory,
    Target(u8),
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub enum CpuFans {
    KeepFactory,
    /// Two eight-point monotonic curves. Raw EC bytes never cross IPC.
    Curve([[u8; 8]; 2]),
}
// Disk Options intentionally omit defaults. The frontend contract always
// carries the entire panel, including the default interval. Decode directly
// to keep duplicate and unknown key rejection on the wire.
#[derive(Serialize, Deserialize)]
#[serde(remote = "PanelPrefs", deny_unknown_fields)]
struct SnapshotPanel {
    sample_ms: u32,
    theme: ThemeChoice,
    auto_hide: bool,
    remember_mini_position: bool,
    #[serde(deserialize_with = "serde::Deserialize::deserialize")]
    mini_position: Option<MiniPosition>,
    motion: usize,
    scope: usize,
    log_level: usize,
    module: usize,
}
#[derive(Serialize, Deserialize)]
#[serde(remote = "Options", deny_unknown_fields)]
struct SnapshotOptions {
    #[serde(with = "SnapshotPanel")]
    panel: PanelPrefs,
    resident: ResidentPrefs,
    restore_mode: bool,
    battery_performance: bool,
    restore_filter: bool,
    startup: bool,
    wake: WakeMode,
    last_mini: bool,
    automatic: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Snapshot {
    pub hardware: HardwareControl,
    pub mini: openme_model::mini::MiniProjection,
    pub lighting: LightingCapabilities,
    pub fans: FanTopology,
    pub switching: GpuSwitch,
    pub custom: Custom,
    /// Separate backend. Only individually confirmed channels may be exposed.
    pub declarative: bool,
    #[serde(deserialize_with = "serde::Deserialize::deserialize")]
    pub panel_route: Option<PanelRoute>,
    pub panel_read: PanelRead,
    pub windows_camera: CameraProbe,
    pub panel_mux: PanelMux,
    pub native_modes: bool,
    pub linked_fans_only: bool,
    pub custom_slot: bool,
    pub mode_pending: bool,
    pub custom_targets: openme_model::CustomTargets,
    #[serde(with = "selection")]
    pub book: TuneBook,
    pub prefs: Preferences,
    pub power: PowerSnapshot,
    #[serde(with = "SnapshotOptions")]
    pub options: Options,
    pub startup_access: StartupAccess,
    pub startup_clock_warning: bool,
    pub maintenance: Option<Maintenance>,
    pub icc_status: IccStatus,
    pub color_status: openme_model::ColorStatus,
    pub revision: Revision,
    pub profile: usize,
    pub mode: usize,
    pub turbo_submode: openme_model::TurboSubmodeState,
    pub gpu: usize,
    pub brightness: i32,
    pub light: i32,
    pub rainbow: bool,
    pub color: usize,
    #[serde(deserialize_with = "required_percent")]
    pub percent: Option<u8>,
    pub charge: ChargeState,
    pub refresh: u16,
    pub rates: Vec<u16>,
    pub display: String,
    pub trial: Option<Trial>,
    pub last_trial: Option<(u64, TrialEnd)>,
    pub low: bool,
    pub toggle_caps: [bool; 9],
    pub toggles: [bool; 9],
    pub name: String,
    pub named_mode: usize,
    pub tiles: TileOrder,
    pub plugins: Plugins,
    #[serde(deserialize_with = "serde::Deserialize::deserialize")]
    pub active_theme: Option<openme_model::ActiveStaticTheme>,
}
// deserialize_with keeps a missing key distinct from an explicit null.
fn required_percent<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u8>, D::Error> {
    match Option::<u8>::deserialize(d)? {
        v @ (None | Some(60 | 80 | 100)) => Ok(v),
        _ => Err(serde::de::Error::custom("invalid battery limit")),
    }
}
pub use openme_model::service::HardwareControl;
impl Snapshot {
    /// Compare a readback against the exact admitted operation. A stored
    /// preference is only allowed to change on a matching explicit selection.
    #[cfg(feature = "candidate")]
    pub fn verify_turbo(&self, cmd: &Command, actual: &Self, outcome: Outcome) -> Checked<()> {
        let target = match cmd {
            Command::TurboSubmode { target, .. } => Some(*target),
            Command::Mode(2) if self.mode != 2 => self.turbo_submode.saved,
            Command::Mode(2) | Command::PrepareCustomTurbo => None,
            _ => return Err("not a turbo command"),
        };
        let mut expected = cmd.apply(self)?;
        let state = actual.turbo_submode;
        if !actual.valid()
            || !self.turbo_submode.supported
            || !state.supported
            || (self.turbo_submode.variant_changed && !state.variant_changed)
            || (target.is_none() && state.variant_changed != self.turbo_submode.variant_changed)
            || (state.saved != self.turbo_submode.saved
                && !matches!(cmd, Command::TurboSubmode { target, .. } if state.saved == Some(*target)))
        {
            return Err("turbo authority or preference changed");
        }
        match outcome {
            Outcome::ReadbackConfirmed
                if !state.pending && target.is_none_or(|v| state.active == Some(v)) =>
            {
                ()
            }
            Outcome::Unknown
                if state.pending
                    && state.active.is_none()
                    && state.saved == self.turbo_submode.saved
                    && target.is_some() =>
            {
                ()
            }
            _ => return Err("invalid turbo readback"),
        }
        expected.turbo_submode = state;
        if (self.toggle_caps[6]
            || (self.native_modes
                && matches!(cmd, Command::Mode(2))
                && outcome == Outcome::ReadbackConfirmed))
            && (actual.toggle_caps[6] || !actual.toggles[6])
        {
            expected.toggle_caps[6] = actual.toggle_caps[6];
            expected.toggles[6] = actual.toggles[6];
        }
        if expected != *actual {
            return Err("unrelated turbo readback change");
        }
        Ok(())
    }
    pub fn initial_hardware() -> HardwareControl {
        if cfg!(feature = "candidate") {
            HardwareControl::Active
        } else {
            HardwareControl::Unavailable
        }
    }
    fn permits_refresh(&self, display: &str, expected: u16, target: u16) -> bool {
        !self.released()
            && self.trial.is_none()
            && display == self.display
            && expected == self.refresh
            && target != expected
            && switchable(expected, &self.rates)
            && self.rates.contains(&target)
    }
    fn permits_low(&self, enable: bool) -> bool {
        !enable || (!self.released() && low_target(self.refresh, &self.rates).is_some())
    }
    pub fn released(&self) -> bool {
        self.hardware == HardwareControl::Released
    }
    /// A mode-uncertain read may expose evidence, but never grants an editable baseline.
    pub fn tuning_read_only(&self) -> bool {
        cfg!(feature = "candidate")
            && (self.mode_unknown() || !self.declarative && !self.custom_slot)
    }
    pub fn mode_unknown(&self) -> bool {
        self.mode == openme_model::MODE_UNKNOWN
    }
    pub fn can_set_igpu_unlock(&self, enable: bool) -> bool {
        !self.released()
            && !self.declarative
            && self.profile != 2
            && self.switching.status.confirmed()
            && self
                .switching
                .candidate_valid(self.gpu, self.prefs.running_gpu)
            && self.switching.grants() == GpuSwitch::soft(!enable, self.switching.soft_hot)
    }
    pub fn tuning_access(&self) -> TuningAccess {
        TuningAccess::new(self.profile == 2, self.prefs.running_gpu, self.fans)
    }
    pub fn lighting(&self) -> openme_model::LightingCapabilities {
        self.lighting
    }
    pub fn valid(&self) -> bool {
        (matches!(self.hardware, HardwareControl::Unavailable)
            == (!cfg!(feature = "candidate") || (self.declarative && self.panel_route.is_none())))
            && self.panel_read.valid(self.panel_route)
            && (self.turbo_submode == Default::default()
                || (cfg!(feature = "candidate")
                    && self.hardware == HardwareControl::Active
                    && !self.declarative
                    && self.profile != 2
                    && self.turbo_submode.supported
                    && (self.turbo_submode.active.is_none()
                        || (self.mode == 2 && !self.mode_pending && !self.turbo_submode.pending))))
            && if self.declarative && self.panel_route.is_some() {
                self.toggle_caps[3] == (self.windows_camera == CameraProbe::Available)
                    && (!self.toggles[3] || self.toggle_caps[3])
            } else {
                self.windows_camera == CameraProbe::NotProbed
            }
            && (!self.custom_slot || self.native_modes)
            && (!self.native_modes || cfg!(feature = "candidate") && !self.declarative)
            && (!self.linked_fans_only || cfg!(feature = "candidate") && !self.declarative)
            && (self.panel_mux == PanelMux::default()
                || self.panel_route == Some(PanelRoute::Mrid6))
            && self.panel_route.is_none_or(|r| {
                self.declarative
                    && (self.profile == 2) == r.integrated()
                    && (!self.toggle_caps[0] || r.bld())
                    && (!self.toggle_caps[2] || r == PanelRoute::T140)
                    && (!self.lighting.white()
                        || matches!(
                            (r, self.lighting.max_level()),
                            (PanelRoute::T140, Some(3)) | (PanelRoute::Ip3, Some(2))
                        ))
            })
            && (!self.released()
                || (self.trial.is_none()
                    && !self.prefs.filter
                    && self.switching.writable == 0
                    && self.custom.applied.is_none()
                    && self.custom_targets == Default::default()))
            && (!self.declarative
                || (cfg!(feature = "candidate")
                    && ((self.mode_unknown() && self.mode_pending)
                        || (self.panel_route.is_some_and(PanelRoute::wmi)
                            && self.mode < 3
                            && !self.mode_pending))
                    && self.fans == FanTopology::Unknown
                    && (if self.profile == 2 {
                        self.switching == GpuSwitch::default()
                    } else {
                        self.switching.status == GpuStatus::Unconfirmed && self.switching.paths == 0
                    })
                    && self.switching.writable == 0
                    && (self.lighting == Default::default()
                        || (self.lighting.white()
                            && matches!(self.lighting.max_level(), Some(2 | 3))
                            && [self.lighting.front, self.lighting.hinge, self.lighting.logo]
                                == [openme_model::ZoneSupport::Unknown; 3]))
                    && self.percent.is_none()
                    && (self.panel_route.is_some()
                        || (self.brightness == -1
                            && self.refresh == 0
                            && self.trial.is_none()
                            && self.power.active_plan.is_empty()
                            && !self.prefs.filter))
                    && ![0, 1, 3].iter().any(|&i| self.power.supply[i].supported)
                    && self.toggle_caps.iter().enumerate().all(|(i, &v)| {
                        !v || matches!(i, 2 | 5)
                            || (self.panel_route.is_some() && matches!(i, 0 | 1 | 3 | 4 | 7 | 8))
                    })
                    && self.book.turbo.is_none()))
            && self.icc_status.valid()
            && self.options.valid()
            && (self.switching.status != GpuStatus::RunningOnly
                || (cfg!(feature = "candidate") && self.gpu == self.prefs.running_gpu))
            && (self.switching.status != GpuStatus::PanelOnly
                || (cfg!(feature = "candidate")
                    && !self.declarative
                    && self.hardware == HardwareControl::Active
                    && self.profile != 2
                    && self.gpu == 0
                    && self.prefs.running_gpu == 0))
            && self.switching.valid(self.profile == 2)
            && (self.switching.status == GpuStatus::Ready || self.switching.epoch > 0)
            && (self.switching.status != GpuStatus::BalanceFailed
                || (self.mode == 3
                    && self.gpu == 0
                    && self.prefs.running_gpu == 0
                    && self.custom.needs_discrete()))
            && (self.switching.status != GpuStatus::Balanced
                || (self.gpu == 0 && self.prefs.running_gpu == 0))
            && self.custom.valid(&self.book)
            && self.custom_targets.valid()
            && (!self.mode_pending
                || (cfg!(feature = "candidate")
                    && self.custom.applied.is_none()
                    && self.custom_targets == Default::default()))
            && (self.custom_targets == Default::default()
                || (cfg!(feature = "candidate")
                    && self.mode == 3
                    && (self.custom_targets.tgp.is_none() || self.tuning_access().discrete)
                    && (self.custom_targets.matched_name.is_none()
                        || self.custom.applied.is_none())))
            && (self.mode != 3
                // A candidate may reconnect to an already active EC custom mode
                // without any proof of which local preset, if any, was applied.
                || (cfg!(feature="candidate") && self.custom.applied.is_none())
                || (self.custom.applied.is_some()
                    && (!self.custom.needs_discrete()
                        || self.tuning_access().discrete
                        || self.switching.status == GpuStatus::BalanceFailed)))
            && self.plugins.valid(&self.tiles)
            && self.mini.valid()
            && self.lighting.valid()
            && self
                .lighting
                .monochrome
                .is_none_or(|m| self.prefs.last_white_level <= m.maximum)
            && self.prefs.valid()
            && (if cfg!(feature = "candidate") {
                self.power.valid_system()
            } else {
                self.power.valid(self.profile)
            })
            && (self.book.valid() || (self.book.items.len() <= 1 && self.book.valid_projection()))
            && (self.profile != 2 || self.book.turbo.is_none())
            && self.color_status.valid(self.prefs.filter)
            && !self.prefs.can_undo
            && (self.lighting().rgb() || self.prefs.custom_rgb.is_none())
            && (!self.lighting().white()
                || self.light == 0
                || self.light == self.prefs.last_white_level)
            && (self.profile != 2 || (self.gpu == 0 && self.prefs.running_gpu == 0))
            && self.revision.0 > 0
            && self.profile <= 2
            && (self.mode <= 3 || (self.mode_unknown() && self.mode_pending))
            && (self.profile != 2 || self.mode != 3)
            && self.gpu <= 2
            && !self.toggles[8]
            && ((10..=100).contains(&self.brightness)
                || (cfg!(feature = "candidate") && (-1..=9).contains(&self.brightness)))
            && self
                .lighting()
                .max_level()
                .map_or(self.light == 0, |n| (0..=n).contains(&self.light))
            && self.color < 8
            && (!self.rainbow || self.lighting().rainbow())
            && self.charge.valid(self.declarative, self.percent)
            && self
                .active_theme
                .as_ref()
                .is_none_or(|theme| cfg!(feature = "candidate") && theme.valid())
            && (self.refresh == 0 || valid_hz(self.refresh))
            && valid_rates(&self.rates)
            && valid_panel(&self.display)
            && self.trial.as_ref().is_none_or(|t| {
                t.valid()
                    && t.display == self.display
                    && t.target_hz == self.refresh
                    && self.rates.contains(&t.previous_hz)
                    && self.rates.contains(&t.target_hz)
                    && self.last_trial.is_none_or(|(id, _)| t.id > id)
            })
            && self.last_trial.is_none_or(|(id, _)| id != 0)
            && self.named_mode <= 3
            && !self.name.trim().is_empty()
            && !self.name.contains('\0')
            && self.name.encode_utf16().count() <= 32
    }
}
#[cfg(feature = "candidate")]
pub const BRIGHTNESS_STEP: &str = "已按面板支持的亮度档位设置";
#[cfg(all(test, feature = "candidate"))]
#[test]
fn dc_power_requires_control_while_local_preferences_remain_available() {
    assert!(!Command::Preference(Preference::BatteryPerformance).released_allowed());
    assert!(Command::Preference(Preference::RestoreMode).released_allowed());
}
impl Command {
    // A powered in-place edit no longer changes mode first. An old baseline
    // must still fail on both sides before it can reserve the device queue.
    pub fn stale_power_edit(&self, last: RequestId) -> bool {
        matches!(self, Self::ApplyCpuFans { baseline_id, gpu_power, .. }
            if *gpu_power != GpuPower::Keep && *baseline_id != last.0)
    }
    /// Q28. Shared by the candidate client and the owning hardware
    /// queue. Unknown commands, including future writes, have no admission.
    #[cfg(feature = "candidate")]
    pub fn candidate_allowed(&self) -> bool {
        matches!(
            self,
            Self::Panel { .. }
                | Self::Toggle(0..=8)
                | Self::Hardware { .. }
                | Self::Mode(0..=2)
                | Self::TurboSubmode { .. }
                | Self::PrepareCustomTurbo
                | Self::Lighting(Effect::Off | Effect::Static | Effect::Rainbow)
                | Self::RgbLevel(0..=4)
                | Self::White(0..=3)
                | Self::Color(0..=7)
                | Self::Swatch(0..=7)
                | Self::CustomRgb(0..=0xffffff)
                | Self::Brightness(10..=100)
                | Self::ReadTuning
                | Self::ReadTuningAuto
                | Self::ApplyCpuFans { .. }
                | Self::Manage {
                    edit: TuneEdit::Save(_)
                        | TuneEdit::Create(..)
                        | TuneEdit::Rename(_)
                        | TuneEdit::Select(_)
                        | TuneEdit::Delete
                        | TuneEdit::Restore
                        | TuneEdit::RestoreDefaults
                        | TuneEdit::Ceilings(_),
                    ..
                }
                | Self::Power(
                    PowerCommand::ReadPower
                        | PowerCommand::SelectPowerPlan { .. }
                        | PowerCommand::SetPowerPolicy {
                            key: PolicyKey::Link
                                | PolicyKey::Office
                                | PolicyKey::Usb
                                | PolicyKey::Recovery
                                | PolicyKey::Master
                                | PolicyKey::DisconnectNet
                                | PolicyKey::BlockAway
                                | PolicyKey::IgnoreSysreq
                                | PolicyKey::DisableWakeTimers
                                | PolicyKey::DeepSleep
                                | PolicyKey::Hibernate30m,
                            ..
                        }
                )
                | Self::ReadGpu
                | Self::SetIgpuUnlock(_)
                | Self::Gpu { target: 0..=2, .. }
                | Self::TestOsd
                | Self::Layout(_)
                | Self::SaveMini { .. }
                | Self::Preference(_)
                | Self::Filter(_)
                | Self::ReadIcc
                | Self::SetAcm(_)
                | Self::SelectIcc(_)
                | Self::ImportIcc { .. }
                | Self::RestoreIcc
                | Self::SelectColor(_)
                | Self::Calibrate { .. }
                | Self::ResetColor(_)
                | Self::ImportColor { .. }
                | Self::Battery(_)
                | Self::LowRefresh(_)
                | Self::BeginRefresh { .. }
                | Self::RestoreRefresh { .. }
                | Self::ConfirmRefresh { .. }
        )
    }
    #[cfg(feature = "candidate")]
    pub fn keyboard_rgb(&self) -> bool {
        matches!(
            self,
            Self::Lighting(_)
                | Self::RgbLevel(_)
                | Self::Color(_)
                | Self::Swatch(_)
                | Self::CustomRgb(_)
        )
    }
    #[cfg(feature = "candidate")]
    fn needs_mode(&self) -> bool {
        matches!(
            self,
            Self::Mode(_)
                | Self::TurboSubmode { .. }
                | Self::PrepareCustomTurbo
                | Self::ApplyCpuFans { .. }
                | Self::ApplyTuning(_)
                | Self::Toggle(6)
        )
    }
    #[cfg(feature = "candidate")]
    pub fn windows_panel(&self) -> bool {
        self.display_edit()
            || self.icc()
            || matches!(
                self,
                Self::Preference(Preference::RestoreFilter)
                    | Self::LowRefresh(_)
                    | Self::Brightness(_)
                    | Self::BeginRefresh { .. }
                    | Self::ConfirmRefresh { .. }
                    | Self::RestoreRefresh { .. }
                    | Self::Power(PowerCommand::ReadPower | PowerCommand::SelectPowerPlan { .. })
                    | Self::Power(PowerCommand::SetPowerPolicy {
                        key: PolicyKey::Master
                            | PolicyKey::DisconnectNet
                            | PolicyKey::BlockAway
                            | PolicyKey::IgnoreSysreq
                            | PolicyKey::DisableWakeTimers
                            | PolicyKey::DeepSleep
                            | PolicyKey::Hibernate30m,
                        ..
                    })
            )
    }
    #[cfg(feature = "candidate")]
    pub fn panel_command(&self) -> bool {
        matches!(
            self,
            Self::Toggle(5)
                | Self::TestOsd
                | Self::Layout(_)
                | Self::SaveMini { .. }
                | Self::Preference(
                    Preference::Theme(_)
                        | Preference::AutoHide(_)
                        | Preference::RememberMiniPosition(_)
                        | Preference::SaveMiniPosition(_)
                        | Preference::Motion(_)
                        | Preference::SampleInterval(_)
                        | Preference::Scope(_)
                        | Preference::LogLevel(_)
                        | Preference::Module(_)
                        | Preference::Resident(_)
                        | Preference::Startup
                        | Preference::Wake(_)
                        | Preference::PresentedMini(_)
                        | Preference::Automatic
                )
        )
    }
    #[cfg(not(feature = "candidate"))]
    pub fn released_allowed(&self) -> bool {
        false
    }
    #[cfg(feature = "candidate")]
    pub fn released_allowed(&self) -> bool {
        if matches!(self, Self::Preference(Preference::BatteryPerformance)) {
            return false;
        }
        matches!(
            self,
            Self::Hardware { active: true, .. }
                | Self::TestOsd
                | Self::Toggle(5 | 7)
                | Self::Layout(_)
                | Self::SaveMini { .. }
                | Self::Preference(_)
                | Self::Manage { .. }
                | Self::LowRefresh(false)
                | Self::ReadIcc
                | Self::Power(
                    PowerCommand::ReadPower
                        | PowerCommand::SetPowerPolicy {
                            key: PolicyKey::Link | PolicyKey::Office,
                            ..
                        }
                )
        )
    }
    #[cfg(feature = "candidate")]
    pub fn candidate_for(&self, s: &Snapshot) -> bool {
        self.candidate_allowed()
            && !(s.linked_fans_only
                && matches!(
                    self,
                    Self::Mode(3)
                        | Self::ApplyTuning(_)
                        | Self::ApplyCpuFans {
                            fans: CpuFans::Curve(..),
                            ..
                        }
                ))
            && !((s.turbo_submode.variant_changed || s.turbo_submode.pending)
                && matches!(
                    self,
                    Self::Mode(3)
                        | Self::PrepareCustomTurbo
                        | Self::ApplyTuning(_)
                        | Self::ApplyCpuFans { .. }
                ))
            && !(matches!(
                s.panel_route,
                Some(PanelRoute::External | PanelRoute::Windows)
            ) && matches!(
                self,
                Self::Panel { .. }
                    | Self::Toggle(0 | 2 | 6)
                    | Self::White(_)
                    | Self::Mode(_)
                    | Self::Preference(Preference::RestoreMode | Preference::BatteryPerformance)
            ))
            && (!s.released() || self.released_allowed())
            && !matches!(self, Self::Hardware {expected,..} if *expected != s.revision || s.trial.is_some())
            && (!matches!(self, Self::Battery(_)) || s.charge.writable())
            && (!s.declarative
                || self.panel_command()
                || (s.panel_route.is_some()
                    && (self.windows_panel() || matches!(self, Self::Panel { .. })))
                || matches!(self, Self::White(_) | Self::Toggle(2))
                || (s.panel_route.is_some_and(PanelRoute::wmi)
                    && matches!(self, Self::Preference(Preference::BatteryPerformance)))
                || (s.panel_route == Some(PanelRoute::T140)
                    && matches!(self, Self::Preference(Preference::RestoreMode))
                    && (s.options.restore_mode
                        || (s.hardware == HardwareControl::Active
                            && !s.mode_pending
                            && s.mode <= 2)))
                || (s.panel_route.is_some()
                    && matches!(
                        self,
                        Self::Hardware { .. }
                            | Self::Toggle(0 | 1 | 3 | 4 | 7 | 8)
                            | Self::Mode(0..=2)
                    )))
            && !(s.mode_unknown() && self.needs_mode())
            && !(!s.custom_slot
                && matches!(
                    self,
                    Self::PrepareCustomTurbo
                        | Self::Mode(3)
                        | Self::ApplyCpuFans { .. }
                        | Self::ApplyTuning(_)
                ))
            && match self {
                Self::TurboSubmode { expected, .. } => {
                    *expected == s.revision
                        && s.hardware == HardwareControl::Active
                        && !s.declarative
                        && s.profile != 2
                        && s.trial.is_none()
                        && !s.mode_pending
                        && s.mode <= 3
                        && s.turbo_submode.supported
                        && !s.turbo_submode.pending
                        && Self::Mode(2).candidate_for(s)
                }
                Self::Panel { action, expected } => {
                    s.panel_route == Some(PanelRoute::Mrid6)
                        && action.valid()
                        && *expected == s.panel_mux
                        && !matches!(action,PanelAction::SetMux(_) if expected.selected_discrete.is_none())
                }
                Self::PrepareCustomTurbo => !s.declarative && Self::Mode(2).candidate_for(s),
                Self::Mode(0..=2) if !s.declarative => s.native_modes && !s.mode_pending,
                // No live plugin registry in the candidate.
                Self::Preference(Preference::Automatic) => {
                    s.startup_access != StartupAccess::NotInstalled
                }
                Self::Preference(Preference::SaveMiniPosition(pos)) => {
                    s.options.panel.remember_mini_position && pos.valid()
                }
                Self::Preference(Preference::Startup) => s.startup_access == StartupAccess::Ready,
                Self::Layout(order) => order
                    .iter()
                    .all(|id| openme_model::tiles::BUILTINS.contains(id)),
                Self::SaveMini { layout, replace } => {
                    layout.valid() && *replace == s.mini.replacement_version()
                }
                Self::Manage { active, .. } => {
                    s.book.valid() && s.book.turbo.is_some() && active == &s.book.active
                }
                Self::SetAcm(_) => s.icc_status.ready() && s.icc_status.acm.writable(),
                op if op.icc_write() => s.icc_status.ready() && op.valid_icc_input(),
                Self::TestOsd => s.toggles[5],
                Self::Toggle(i) => s.toggle_caps.get(*i) == Some(&true),
                Self::White(level) => {
                    (s.declarative || s.lighting.max_level() == Some(2))
                        && s.lighting.white()
                        && s.lighting
                            .max_level()
                            .is_some_and(|max| (0..=max).contains(level))
                }
                Self::Power(op) => op.allowed(&s.power),
                Self::SetIgpuUnlock(enable) => s.can_set_igpu_unlock(*enable),
                Self::ApplyCpuFans {
                    active,
                    baseline_id,
                    pl1,
                    pl2,
                    pl4,
                    thermal,
                    fans,
                    gpu_power,
                    offsets,
                    ramp_ms,
                    ..
                } => {
                    (s.switching.status != GpuStatus::BalanceFailed
                        && s.native_modes
                        && s.custom_slot
                        && (s.fans == FanTopology::Dual || matches!(fans, CpuFans::KeepFactory)))
                        && *offsets == gpu_power.clock_target(&s.book.saved)
                        && (*gpu_power != GpuPower::Keep || s.book.saved.offsets().is_none())
                        && (*gpu_power == GpuPower::Keep
                            || (s.mode <= 3
                                && !s.mode_pending
                                && s.tuning_access().discrete
                                && s.switching.status.confirmed()
                                && gpu_power.matches_tuning(&s.book.saved)))
                        && *baseline_id != 0
                        && active == &s.book.active
                        && s.book.valid()
                        && s.book
                            .selected()
                            .is_some_and(|p| s.tuning_access().allows(p))
                        && (15..=235).contains(pl1)
                        && pl1 <= pl2
                        && *pl2 <= 235
                        && *pl4 >= pl2.saturating_add(20)
                        && ((100..=12700).contains(ramp_ms) && ramp_ms % 100 == 0)
                        && match thermal {
                            CpuThermal::Keep | CpuThermal::Factory => true,
                            CpuThermal::Target(t) => (80..=100).contains(t),
                        }
                        && match fans {
                            CpuFans::KeepFactory => true,
                            CpuFans::Curve(v) => v.iter().all(|curve| {
                                curve.iter().all(|&x| x <= 100)
                                    && curve.windows(2).all(|w| w[0] <= w[1])
                                    && curve.last() == Some(&100)
                            }),
                        }
                }
                Self::Gpu {
                    target,
                    expected,
                    running,
                    epoch,
                } => {
                    s.profile != 2
                        && *expected == s.gpu
                        && *running == s.prefs.running_gpu
                        && *epoch == s.switching.epoch
                        && s.switching.candidate_valid(*expected, *running)
                        && s.switching.candidate_target(*target)
                        // A quiet or user-defined preset can also own EC GPU power.
                        && !(*target == 0 && s.mode == 3)
                }
                _ => true,
            }
            && match self {
                Self::LowRefresh(enable) => s.permits_low(*enable),
                Self::BeginRefresh {
                    display,
                    expected_hz,
                    target_hz,
                } => s.permits_refresh(display, *expected_hz, *target_hz),
                _ => true,
            }
            && (!self.keyboard_rgb() || s.lighting.keyboard == KeyboardCapability::SingleZone)
    }
    /// Both UI and tray must validate the original switch request before
    /// changing mode, then submit it unchanged against the confirmed revision.
    #[cfg(feature = "candidate")]
    pub fn balance_before_igpu(&self, s: &Snapshot) -> bool {
        matches!(self, Self::Gpu { target: 0, .. })
            && s.mode == 3
            && Self::Mode(1)
                .apply(s)
                .is_ok_and(|balanced| self.candidate_for(&balanced))
    }
    pub fn display_edit(&self) -> bool {
        matches!(
            self,
            Self::SelectColor(_)
                | Self::Calibrate { .. }
                | Self::Filter(_)
                | Self::ResetColor(_)
                | Self::ImportColor { .. }
        )
    }
    pub fn is_factory_transition(&self) -> bool {
        #[cfg(feature = "candidate")]
        if matches!(self, Self::TurboSubmode { .. } | Self::PrepareCustomTurbo) {
            return true;
        }
        matches!(self, Self::Mode(0..=2))
    }
    pub fn representative(&self) -> bool {
        matches!(
            self,
            Self::Battery(_)
                | Self::ReadGpu
                | Self::Gpu { .. }
                | Self::White(_)
                | Self::ApplyCpuFans { .. }
        )
    }
    pub fn apply(&self, source: &Snapshot) -> Checked<Snapshot> {
        self.apply_request(source).map_err(DomainError::reason)
    }
    pub fn apply_request(&self, source: &Snapshot) -> DomainResult<Snapshot> {
        if (source.linked_fans_only
            && matches!(
                self,
                Self::Mode(3)
                    | Self::ApplyTuning(_)
                    | Self::ApplyCpuFans {
                        fans: CpuFans::Curve(..),
                        ..
                    }
            ))
            || (source.turbo_submode.variant_changed || source.turbo_submode.pending)
                && matches!(
                    self,
                    Self::Mode(3) | Self::ApplyTuning(_) | Self::ApplyCpuFans { .. }
                )
        {
            return Err(DomainError::Peer("independent fan control unavailable"));
        }
        #[cfg(feature = "candidate")]
        if matches!(self, Self::TurboSubmode { .. }) {
            if !self.candidate_for(source) {
                return Err(DomainError::Peer("turbo submode unavailable or stale"));
            }
            return Self::Mode(2).apply_request(source);
        }
        #[cfg(feature = "candidate")]
        if (source.declarative
            || source.released()
            || matches!(self, Self::Hardware { .. } | Self::Panel { .. }))
            && !self.candidate_for(source)
        {
            return Err(DomainError::Peer("panel-only session"));
        }
        #[cfg(feature = "candidate")]
        if source.mode_unknown() && self.needs_mode()
            || (!source.declarative && !source.native_modes && matches!(self, Self::Mode(0..=2)))
            || (!source.custom_slot
                && matches!(
                    self,
                    Self::PrepareCustomTurbo
                        | Self::Mode(3)
                        | Self::ApplyCpuFans { .. }
                        | Self::ApplyTuning(_)
                ))
        {
            return Err(DomainError::Peer("performance mode unknown"));
        }
        #[cfg(feature = "candidate")]
        if matches!(self, Self::PrepareCustomTurbo) {
            if source.turbo_submode.variant_changed || source.turbo_submode.pending {
                return Err(DomainError::Peer("independent fan control unavailable"));
            }
            return Self::Mode(2).apply_request(source);
        }
        #[cfg(feature = "candidate")]
        if matches!(self, Self::ApplyTuning(_) | Self::Mode(3)) && source.book.turbo.is_none() {
            return Err(DomainError::Fatal("no verified tuning limits"));
        }
        let mut s = source.clone();
        let access = source.tuning_access();
        if s.switching.status == GpuStatus::BalanceFailed && matches!(self, Self::Mode(1)) {
            s.switching.status = GpuStatus::Ready;
        }
        if !s.switching.status.confirmed()
            && !((s.declarative || s.native_modes) && matches!(self, Self::Mode(0..=2)))
            && !(s.native_modes
                && s.switching.status != GpuStatus::BalanceFailed
                && matches!(
                    self,
                    Self::ApplyCpuFans {
                        gpu_power: GpuPower::Keep,
                        offsets: None,
                        ..
                    }
                ))
            && !(cfg!(feature = "candidate") && matches!(self, Self::Manage { .. }))
            && matches!(
                self,
                Self::Gpu { .. }
                    | Self::Mode(_)
                    | Self::Manage { .. }
                    | Self::ApplyTuning(_)
                    | Self::ApplyCpuFans { .. }
            )
        {
            return Err(DomainError::Peer("GPU readback required"));
        }
        match self {
            #[cfg(feature = "candidate")]
            Self::Hardware { active, .. } => {
                s.turbo_submode = Default::default();
                // Retain the observed routes, never a previous write grant.
                s.withdraw_panel_telemetry()?;
                s.switching.revoke();
                if s.switching.status == GpuStatus::BalanceFailed {
                    s.switching.status = GpuStatus::Unconfirmed;
                }
                s.hardware = if *active {
                    HardwareControl::Active
                } else {
                    HardwareControl::Released
                };
                s.custom.applied = None;
                s.custom_targets = Default::default();
                if !*active {
                    s.prefs.filter = false;
                    s.color_status = Default::default();
                }
            }
            // Admission only. Per-scheme state and the resulting readback live on the host.
            Self::Power(op) if op.allowed(&s.power) => (),
            Self::TestOsd if s.toggles[5] => return Ok(s),
            Self::Preference(Preference::SaveMiniPosition(pos))
                if !s.options.panel.remember_mini_position || !pos.valid() =>
            {
                return Err(DomainError::Peer("invalid or disabled Mini position"));
            }
            Self::Preference(key) => s.options.apply(*key),
            Self::Maintain(task) => s.maintenance = Some(*task),
            Self::Update(_) => (),
            Self::Filter(enabled) => s.prefs.filter = *enabled,
            #[cfg(feature = "candidate")]
            Self::Panel { .. } => (),
            Self::ReadIcc => (),
            Self::SetAcm(_) if !s.icc_status.ready() || !s.icc_status.acm.writable() => {
                return Err(DomainError::Fatal("ACM unavailable"));
            }
            op if op.icc_write() && op.valid_icc_input() => {
                s.prefs.filter = false;
                s.color_status = Default::default();
                if !cfg!(feature = "candidate") {
                    simulate_icc_write(op, &mut s, source.prefs.filter)?;
                }
            }
            Self::SelectColor(id) if s.prefs.color.ids().any(|item| item == *id) => {
                s.prefs.color.selected = *id;
                s.prefs.filter = true;
            }
            Self::Calibrate {
                preset,
                index,
                value,
            } => {
                let mut values = *s.prefs.color.active();
                *values.get_mut(*index).ok_or("bad color parameter")? = *value;
                if !s.prefs.color.replace(*preset, values) {
                    return Err(DomainError::Fatal("color preset changed"));
                }
            }
            Self::ResetColor(id) => {
                let factory = id.factory().ok_or("no factory preset")?;
                if !s.prefs.color.replace(*id, factory) {
                    return Err(DomainError::Fatal("color preset changed"));
                }
            }
            Self::ImportColor { preset, values } => {
                if !s.prefs.color.import_preset(*preset, *values) {
                    return Err(DomainError::Peer("invalid color preset"));
                }
                s.prefs.color.selected = *preset;
            }
            Self::Manage { active, edit }
                if s.book.valid() && s.book.turbo.is_some() && *active == s.book.active =>
            {
                let b = &mut s.book;
                match edit {
                    TuneEdit::Save(t)
                        if b.selected().is_some_and(|p| access.allows(p)) && b.fits(t) =>
                    {
                        b.saved = access.merge(*t, b.saved)
                    }
                    TuneEdit::Create(name, t)
                        if b.fits(t)
                            && b.create(
                                name,
                                access.merge(
                                    *t,
                                    openme_model::TuningAccess::creation_seed(s.prefs.tuning),
                                ),
                            ) =>
                    {
                        ()
                    }
                    TuneEdit::Rename(name)
                        if tuning_name(name) && b.name_available(name, false) =>
                    {
                        b.items
                            .iter_mut()
                            .find(|p| p.id == *active)
                            .ok_or("missing preset")?
                            .name
                            .clone_from(name);
                    }
                    TuneEdit::Restore
                        if b.selected().is_some_and(|p| access.allows(p)) && b.restore() =>
                    {
                        b.saved = access.merge(b.saved, source.book.saved);
                        b.saved.values[6..8].fill(0);
                    }
                    TuneEdit::Ceilings(values) => b.ceilings = *values,
                    // Details of the newly selected entry are supplied by the host.
                    TuneEdit::Select(id)
                        if b.items.iter().any(|p| p.id == *id && access.allows(p)) =>
                    {
                        b.active.clone_from(id)
                    }
                    TuneEdit::Delete if b.remove_selected() => (),
                    TuneEdit::RestoreDefaults if b.restore_defaults() => {
                        if let Some(old) = &mut s.custom.applied {
                            if let Some(item) = b.items.iter().find(|p| p.id == old.id) {
                                old.name.clone_from(&item.name);
                            }
                        }
                    }
                    _ => return Err(DomainError::Fatal("invalid preset edit")),
                }
                match edit {
                    // A local save establishes a durable shortcut even if the
                    // user never selected a different row or applied it yet.
                    TuneEdit::Save(_) | TuneEdit::Select(_) | TuneEdit::Create(..) => {
                        s.custom.choice = Choice::Selected(b.active.clone())
                    }
                    TuneEdit::Delete => {
                        if matches!(&s.custom.choice, Choice::Selected(id) if id == active) {
                            s.custom.choice = Choice::Missing;
                        }
                        // Deleting the catalogue row never changes applied watts.
                        if let Some(item) = s.custom.applied.as_mut().filter(|p| p.id == *active) {
                            item.name = "已应用参数".into();
                        }
                    }
                    TuneEdit::Rename(_) | TuneEdit::Restore
                        if s.custom.applied.as_ref().is_some_and(|p| p.id == *active) =>
                    {
                        s.custom.applied = Some(b.current().clone())
                    }
                    _ => (),
                }
            }
            Self::ReadTuning | Self::ReadTuningAuto => (),
            Self::ApplyTuning(t)
                if s.book.selected().is_some_and(|p| access.allows(p)) && s.book.fits(t) =>
            {
                s.custom.choice = Choice::Selected(s.book.active.clone());
                s.custom.applied = Some(s.book.current().clone());
                s.book.saved = access.merge(*t, s.book.saved);
                s.prefs.tuning = access.merge(*t, s.prefs.tuning);
                s.mode = 3;
            }
            Self::ApplyCpuFans {
                active,
                pl1,
                pl2,
                pl4,
                thermal,
                fans,
                gpu_power,
                offsets,
                ramp_smooth,
                ramp_ms,
                baseline_id,
            } => {
                #[cfg(feature = "candidate")]
                if !self.candidate_for(source) {
                    return Err(DomainError::Peer("CPU 调校范围无效"));
                }
                if !cfg!(feature = "candidate") || *baseline_id == 0 || &s.book.active != active {
                    return Err(DomainError::Peer("CPU 调校基线无效"));
                }
                let mut t = s.prefs.tuning;
                t.values[0] = i32::from(*pl1);
                t.values[1] = i32::from(*pl2);
                t.values[2] = i32::from(*pl4);
                match thermal {
                    CpuThermal::Keep => (),
                    CpuThermal::Factory => t.temp_limit = false,
                    CpuThermal::Target(v) => {
                        t.temp_limit = true;
                        t.values[3] = i32::from(*v);
                    }
                }
                if let Some((base, boost)) = gpu_power.target() {
                    t.values[4] = i32::from(base);
                    t.turbo = gpu_power.is_super();
                    t.boost = boost > 0 && !t.turbo;
                    t.values[5] = i32::from(boost);
                }
                t.values[6..8].copy_from_slice(&offsets.unwrap_or_default());
                t.smooth = *ramp_smooth;
                t.values[8] = i32::from(*ramp_ms);
                if let CpuFans::Curve(curve) = fans {
                    t.custom_fans = true;
                    t.fans = *curve;
                } else {
                    t.custom_fans = false;
                }
                if !s.book.fits(&t) {
                    return Err(DomainError::Peer("CPU 调校超出已确认软上限"));
                }
                s.prefs.tuning = t;
                if offsets.is_some() {
                    s.startup_clock_warning = false;
                }
                s.custom_targets = openme_model::CustomTargets {
                    pl1: Some(*pl1),
                    tgp: match gpu_power {
                        GpuPower::Keep => None,
                        _ => Some((t.values[4] + t.values[5]) as u16),
                    },
                    matched_name: None,
                };
                s.custom.choice = Choice::Selected(s.book.active.clone());
                s.custom.applied = Some(s.book.current().clone());
                s.mode = 3;
            }
            Self::CustomRgb(rgb) if s.lighting().rgb() && *rgb <= 0xffffff => {
                s.prefs.custom_rgb = Some(*rgb);
                s.rainbow = false;
                s.light = s.light.max(1);
                // An all-zero EC triplet is off. Keep the last palette choice for power-on.
                #[cfg(feature = "candidate")]
                if *rgb == 0 && s.lighting.keyboard == KeyboardCapability::SingleZone {
                    s.light = 0;
                    s.prefs.custom_rgb = None;
                }
            }
            Self::Swatch(i) if s.lighting().rgb() => {
                s.prefs.custom_rgb = None;
                s.rainbow = false;
                s.color = *i;
                s.light = s.light.max(1);
            }
            Self::Battery(n) => {
                if !s.charge.writable() {
                    return Err(DomainError::Peer("charge unavailable"));
                }
                s.percent = Some(*n);
                s.charge.phase = ChargePhase::Unknown;
                s.charge.reached = Signal::Unknown;
                s.charge.gate_active = Signal::Unknown;
                s.charge.override_owned = Signal::Unknown;
            }
            Self::SetIgpuUnlock(enable) if s.can_set_igpu_unlock(*enable) => {
                s.switching = GpuSwitch {
                    epoch: s
                        .switching
                        .epoch
                        .checked_add(1)
                        .ok_or("GPU epoch exhausted")?,
                    status: s.switching.status,
                    ..GpuSwitch::soft(*enable, s.switching.soft_hot)
                };
            }
            Self::ReadGpu if s.profile != 2 => {
                #[cfg(feature = "candidate")]
                {
                    s.switching.epoch = s
                        .switching
                        .epoch
                        .checked_add(1)
                        .ok_or("GPU epoch exhausted")?;
                }
                if matches!(
                    s.switching.status,
                    GpuStatus::Unconfirmed | GpuStatus::PanelOnly
                ) {
                    s.switching.status = GpuStatus::Ready;
                }
            }
            Self::Gpu {
                target,
                expected,
                running,
                epoch,
            } if *expected == s.gpu
                && s.profile != 2
                && *running == s.prefs.running_gpu
                && *epoch == s.switching.epoch
                && s.switching.permits(*target) =>
            {
                #[cfg(feature = "candidate")]
                if !s.switching.candidate_valid(*expected, *running)
                    || !s.switching.candidate_target(*target)
                {
                    return Err(DomainError::Fatal("candidate GPU transition denied"));
                }
                s.gpu = *target;
                s.switching.epoch = epoch.checked_add(1).ok_or("GPU epoch exhausted")?;
                s.switching.status = GpuStatus::Ready;
                if s.switching.hot(*running, *target) {
                    s.prefs.running_gpu = *target;
                    if *target == 0 && s.mode == 3 && s.custom.needs_discrete() {
                        s.mode = 1;
                        s.switching.status = GpuStatus::Balanced;
                    }
                }
            }
            Self::White(v) if s.lighting().white() => {
                s.light = *v;
                if *v > 0 {
                    s.prefs.last_white_level = *v;
                }
            }
            Self::RgbLevel(v) if s.lighting().rgb() => s.light = *v,
            Self::Mode(3) => {
                if s.custom.blocked(&s.book, access).is_some() {
                    return Err(DomainError::Peer("custom selection unavailable"));
                }
                s.prefs.tuning = access.merge(s.book.saved, s.prefs.tuning);
                s.custom.applied = Some(s.book.current().clone());
                s.mode = 3;
            }
            Self::Mode(v) => s.mode = *v,
            Self::Brightness(v @ 10..=100) if s.brightness >= 0 => s.brightness = *v,
            Self::BeginRefresh {
                display,
                expected_hz,
                target_hz,
            } if s.permits_refresh(display, *expected_hz, *target_hz) => s.refresh = *target_hz,
            Self::ConfirmRefresh { .. } | Self::RestoreRefresh { .. } => (), // Ticket checked separately at both endpoints.
            Self::LowRefresh(v) if s.permits_low(*v) => s.low = *v,
            Self::Color(v) if s.lighting().rgb() && (!s.rainbow || s.light == 0) => {
                s.prefs.custom_rgb = None;
                s.color = *v;
                s.light = s.light.max(1);
                s.rainbow = false
            }
            Self::Lighting(effect) if s.lighting().rgb() => {
                if *effect != Effect::Off {
                    s.rainbow = matches!(effect, Effect::Rainbow);
                }
                s.light = if *effect == Effect::Off {
                    0
                } else {
                    s.light.max(1)
                };
            }
            Self::Toggle(i) if *i < 8 && s.toggle_caps[*i] => s.toggles[*i] = !s.toggles[*i],
            Self::Toggle(8) if s.toggle_caps[8] => (),
            Self::Rename(name) => {
                s.name = name.clone();
                s.named_mode = s.mode;
            }
            Self::Plugin(op) => s.plugins.edit(*op, &mut s.tiles)?,
            Self::Layout(order) => s.tiles.clone_from(order),
            Self::SaveMini { layout, replace }
                if layout.valid() && *replace == s.mini.replacement_version() =>
            {
                s.mini.effective.clone_from(layout);
                s.mini.source = MiniSource::Saved;
            }
            Self::Zone(id, edit) => {
                if !s.lighting.edit(*id, *edit) {
                    return Err(DomainError::Fatal("undeclared zone operation"));
                }
            }
            Self::MockLighting(kind) => {
                s.lighting = LightingCapabilities::example(*kind);
                s.prefs.can_undo = false;
                s.prefs.custom_rgb = None;
                s.rainbow = false;
                s.light = s.lighting.max_level().unwrap_or(0).min(3);
                if s.lighting.white() {
                    s.prefs.last_white_level = s.light;
                }
            }
            Self::MockProfile(p) => {
                s.lighting = LightingCapabilities::simulated(*p);
                s.book.capability(*p);
                s.profile = *p;
                s.switching = GpuSwitch::simulated(*p);
                s.fans = FanTopology::Dual;
                s.power.supply = s.power.supply.map(|v| {
                    openme_model::power::Policy::supply(v.key, *p, v.enabled == Some(true))
                });
                s.prefs.can_undo = false;
                s.prefs.running_gpu = if *p == 2 { 0 } else { 1 };
                s.gpu = s.prefs.running_gpu;
                if *p == 2 {
                    s.mode = s.mode.min(2)
                }
                if s.lighting().white() {
                    s.prefs.custom_rgb = None;
                    if s.light > 0 {
                        s.light = s.prefs.last_white_level;
                    }
                    s.rainbow = false;
                }
            }
            _ => {
                return Err(DomainError::Peer(
                    "unsupported command for current snapshot",
                ))
            }
        }
        if matches!(
            self,
            Self::Mode(_) | Self::ApplyTuning(_) | Self::ApplyCpuFans { .. }
        ) {
            s.mode_pending = false;
        }
        if s.mode != 2 || s.mode_pending {
            s.turbo_submode.active = None;
        }
        if s.mode != 3 {
            s.custom_targets = Default::default();
        } else if s.switching != source.switching || s.prefs.running_gpu != source.prefs.running_gpu
        {
            s.custom_targets.tgp = None;
            s.custom_targets.matched_name = None;
        } else if matches!(self, Self::Manage { .. }) && s.book.items != source.book.items {
            s.custom_targets.matched_name = None;
        }
        if self.display_edit() {
            use openme_model::{ColorStage, ColorStatus};
            let stage = if s.prefs.filter {
                if cfg!(feature = "candidate") {
                    ColorStage::Unconfirmed
                } else {
                    ColorStage::Simulated
                }
            } else {
                ColorStage::Off
            };
            s.color_status = ColorStatus {
                matrix: stage,
                gamma: stage,
            };
        }
        s.revision = Revision(s.revision.0.checked_add(1).ok_or("revision exhausted")?);
        if !s.valid() {
            return Err(DomainError::Peer("invalid payload"));
        }
        Ok(s)
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Frame<T> {
    pub profile: String,
    pub frontend_contract: u16,
    pub device_protocol: u16,
    pub session_generation: SessionGeneration,
    pub operation_lease: OperationLease,
    pub payload: T,
}
impl<T> Frame<T> {
    pub fn new(lease: OperationLease, payload: T) -> Self {
        Self {
            profile: PROFILE.into(),
            frontend_contract: FRONTEND_CONTRACT,
            device_protocol: DEVICE_PROTOCOL,
            session_generation: lease.generation,
            operation_lease: lease,
            payload,
        }
    }
    pub fn encode(&self) -> Checked<Vec<u8>>
    where
        T: Serialize,
    {
        serde_json::to_vec(self).map_err(|_| "cannot encode frame")
    }
    pub fn decode(bytes: &[u8], lease: OperationLease, limit: usize) -> Checked<Self>
    where
        T: DeserializeOwned,
    {
        if bytes.is_empty() || bytes.len() > limit.min(8 << 20) {
            return Err("frame length");
        }
        let (mut string, mut escape, mut depth) = (false, false, 0u32);
        for &b in bytes {
            if escape {
                escape = false;
                continue;
            }
            match b {
                b'\\' if string => escape = true,
                b'"' => string = !string,
                b'{' | b'[' if !string => {
                    depth += 1;
                    if depth > 12 {
                        return Err("frame depth");
                    }
                }
                b'}' | b']' if !string => depth = depth.checked_sub(1).ok_or("unbalanced")?,
                _ => (),
            }
        }
        // Deserialize directly, never via Value (which silently collapses duplicate keys).
        let frame: Self = serde_json::from_slice(bytes).map_err(|_| "invalid frame")?;
        if frame.profile != PROFILE
            || frame.frontend_contract != FRONTEND_CONTRACT
            || frame.device_protocol != DEVICE_PROTOCOL
            || lease.generation.0 == 0
            || lease.serial == 0
            || frame.session_generation != lease.generation
            || frame.operation_lease != lease
        {
            return Err("profile or lease mismatch");
        }
        Ok(frame)
    }
}

#[cfg(test)]
mod native_plugin_contract_tests {
    use openme_model::plugin_package::{Approval, PluginManifest};

    #[test]
    fn shared_manifest_is_strict_and_rejects_code_in_static_packages() {
        let raw = r#"{
            "apiMajor":1,
            "id":"sample-theme",
            "name":"Sample",
            "version":"1.0.0",
            "entryAssembly":"",
            "entryType":"",
            "permissions":["ui.theme"],
            "background":false,
            "platform":{
                "schemaVersion":1,
                "runtime":"static",
                "requiredCapabilities":["ui.theme"],
                "optionalCapabilities":[],
                "contributions":{"pages":[],"theme":[],"motions":[],"keys":[],"policies":[]}
            }
        }"#;
        let manifest: PluginManifest = serde_json::from_str(raw).unwrap();
        assert!(manifest.validate(true).is_ok());

        let with_unknown =
            raw.replace("\"background\":false,", "\"background\":false,\"extra\":1,");
        assert!(serde_json::from_str::<PluginManifest>(&with_unknown).is_err());

        let mut code_decl = serde_json::from_str::<serde_json::Value>(raw).unwrap();
        code_decl["entryAssembly"] = serde_json::json!("sample.dll");
        code_decl["entryType"] = serde_json::json!("Sample.Entry");
        assert!(serde_json::from_value::<PluginManifest>(code_decl)
            .unwrap()
            .validate(true)
            .is_err());
    }

    #[test]
    fn approval_checks_version_and_permission_catalogue() {
        let approval = Approval {
            version: 1,
            plugin_id: "sample-theme".into(),
            package_digest: "a".repeat(64),
            permissions: vec!["ui.theme".into()],
        };
        assert!(approval.validate());
        let mut unknown = approval.clone();
        unknown.version = 2;
        assert!(!unknown.validate());
        let mut unsupported = approval;
        unsupported.permissions.push("private.exec".into());
        assert!(!unsupported.validate());
    }
}

#[cfg(feature = "candidate")]
impl Snapshot {
    /// Only a new observation may replace device facts. Never import a local
    /// preference, a saved plan, a wider device family or a trial from it.
    pub fn verify_control(&self, active: bool, outcome: Outcome, actual: &Self) -> Checked<()> {
        let mut expected = Command::Hardware {
            active,
            expected: self.revision,
        }
        .apply(self)?;
        match (active, outcome) {
            (false, Outcome::ReadbackConfirmed) => (),
            (false, Outcome::Unknown) => {
                expected = self.clone();
                expected.revision =
                    Revision(self.revision.0.checked_add(1).ok_or("revision exhausted")?);
                expected.prefs.filter = false;
                expected.color_status = Default::default();
            }
            (true, Outcome::Unknown) => {
                expected.hardware = HardwareControl::Released;
            }
            (true, Outcome::ReadbackConfirmed) => {
                if self.prefs.filter
                    || (actual.mode_pending && !actual.mode_unknown() && actual.mode != 3)
                    || (actual.mode_unknown() && actual.toggle_caps[6])
                {
                    return Err("invalid control observation");
                }
                if self.panel_route.is_some() {
                    if actual.panel_route != self.panel_route
                        || actual.switching != expected.switching
                        || actual.charge != self.charge
                        || actual.power.supply[2..] != self.power.supply[2..]
                        || actual.startup_clock_warning != self.startup_clock_warning
                    {
                        return Err("panel observation changed unrelated hardware");
                    }
                    if matches!(
                        self.panel_route,
                        Some(PanelRoute::External | PanelRoute::Windows)
                    ) && self.charge.route != ChargeRoute::LegacyBlocked
                    {
                        expected.panel_read = actual.panel_read;
                    }
                    expected.windows_camera = actual.windows_camera;
                    expected.panel_mux = actual.panel_mux;
                    expected.lighting = actual.lighting;
                    expected.light = actual.light;
                    expected.prefs.last_white_level = actual.prefs.last_white_level;
                }
                if !self.declarative && self.panel_route.is_none() {
                    // A fresh native observation can change fan capabilities only.
                    // GPU grants stay revoked until an independent GPU read.
                    expected.fans = actual.fans;
                    expected.native_modes = actual.native_modes;
                    expected.custom_slot = actual.custom_slot;
                    if actual.book.turbo.is_some()
                        && (actual.tuning_read_only() || actual.declarative)
                    {
                        return Err("invalid observed tuning reference");
                    }
                    expected
                        .book
                        .project_turbo(actual.book.turbo, Some(&self.book));
                }
                expected.mode = actual.mode;
                expected.mode_pending = actual.mode_pending;
                expected.turbo_submode = actual.turbo_submode;
                expected.startup_clock_warning = actual.startup_clock_warning;
                expected.brightness = actual.brightness;
                expected.display.clone_from(&actual.display);
                expected.refresh = actual.refresh;
                expected.rates.clone_from(&actual.rates);
                if !self.charge.compatible(actual.charge)
                    || !matches!(
                        actual.charge.phase,
                        ChargePhase::Unknown | ChargePhase::NoLimit
                    )
                    || actual.charge.override_owned != Signal::Unknown
                    || actual.charge.gate_active != Signal::Unknown
                {
                    return Err("invalid control charge observation");
                }
                expected.percent = actual.percent;
                expected.charge = actual.charge;
                if self.lighting.white() {
                    expected.light = actual.light;
                    expected.prefs.last_white_level = actual.prefs.last_white_level;
                }
                if self.lighting.rgb() {
                    expected.light = actual.light;
                    expected.rainbow = actual.rainbow;
                    expected.color = actual.color;
                    expected.prefs.custom_rgb = actual.prefs.custom_rgb;
                }
                expected.power = actual.power.clone();
                expected.power.supply[2] = self.power.supply[2].clone();
                expected.power.supply[3] = self.power.supply[3].clone();
                for i in [0, 1, 2, 3, 4, 6, 7] {
                    expected.toggle_caps[i] = actual.toggle_caps[i];
                    expected.toggles[i] = actual.toggles[i];
                }
            }
            _ => return Err("invalid authority result"),
        }
        if actual.valid() && *actual == expected {
            Ok(())
        } else {
            Err("control projection mismatch")
        }
    }
}

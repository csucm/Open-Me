//! Typed service views. Only the authenticated storage reply carries a display path.
pub const MAX_PANEL_RATES: usize = 16;
pub fn valid_hz(hz: u16) -> bool {
    (24..=1000).contains(&hz)
}
pub fn valid_rates(rates: &[u16]) -> bool {
    rates.len() <= MAX_PANEL_RATES
        && rates.iter().copied().all(valid_hz)
        && rates.windows(2).all(|pair| pair[0] < pair[1])
}
pub fn switchable(hz: u16, rates: &[u16]) -> bool {
    rates.len() >= 2 && valid_rates(rates) && rates.contains(&hz)
}
pub fn low_target(hz: u16, rates: &[u16]) -> Option<u16> {
    if !switchable(hz, rates) {
        return None;
    }
    rates.iter().copied().find(|&rate| rate >= 48 && rate < hz)
}

mod community;
mod storage;
pub use community::*;
pub use storage::*;
mod resident;
pub use resident::*;
use serde::{Deserialize, Serialize};
/// Availability comes from the installed task owner, never from saved options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StartupAccess {
    #[default]
    NotInstalled,
    Unconfirmed,
    Ready,
}

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum WakeMode {
    RememberLast,
    #[default]
    Mini,
    Full,
}
impl WakeMode {
    pub const ALL: [Self; 3] = [Self::RememberLast, Self::Mini, Self::Full];
}
#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum ThemeChoice {
    #[default]
    FollowSystem,
    Light,
    Dark,
}
impl ThemeChoice {
    pub const ALL: [Self; 3] = [Self::FollowSystem, Self::Light, Self::Dark];
    pub fn dark(self, system: impl FnOnce() -> bool) -> bool {
        match self {
            Self::FollowSystem => system(),
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

// Win32's display name, not a hardware identifier. Keep actions and snapshots Copy.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(try_from = "String", into = "String")]
pub struct DisplayName([u8; 32]);
impl TryFrom<String> for DisplayName {
    type Error = &'static str;
    fn try_from(name: String) -> Result<Self, Self::Error> {
        let mut bytes = [0; 32];
        if name.trim().is_empty()
            || name.len() > bytes.len()
            || !name.bytes().all(|b| (32..=126).contains(&b))
        {
            return Err("invalid display name");
        }
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        Ok(Self(bytes))
    }
}
impl From<DisplayName> for String {
    fn from(name: DisplayName) -> Self {
        name.0
            .into_iter()
            .take_while(|&b| b != 0)
            .map(char::from)
            .collect()
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MiniPosition {
    pub device: DisplayName,
    pub x: u16,
    pub y: u16,
}
impl MiniPosition {
    pub const SCALE: u16 = 10000;
    pub fn valid(self) -> bool {
        self.x <= Self::SCALE && self.y <= Self::SCALE
    }
}

// v8 panel preferences, v9 sampling interval, v10 optional Mini placement.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PanelPrefs {
    #[serde(default = "default_sample_ms", skip_serializing_if = "default_period")]
    pub sample_ms: u32,
    pub theme: ThemeChoice,
    pub auto_hide: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remember_mini_position: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mini_position: Option<MiniPosition>,
    pub motion: usize,
    pub scope: usize,
    pub log_level: usize,
    pub module: usize,
}
fn default_sample_ms() -> u32 {
    1000
}
fn default_period(ms: &u32) -> bool {
    *ms == default_sample_ms()
}
impl Default for PanelPrefs {
    fn default() -> Self {
        Self {
            sample_ms: default_sample_ms(),
            theme: ThemeChoice::FollowSystem,
            auto_hide: true,
            remember_mini_position: false,
            mini_position: None,
            motion: 1,
            scope: 0,
            log_level: 0,
            module: 0,
        }
    }
}
impl PanelPrefs {
    pub fn has_mini_position_data(&self) -> bool {
        self.remember_mini_position || self.mini_position.is_some()
    }
    pub const INTERVALS_MS: [u32; 4] = [500, 1000, 2000, 5000];
    pub fn empty(&self) -> bool {
        *self == Self::default()
    }
    pub fn valid(&self) -> bool {
        Self::INTERVALS_MS.contains(&self.sample_ms)
            && self.mini_position.is_none_or(MiniPosition::valid)
            && self.motion <= 3
            && self.scope <= 1
            && self.log_level <= 3
            && self.module <= 3
    }
    pub fn motion_off(&self) -> bool {
        self.motion == 3
    }
    pub fn speed(&self) -> usize {
        if self.motion < 3 {
            self.motion
        } else {
            1
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Options {
    #[serde(default, skip_serializing_if = "PanelPrefs::empty")]
    pub panel: PanelPrefs,
    #[serde(default, skip_serializing_if = "ResidentPrefs::empty")]
    pub resident: ResidentPrefs,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub restore_mode: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub battery_performance: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub restore_filter: bool,
    pub startup: bool,
    pub wake: WakeMode,
    pub last_mini: bool,
    pub automatic: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            panel: PanelPrefs::default(),
            restore_mode: false,
            battery_performance: false,
            restore_filter: false,
            startup: false,
            resident: ResidentPrefs::default(),
            wake: WakeMode::Mini,
            last_mini: true,
            automatic: false,
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Preference {
    Theme(ThemeChoice),
    AutoHide(bool),
    RememberMiniPosition(bool),
    SaveMiniPosition(MiniPosition),
    Motion(usize),
    SampleInterval(u32),
    Scope(usize),
    LogLevel(usize),
    Module(usize),
    Resident(ResidentPrefs),
    RestoreMode,
    BatteryPerformance,
    RestoreFilter,
    Startup,
    Wake(WakeMode),
    PresentedMini(bool),
    Automatic,
}
impl Options {
    pub fn valid(&self) -> bool {
        self.resident.valid() && self.panel.valid()
    }
    pub fn empty(&self) -> bool {
        *self == Self::default()
    }
    pub fn apply(&mut self, key: Preference) {
        match key {
            Preference::Theme(theme) => self.panel.theme = theme,
            Preference::AutoHide(enabled) => self.panel.auto_hide = enabled,
            Preference::RememberMiniPosition(enabled) => {
                self.panel.remember_mini_position = enabled
            }
            Preference::SaveMiniPosition(pos) => {
                if self.panel.remember_mini_position && pos.valid() {
                    self.panel.mini_position = Some(pos);
                }
            }
            Preference::SampleInterval(ms) => self.panel.sample_ms = ms,
            Preference::Motion(speed) => self.panel.motion = speed,
            Preference::Scope(scope) => self.panel.scope = scope,
            Preference::LogLevel(level) => self.panel.log_level = level,
            Preference::Module(module) => self.panel.module = module,
            Preference::Resident(p) => self.resident = p,
            Preference::BatteryPerformance => self.battery_performance = !self.battery_performance,
            Preference::RestoreMode => self.restore_mode = !self.restore_mode,
            Preference::RestoreFilter => self.restore_filter = !self.restore_filter,
            Preference::Startup => self.startup = !self.startup,
            Preference::Automatic => self.automatic = !self.automatic,
            Preference::Wake(mode) => self.wake = mode,
            Preference::PresentedMini(mini) => self.last_mini = mini,
        }
    }
}
#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Scenario {
    #[default]
    Gitee,
    FailOver,
    NewOnGithub,
    Current,
    Offline,
    BadPackage,
}
impl Scenario {
    pub const ALL: [Self; 6] = [
        Self::Gitee,
        Self::FailOver,
        Self::NewOnGithub,
        Self::Current,
        Self::Offline,
        Self::BadPackage,
    ];
    pub fn sources(self) -> [Origin; 2] {
        use Origin::*;
        match self {
            Self::Gitee | Self::BadPackage => [New, Skipped],
            Self::FailOver => [Unreadable, New],
            Self::NewOnGithub => [Current, New],
            Self::Current => [Unreadable, Current],
            Self::Offline => [Unreadable, Unreadable],
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Gitee => "Gitee 有新版",
            Self::FailOver => "首源失败 · GitHub 新版",
            Self::NewOnGithub => "首源同版 · GitHub 新版",
            Self::Current => "已是最新",
            Self::Offline => "双源不可读",
            Self::BadPackage => "安装包校验失败",
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum UpdateOp {
    Check(Scenario),
    Download,
    Cancel,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Origin {
    #[default]
    Skipped,
    Unreadable,
    Current,
    New,
}
impl Origin {
    pub fn name(self) -> &'static str {
        match self {
            Self::Skipped => "未请求",
            Self::Unreadable => "读取失败",
            Self::Current => "无新版",
            Self::New => "发现新版",
        }
    }
}
#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Idle,
    Available,
    Latest,
    Unavailable,
    Downloading,
    Cancelled,
    VerificationFailed,
    WaitingExit,
}
#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct UpdateView {
    pub scenario: Scenario,
    pub sources: [Origin; 2],
    pub stage: Stage,
    pub percent: u8,
}
impl UpdateView {
    pub fn message(self) -> &'static str {
        match self.stage {
            Stage::Idle => "尚未检查更新",
            Stage::Available => "发现模拟新版，请确认是否下载。",
            Stage::Latest => "当前已是最新版本。",
            Stage::Unavailable => "暂时无法读取更新源，请检查网络后重试。",
            Stage::Downloading => "正在模拟下载，关闭面板不会取消。",
            Stage::Cancelled => "已取消模拟下载。",
            Stage::VerificationFailed => "模拟安装包校验失败，已阻止交接。",
            Stage::WaitingExit => "校验通过，等待退出后交接（模拟）。",
        }
    }
    pub fn valid(self) -> bool {
        use Origin::*;
        use Stage::*;
        let [g, h] = self.sources;
        if self.stage == Idle {
            return self == Self::default();
        }
        if self.sources != self.scenario.sources() {
            return false;
        }
        let new = g == New || h == New;
        let known = g == Current || h == Current;
        match self.stage {
            Idle => false,
            Latest => !new && known && self.percent == 0,
            Unavailable => !new && !known && self.percent == 0,
            Available => new && self.percent == 0,
            Downloading | Cancelled => new && self.percent < 100,
            WaitingExit | VerificationFailed => {
                new && self.percent == 100
                    && (self.stage == VerificationFailed) == (self.scenario == Scenario::BadPackage)
            }
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Maintenance {
    Migrate,
    Reset,
}

/// Resident session authority. Never part of Options or a persisted preset.
#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum HardwareControl {
    #[default]
    Unavailable,
    Active,
    Released,
}

/// MRID6 commands use explicit targets. Write-only features never have a
/// projected "current" value. MUX selection and panel routing are independent.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum PanelAction {
    Cooling(bool),
    FnLock(bool),
    LightOff,
    Cycle,
    Fixed(u32),
    Level(u8),
    ReadMux,
    SetMux(bool),
}
impl PanelAction {
    pub fn mux(self) -> bool {
        matches!(self, Self::ReadMux | Self::SetMux(_))
    }
    pub fn valid(self) -> bool {
        match self {
            Self::Fixed(n) => n <= 0xffffff,
            Self::Level(n) => n <= 3,
            _ => true,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelMux {
    pub selected_discrete: Option<bool>,
    pub running_discrete: Option<bool>,
}

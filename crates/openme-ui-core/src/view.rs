mod charge;
pub use charge::{ChargeStatus, ChargeTrend};
mod full;
mod mini;
mod mini_edit;
mod mini_paint;
pub use mini_edit::{MiniAction, MiniDraft, Slot};
pub use pages::{PluginControl, UpdateDialog, UpdateScroll};
mod custom;
mod render;
pub(crate) mod telemetry;
#[cfg(test)]
mod tests;
use openme_model::tiles::{TileId, TileOrder};
pub use render::Scene;
pub(crate) use render::{draw, draw_regions, PaintCache};
use std::collections::BTreeMap;
pub use telemetry::{layout_counts, FactoryTargets, GpuMemory, Trends};
use telemetry::{Field, Series};
mod overview;
pub use overview::tile_title;
pub(crate) use overview::{tile_spec, TileGrid};
mod pages;
use mini::MiniGeometry;
pub use mini::{GpuDisplay, Readings};
use openme_model::mini::{Demand, MiniProjection, MiniSource};

mod picker;
use openme_model::LightingCapabilities;
pub use picker::{Picker, PickerPart};
const SMALL_TEXT: usize = 10;
const NODE_NUMBER: usize = SMALL_TEXT;
const COMPACT_TITLE: usize = 11;
const BRIGHTNESS_RANGE: openme_model::Range = openme_model::Range(10, 100, 1);
const OVERVIEW_PRESET: usize = 12;
const MINI_PRESET: usize = 13;
const MODEL_TEXT: usize = 14;
use crate::controls::{Flyout, TileBoard, SWATCHES};
pub use pages::{
    CeilingPopover, DataDialog, Details, Knob, NumericField, OptionKey, Page, ServiceAction,
    TuneAction,
};

use windows::{
    core::{w, Result},
    Win32::Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
    },
};
pub const MINI: (f32, f32) = (386., 695.);
pub const FULL: (f32, f32) = (1180., 850.);
const TUNING_NOTICE_CHROME_W: f32 = 62.;
pub const DURATION: [u32; 3] = [147, 220, 352];

fn sidebar(w: f32, s: &State) -> (bool, f32) {
    let compact = s.compact.unwrap_or(w <= 960.);
    let side = if compact {
        64.
    } else if w <= 1180. {
        156.
    } else {
        174.
    };
    (compact, side)
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Panel(openme_model::service::PanelAction),
    Slider,
    Light,
    Toggle(usize),
    Rename,
    Gear,
    Switch,
    Close,
    Minimize,
    Maximize,
    Theme,
    Mode(usize),
    Gpu(usize),
    LowRefresh,
    FinishRate(bool),
    ResolveCustom(bool),
    Limit(usize),
    Preset(i32),
    Pane,
    Nav(usize),
    Rgb(usize),
    Mini(MiniAction),
    Tiles,
    Cancel,
    Move(TileId),
    RemoveTile(TileId),
    AddTile,
    UndoTiles,
    ResetTiles,
    Plan,
    ChangeRate,
    ChangeLimit,
    TurboMenu,
    Go(Page),
    ReadGpu,
    IgpuOpen,
    IgpuCancel,
    IgpuConfirm,
    IgpuRelock,
    Filter,
    Icc,
    IccPreset,
    RestoreIcc,
    ReadIcc,
    Acm,
    ResetColor,
    ColorPreset,
    ColorStep(usize, i32),
    ColorImport,
    ColorExport,
    Power(openme_model::power::PolicyKey),
    Plugin(PluginControl),
    Service(ServiceAction),
    PowerPlans,
    RefreshPlans,
    RepairPlans,
    // Lamp uses the current keyboard capability, independent of extra zones.
    Lamp,
    LightingExample,
    ZoneTab(Option<openme_model::ZoneId>),
    ZoneLevel(openme_model::ZoneId),
    ZonePower(openme_model::ZoneId),
    Zone(openme_model::ZoneId, openme_model::ZoneEdit),
    Effect(usize),
    Swatch(usize),
    CustomColor,
    Pick(PickerPart),
    Knob(Knob),
    Fan(usize, usize),
    Field(NumericField),
    TuneOption(OptionKey),
    Tuning(TuneAction),
    Apply,
}

impl Action {
    pub fn footer(self) -> bool {
        matches!(
            self,
            Self::Apply
                | Self::Tuning(
                    TuneAction::SaveLocal
                        | TuneAction::Revert
                        | TuneAction::Confirm
                        | TuneAction::Cancel
                )
        )
    }
}

#[derive(Clone, Copy, Default)]
pub struct Box2 {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Box2 {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn shift(self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            ..self
        }
    }
    fn inset(self, d: f32) -> Self {
        Self::new(self.x + d, self.y + d, self.w - 2. * d, self.h - 2. * d)
    }
    fn rect(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: u32,
    pub card: u32,
    pub edge: u32,
    pub text: u32,
    pub muted: u32,
    pub tint: u32,
    pub subtle: u32,
    pub accent: u32,
    pub input_bg: u32,
    pub input_edge: u32,
}
impl Palette {
    fn selection_edge(&self, hc: bool) -> u32 {
        if hc {
            self.accent
        } else {
            mix(self.edge, self.accent, 0.36)
        }
    }
    pub fn new(dark: bool, contrast: bool) -> Self {
        let [bg, card, edge, text, muted, tint, subtle, accent] = if contrast {
            [
                0, 0, 0xffffff, 0xffffff, 0xffffff, 0x003367, 0x242424, 0xffff00,
            ]
        } else if dark {
            [
                0x171b24, 0x252b37, 0x3d4451, 0xeef1f8, 0xacb6c8, 0x333d51, 0x343c4b, 0x92b9ff,
            ]
        } else {
            [
                0xeceef2, 0xf8f9fb, 0xdcdfe4, 0x242b38, 0x5f697a, 0xdfe6f5, 0xe8ecf2, 0x3468ce,
            ]
        };
        Self {
            bg,
            card,
            edge,
            text,
            muted,
            tint,
            subtle,
            accent,
            input_bg: if contrast {
                card
            } else if dark {
                0x1e2430
            } else {
                0xffffff
            },
            input_edge: if contrast {
                edge
            } else if dark {
                0x454e5e
            } else {
                0xcfd5df
            },
        }
    }
}
pub(crate) const MODES: [&str; 4] = ["办公", "均衡", "狂暴", "自定义"];
pub(crate) const GPU: [&str; 3] = ["核显模式", "混合输出", "独显直连"];
pub(crate) const KEYS: [&str; 9] = [
    "触摸板",
    "Win 键锁",
    "F1–F12 模式",
    "相机",
    "麦克风",
    "OSD 提示",
    "一键强冷",
    "防休眠",
    "关闭屏幕",
];
const SYMBOLS: [&str; 9] = [
    "touchpad", "win-lock", "fn-lock", "camera", "mic", "osd", "fan", "awake", "display",
];
pub struct State {
    pub repairing_plans: bool,
    pub update_dialog: Option<UpdateDialog>,
    pub community: openme_model::service::Community,
    pub startup_access: openme_model::service::StartupAccess,
    pub candidate: bool,
    /// Whether the UI session currently has an active Core connection.
    pub core_connected: bool,
    /// The admitted machine identifier shown in the Mini footer.
    pub machine_model: String,
    pub tuning_confirmed: bool,
    pub mini: MiniProjection,
    pub readings: Readings,
    pub trends: Trends,
    pub page: Page,
    pub details: Details,
    pub menu: Option<Flyout>,
    pub board: TileBoard,
    pub value: i32,
    pub light: i32,
    pub toggle_caps: [bool; 9],
    pub camera_note: Option<&'static str>,
    pub toggles: [bool; 9],
    pub name: String,
    pub named_mode: usize,
    pub focus: Action,
    pub keyboard: bool,
    pub hover: Option<Action>,
    pub mode: usize,
    pub gpu: usize,
    pub hz: u16,
    pub rates: Vec<u16>,
    pub panel_id: String,
    pub panel_label: String,
    pub low: bool,
    pub limit: Option<usize>,
    pub charge_reason: Option<&'static str>,
    pub charge_status: ChargeStatus,
    pub selection: openme_model::Custom,
    pub igpu_confirm: Option<u64>,
    pub switching: openme_model::GpuSwitch,
    pub declarative: bool,
    pub shared_gpu: bool,
    pub panel_note: String,
    pub panel_rpm: bool,
    pub panel_wmi: bool,
    pub t140: bool,
    pub mrid: bool,
    pub native_modes: bool,
    pub linked_fans_only: bool,
    pub custom_slot: bool,
    pub panel_mux: openme_model::service::PanelMux,
    pub mode_pending: bool,
    pub turbo_submode: openme_model::TurboSubmodeState,
    pub mode_revision: u64,
    pub turbo_pressed: Option<u64>,
    pub custom_targets: openme_model::CustomTargets,
    pub prompt: Option<openme_model::CustomPrompt>,
    pub trial: Option<(u16, u16, u64)>,
    pub shared_width: SharedWidths,
    pub lighting: LightingCapabilities,
    pub swatch_text_width: f32,
    pub integrated: bool,
    pub custom: bool,
    /// The requested fan curve was retained locally but the device did not
    /// have a verified factory table, so the last CPU apply kept factory fans.
    pub fan_curve_skipped: bool,
    pub dark: bool,
    pub contrast: bool,
    pub compact: Option<bool>,
    pub scroll: [f32; 2],
    pub editing: bool,
    pub rgb: usize,
    pub rainbow: bool,
    pub maximized: bool,
    pub tiles: TileOrder,
    pub draft: Option<TileOrder>,
    pub notice: Option<&'static str>,
    pub native_grant_pending: Option<openme_model::NativePluginInfo>,
    pub native_open_failure: Option<String>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            candidate: false,
            core_connected: false,
            machine_model: String::new(),
            repairing_plans: false,
            update_dialog: None,
            community: Default::default(),
            startup_access: Default::default(),
            tuning_confirmed: false,
            mini: MiniProjection::default(),
            readings: Readings::default(),
            trends: Trends::default(),
            page: Page::Overview,
            details: Details::default(),
            menu: None,
            board: TileBoard::default(),
            value: 60,
            light: 3,
            toggle_caps: [true; 9],
            camera_note: None,
            toggles: [true, false, false, true, true, true, false, false, false],
            name: "日常办公".into(),
            named_mode: 3,
            focus: Action::Slider,
            keyboard: false,
            hover: None,
            mode: 1,
            gpu: 1,
            hz: 165,
            rates: vec![60, 165],
            panel_id: String::new(),
            panel_label: "内置屏".into(),
            low: false,
            limit: None,
            charge_reason: None,
            charge_status: ChargeStatus::Unknown,
            selection: Default::default(),
            igpu_confirm: None,
            switching: Default::default(),
            declarative: false,
            shared_gpu: false,
            panel_note: String::new(),
            panel_rpm: false,
            panel_wmi: false,
            t140: false,
            mrid: false,
            native_modes: false,
            linked_fans_only: false,
            custom_slot: false,
            panel_mux: Default::default(),
            mode_pending: false,
            turbo_submode: Default::default(),
            mode_revision: 0,
            turbo_pressed: None,
            custom_targets: Default::default(),
            prompt: None,
            trial: None,
            shared_width: SharedWidths {
                digit: 15.,
                dot: 8.,
                dash: 26.,
                max_value: 58.,
                unit: 64.,
            },
            lighting: LightingCapabilities::default(),
            swatch_text_width: f32::INFINITY,
            integrated: false,
            custom: true,
            fan_curve_skipped: false,
            dark: false,
            contrast: false,
            compact: None,
            scroll: [0.; 2],
            editing: false,
            rgb: 0,
            rainbow: false,
            maximized: false,
            tiles: TileOrder::default(),
            draft: None,
            notice: None,
            native_grant_pending: None,
            native_open_failure: None,
        }
    }
}
impl State {
    /// Supply the same logical width used by the full panel before measuring text.
    pub fn tuning_for_measurement(&mut self, width: f32) -> &mut Details {
        let (_, side) = sidebar(width, self);
        self.details.notice_width = (width - side - 48. - TUNING_NOTICE_CHROME_W).max(0.);
        &mut self.details
    }

    pub fn soft_lock(&self) -> Option<bool> {
        if self.page != Page::Display
            || self.released()
            || self.declarative
            || self.integrated
            || !self.switching.status.confirmed()
            || !self
                .switching
                .candidate_valid(self.gpu, self.details.prefs.running_gpu)
        {
            return None;
        }
        match self.switching.igpu_lock {
            openme_model::IgpuLock::SoftLocked => Some(false),
            openme_model::IgpuLock::SoftUnlocked => Some(true),
            _ => None,
        }
    }
    pub fn confirming_unlock(&self) -> bool {
        self.soft_lock() == Some(false) && self.igpu_confirm == Some(self.switching.epoch)
    }
    pub fn rate_text(&self) -> String {
        if self.hz == 0 || self.rates.is_empty() {
            "—".into()
        } else {
            format!("{} Hz", self.hz)
        }
    }
    pub fn single_rate(&self) -> bool {
        self.hz != 0 && self.rates == [self.hz]
    }
    pub fn low_target(&self) -> Option<u16> {
        openme_model::service::low_target(self.hz, &self.rates)
    }
    pub fn released(&self) -> bool {
        self.details.hardware == openme_model::service::HardwareControl::Released
    }
    fn mini_model_label(&self) -> &str {
        if self.machine_model.is_empty() {
            "机型待读取"
        } else {
            &self.machine_model
        }
    }
    fn connection_label(&self, compact: bool) -> &'static str {
        use openme_model::service::HardwareControl::*;
        let (full, mini) = match (self.core_connected, self.details.hardware) {
            (false, _) => ("● 未连接核心", "● 未连接"),
            (true, Released | Unavailable) => ("● 未接管硬件", "● 未接管"),
            (true, Active) => ("● 已连接核心", "● 已连接"),
        };
        if compact {
            mini
        } else {
            full
        }
    }
    pub fn windows_panel(&self) -> bool {
        self.candidate
            && self.declarative
            && self.details.hardware != openme_model::service::HardwareControl::Unavailable
    }
    pub fn rate_enabled(&self, a: Action) -> bool {
        if self.declarative && !self.windows_panel() {
            return false;
        }
        match a {
            Action::ChangeRate => {
                !self.released() && openme_model::service::switchable(self.hz, &self.rates)
            }
            Action::LowRefresh => self.low || (!self.released() && self.low_target().is_some()),
            _ => false,
        }
    }
    pub fn can_charge(&self) -> bool {
        !self.released() && !self.declarative && self.charge_reason.is_none()
    }
    fn interactive(&self, a: Action) -> bool {
        if (self.linked_fans_only && matches!(a, Action::Fan(..)))
            || (self.turbo_submode.variant_changed || self.turbo_submode.pending)
                && matches!(
                    a,
                    Action::Mode(3)
                        | Action::Gear
                        | Action::Apply
                        | Action::Fan(..)
                        | Action::TuneOption(_)
                        | Action::Tuning(TuneAction::Read)
                )
        {
            return false;
        }
        if a == Action::TurboMenu {
            return self.can_select_turbo();
        }
        if let Action::Panel(op) = a {
            return self.windows_panel()
                && self.mrid
                && !self.released()
                && op.valid()
                && !matches!(op,openme_model::service::PanelAction::SetMux(_) if self.panel_mux.selected_discrete.is_none());
        }
        if matches!(a, Action::ChangeRate | Action::LowRefresh) {
            return self.rate_enabled(a);
        }
        if self.windows_panel()
            && matches!(a, Action::RefreshPlans | Action::PowerPlans | Action::Plan)
        {
            return a == Action::RefreshPlans || !self.released();
        }
        if self.released() {
            use openme_model::power::PolicyKey;
            use Action::*;
            match a {
                Power(PolicyKey::Link | PolicyKey::Office) => (),
                Service(ServiceAction::Pref(
                    openme_model::service::Preference::BatteryPerformance,
                )) => return false,
                Mode(_)
                | Gpu(_)
                | ReadGpu
                | IgpuOpen
                | IgpuConfirm
                | IgpuRelock
                | Slider
                | Field(NumericField::Brightness)
                | Preset(_)
                | Light
                | Lamp
                | Rgb(_)
                | Toggle(0..=4 | 6 | 8..)
                | ChangeLimit
                | Limit(_)
                | FinishRate(_)
                | Filter
                | Icc
                | IccPreset
                | RestoreIcc
                | Acm
                | ResetColor
                | ColorPreset
                | ColorStep(..)
                | ColorImport
                | Action::Knob(crate::view::Knob::Color(_))
                | Power(_)
                | Plan
                | PowerPlans
                | RepairPlans
                | Effect(_)
                | Swatch(_)
                | CustomColor
                | Pick(_)
                | Zone(..)
                | ZoneLevel(_)
                | ZonePower(_)
                | Apply
                | Tuning(TuneAction::Read) => return false,
                _ => (),
            }
        }
        if matches!(a, Action::Limit(_) | Action::ChangeLimit) {
            return self.can_charge();
        }
        if self.declarative
            && matches!(
                a,
                Action::Mode(3..)
                    | Action::Gpu(_)
                    | Action::ReadGpu
                    | Action::Limit(_)
                    | Action::ChangeLimit
                    | Action::RepairPlans
                    | Action::RefreshPlans
                    | Action::PowerPlans
                    | Action::Plan
                    | Action::Apply
                    | Action::Rgb(_)
                    | Action::Toggle(6)
            )
        {
            return false;
        }
        match a {
            Action::Mode(3) | Action::Apply if self.candidate && !self.custom_slot => false,
            Action::Lamp if self.declarative => self.lighting.white(),
            Action::Mode(_) | Action::Apply if self.mode == openme_model::MODE_UNKNOWN => false,
            Action::Gpu(i) if self.candidate => {
                !self.integrated && self.switching.candidate_target(i)
            }
            Action::Toggle(3) if self.declarative => self.windows_panel() && self.toggle_caps[3],
            Action::Toggle(i) => self.toggle_caps.get(i) == Some(&true),
            Action::Mode(0..=2) if self.native_modes => !self.mode_pending,
            Action::Mode(3) if self.native_modes => {
                self.custom && !self.integrated && !self.mode_pending
            }
            Action::Mode(0..=2) if self.declarative => self.panel_wmi && !self.mode_pending,
            Action::Mode(_) if self.candidate => false,
            Action::Mode(4..) => !self.candidate,
            Action::Apply => {
                !self.candidate || (self.details.baseline.is_some() && self.can_apply_tuning())
            }
            _ => true,
        }
    }

    pub fn tuning_access(&self) -> openme_model::TuningAccess {
        openme_model::TuningAccess::new(
            self.integrated,
            self.details.prefs.running_gpu,
            self.details.fans,
        )
    }
    pub(super) fn rpm_count(&self) -> usize {
        if self.panel_rpm {
            2
        } else {
            self.details.fans.count()
        }
    }
    pub fn fan_label(&self, index: usize) -> &'static str {
        if self.panel_rpm {
            ["转速 1", "转速 2"][index]
        } else {
            self.details.fans.label(self.integrated, index)
        }
    }
    pub fn blocks_wheel(&self) -> bool {
        self.menu.is_some()
    }
    pub fn limit_label(&self) -> &'static str {
        if self.charge_status == ChargeStatus::NoLimit {
            "不限充"
        } else {
            self.limit.map_or("—", |i| ["60%", "80%", "100%"][i])
        }
    }
    pub fn static_rgb(&self) -> u32 {
        self.details
            .prefs
            .custom_rgb
            .unwrap_or(SWATCHES[self.rgb].1)
    }
    pub(crate) fn custom_selected(&self) -> bool {
        self.custom && self.mode == 3
    }
    pub fn can_select_turbo(&self) -> bool {
        self.candidate
            && self.core_connected
            && self.turbo_submode.supported
            && self.details.hardware == openme_model::service::HardwareControl::Active
            && !self.declarative
            && !self.integrated
            && !self.mode_pending
            && !self.turbo_submode.pending
            && self.mode <= 3
            && self.trial.is_none()
            && self.interactive(Action::Mode(2))
    }
    pub fn confirmed_turbo(&self) -> Option<openme_model::TurboSubmode> {
        if self.candidate
            && self.core_connected
            && self.details.hardware == openme_model::service::HardwareControl::Active
            && !self.declarative
            && !self.integrated
            && self.mode == 2
            && !self.mode_pending
            && self.turbo_submode.supported
            && !self.turbo_submode.pending
        {
            self.turbo_submode.active
        } else {
            None
        }
    }
    pub(crate) fn performance_name(&self) -> &str {
        if self.declarative && !self.panel_wmi {
            return "基础面板";
        }
        if self.mode == openme_model::MODE_UNKNOWN {
            return "档位未知";
        }
        if self.mode_pending {
            return "档位待确认";
        }
        if let Some(variant) = self.confirmed_turbo() {
            return variant.label();
        }
        if self.custom_selected() {
            if self.switching.status == openme_model::GpuStatus::BalanceFailed {
                return "模式待确认";
            }
            self.selection
                .applied
                .as_ref()
                .map(|item| item.name.as_str())
                .or(self.custom_targets.matched_name.as_deref())
                .unwrap_or("自定义")
        } else {
            MODES[self.mode]
        }
    }
    pub fn plugin_modal(&self) -> bool {
        self.native_grant_pending.is_some() || self.native_open_failure.is_some()
    }
    pub fn palette(&self) -> Palette {
        self.palette_for(0)
    }
    pub fn palette_for(&self, surface: usize) -> Palette {
        let mut palette = Palette::new(self.dark, self.contrast);
        if !self.contrast {
            if let Some(theme) = self.details.active_theme.as_ref() {
                let themed = theme.palettes[surface.min(3)][self.dark as usize];
                palette.bg = themed.background;
                palette.card = themed.surface;
                palette.edge = themed.border;
                palette.text = themed.text;
                palette.muted = themed.muted;
                palette.tint = themed.tint;
                palette.subtle = themed.subtle;
                palette.accent = themed.accent;
                palette.input_bg = themed.input_bg;
                palette.input_edge = themed.input_edge;
                return palette;
            }
            let prefs = self.details.plugins.prefs;
            if let Some((accent, tint)) = prefs
                .theme
                .filter(|&id| prefs.permits(id, openme_model::plugins::THEME))
                .and_then(|id| id.colors(self.dark))
            {
                palette.accent = accent;
                palette.tint = tint;
            }
        }
        palette
    }
    pub fn content_height(&self) -> f32 {
        MiniGeometry(self).height()
    }
    pub fn wording(&self, isolated: &'static str, candidate: &'static str) -> &'static str {
        if self.candidate {
            candidate
        } else {
            isolated
        }
    }
    pub fn brightness_available(&self) -> bool {
        if self.candidate {
            (0..=100).contains(&self.value)
        } else {
            self.value != 0
        }
    }
    pub fn capability(&self) -> &'static str {
        if self.candidate {
            return match self.lighting.keyboard {
                openme_model::KeyboardCapability::SingleZone => "Open-Me · 单区 RGB",
                openme_model::KeyboardCapability::Unknown => "Open-Me · 键盘背光未知",
                openme_model::KeyboardCapability::None => "Open-Me · 无键盘背光",
                _ => "Open-Me · 暂不支持背光控制",
            };
        }
        use openme_model::KeyboardCapability::*;
        match (self.integrated, self.lighting.keyboard) {
            (true, White) => "模拟机型 · 核显 / 白光",
            (false, White) => "模拟机型 · 三模 / 白光",
            (false, FourZone) => "模拟机型 · 三模 / 四区 RGB",
            (_, FourZone) => "隔离模拟 · 四区 RGB",
            (_, PerKey) => "隔离模拟 · 逐键 RGB",
            (_, SingleZone) => "隔离模拟 · 单区 RGB",
            (_, None) => "隔离模拟 · 无键盘背光",
            (_, Unknown) => "隔离模拟 · 键盘背光未知",
        }
    }
}
#[derive(Clone, Copy)]
enum ChargeStyle {
    Overview,
    Detail { scale: f32 },
}
impl ChargeStyle {
    // Resolve at paint time so a live update only needs to replace the percentage.
    fn fill(self, pct: u16, bar: Box2, scene: &Scene, palette: &Palette) -> (u32, f32) {
        let (rgb, radius) = match self {
            Self::Overview => (0x24947a, 1.),
            Self::Detail { scale } => {
                let rgb = match (pct, scene.dark) {
                    (0..=20, false) => 0xc63d41,
                    (0..=20, true) => 0xf59b9e,
                    (21..=50, false) => 0x9b5f1b,
                    (21..=50, true) => 0xedbe80,
                    (_, false) => 0x208070,
                    (_, true) => 0x80d4bf,
                };
                (rgb, (3. * scale).min(bar.w.min(bar.h) * 0.5))
            }
        };
        (if scene.contrast { palette.accent } else { rgb }, radius)
    }
}
#[derive(Clone)]
enum Cmd {
    Trend(Box2, Box<telemetry::Plot>),
    Charge(Box2, ChargeStyle, Option<u16>),
    Gradient(Box2, picker::Gradient),
    Translucent(Box2, f32, u32, f32),
    Polygon(Vec<(f32, f32)>, u32),
    Stroke(Box2, f32, u32, f32, f32),
    Caps(Box2, u32),
    Preview(Option<PreviewTransform>),
    Line((f32, f32), (f32, f32), u32),
    Panel(Box2, f32, u32, Option<u32>),
    Text(Box2, String, usize, u32, i8),
    Icon(Box2, String),
    UpdateBody(IDWriteTextLayout, f32, f32, u32),
    Clip(Box2),
    Pop,
}
#[derive(Clone, Default)]
pub struct Layout {
    clear_bg: u32,
    brightness_text: Option<usize>,
    brightness_parts: Option<(usize, usize)>,
    painted_hover: Option<Action>,
    fills: Vec<(Action, usize, u32, u32)>,
    hover_region: Option<Box2>,
    pub demand: Demand,
    live: Vec<(usize, Field)>,
    shared_width: SharedWidths,
    pixel_scale: f32,
    pub full: bool,
    pub width: f32,
    pub height: f32,
    pub actions: Vec<(Action, Box2)>,
    pub(crate) descriptions: Vec<(&'static str, Box2, String)>,
    pub update_scroll: UpdateScroll,
    pub max_scroll: f32,
    pub scroll: f32,
    pub body_x: f32,
    pub plots: [Box2; 2],
    pub footer: f32,
    pub ceiling_box: Option<Box2>,
    plugin_prefs: openme_model::plugins::PluginPrefs,
    pub slots: BTreeMap<TileId, Box2>,
    pub drawn: BTreeMap<TileId, Box2>,
    focus_radius: Option<f32>,
    cmd: Vec<Cmd>,
}
impl Action {
    pub fn caption(self) -> bool {
        matches!(
            self,
            Self::Close | Self::Minimize | Self::Switch | Self::Maximize | Self::Theme
        )
    }
}
impl Layout {
    pub fn slider_value(&self, action: Action, range: openme_model::Range, x: f32) -> Option<i32> {
        let bar = self.area(action);
        (bar.w > 20.).then(|| range.at((x - bar.x - 10.) / (bar.w - 20.)))
    }
    pub fn brightness_at(&self, x: f32) -> Option<i32> {
        self.slider_value(Action::Slider, BRIGHTNESS_RANGE, x)
    }
    // Only change the retained picture. Confirmed state and input are separate.
    pub fn preview_brightness(&mut self, value: i32) -> Option<Box2> {
        let (fill, thumb) = self.brightness_parts?;
        let text = self.brightness_text?;
        let bar = self.area(Action::Slider);
        if bar.w <= 20. || !BRIGHTNESS_RANGE.valid(value) {
            return None;
        }
        let width = (bar.w - 20.) * BRIGHTNESS_RANGE.ratio(value);
        let Cmd::Panel(track, ..) = &mut self.cmd[fill] else {
            return None;
        };
        track.w = width;
        let Cmd::Panel(knob, ..) = &mut self.cmd[thumb] else {
            return None;
        };
        knob.x = bar.x + 10. + width - knob.w / 2.;
        let Cmd::Text(field, label, ..) = &mut self.cmd[text] else {
            return None;
        };
        *label = value.to_string();
        Some(b(bar.x, field.y, bar.w, bar.y + bar.h - field.y).inset(-3.))
    }
    // Only controls whose entire hover appearance is one or more registered
    // panel fills may use this path. Keep the hit map and live indices intact.
    pub fn patch_hover(&mut self, next: Option<Action>) -> bool {
        let old = self.painted_hover;
        if old == next
            || [old, next]
                .into_iter()
                .flatten()
                .any(|a| !self.fills.iter().any(|&(key, ..)| key == a))
        {
            return false;
        }
        let mut bounds: Option<Box2> = None;
        for &(a, index, cold, hot) in &self.fills {
            if Some(a) != old && Some(a) != next {
                continue;
            }
            let Cmd::Panel(r, _, fill, _) = &mut self.cmd[index] else {
                return false;
            };
            *fill = if Some(a) == next { hot } else { cold };
            bounds = Some(match bounds {
                None => *r,
                Some(q) => {
                    let x = q.x.min(r.x);
                    let y = q.y.min(r.y);
                    b(
                        x,
                        y,
                        (q.x + q.w).max(r.x + r.w) - x,
                        (q.y + q.h).max(r.y + r.h) - y,
                    )
                }
            });
        }
        self.painted_hover = next;
        self.hover_region = bounds.map(|r| r.inset(-3.));
        true
    }
    pub fn take_hover_region(&mut self) -> Option<Box2> {
        self.hover_region.take()
    }
    // Paint and drag previews must use identical grid width, scroll limits and origins.
    pub fn hit(&self, x: f32, y: f32) -> Option<Action> {
        self.actions
            .iter()
            .rev()
            .find(|(a, b)| {
                a.caption() == (y < 32.)
                    && b.contains(x, y)
                    && (x < self.body_x || y < self.height - self.footer || a.footer())
            })
            .map(|a| a.0)
    }
    pub fn area(&self, a: Action) -> Box2 {
        self.actions
            .iter()
            .find(|v| v.0 == a)
            .map(|v| v.1)
            .unwrap_or_default()
    }
    pub fn new(full: bool, w: f32, h: f32, s: &State) -> Self {
        Self::at_dpi(full, w, h, s, 96)
    }
    pub fn at_dpi(full: bool, w: f32, h: f32, s: &State, dpi: u32) -> Self {
        telemetry::count_layout();
        let base = s.palette_for(if full { 0 } else { 1 });
        let mut l = Self {
            clear_bg: base.bg,
            brightness_text: None,
            brightness_parts: None,
            demand: Demand::default(),
            live: Vec::new(),
            shared_width: s.shared_width,
            pixel_scale: dpi.max(1) as f32 / 96.,
            full,
            width: w,
            height: h,
            actions: vec![],
            descriptions: vec![],
            update_scroll: UpdateScroll::default(),
            max_scroll: 0.,
            scroll: 0.,
            body_x: 0.,
            plots: [Box2::default(); 2],
            footer: 0.,
            ceiling_box: None,
            plugin_prefs: s.details.plugins.prefs,
            slots: BTreeMap::new(),
            drawn: BTreeMap::new(),
            focus_radius: None,
            cmd: vec![],
            painted_hover: s.hover,
            fills: Vec::new(),
            hover_region: None,
        };
        let mut ui = Ui {
            artwork: false,
            l: &mut l,
            s,
            c: base,
        };
        if full {
            ui.full()
        } else {
            ui.mini()
        }
        ui.caption();
        if s.prompt.is_some() {
            ui.c = s.palette_for(3);
            ui.custom_modal(w, h);
            return l;
        }
        if full && s.plugin_modal() {
            ui.c = s.palette_for(3);
            ui.native_plugin_modal(w, h);
            return l;
        }
        if let Some((previous, target, seconds)) = s.trial {
            // Modal content owns all body hits. Suppress live regions until dismissal.
            ui.l.actions.retain(|(a, _)| a.caption());
            ui.l.live.clear();
            ui.l.demand = Demand::default();
            ui.l.footer = 0.;
            ui.c = s.palette_for(3);
            let c = ui.c;
            let x = (w - 320.) / 2.;
            let y = ((h - 146.) / 2.).max(36.);
            let card = b(x, y, 320., 146.);
            if s.contrast {
                ui.panel(card, 14., c.card, Some(c.text));
            } else {
                let body = b(0., 32., w, (h - 32.).max(0.));
                let (gray, opacity) = if s.dark {
                    (0x0d0f13, 0.36)
                } else {
                    (0x252932, 0.20)
                };
                ui.l.cmd.push(Cmd::Clip(body));
                ui.l.cmd.push(Cmd::Translucent(body, 0., gray, opacity));
                ui.ambient_shadow(card, 14., false);
                ui.l.cmd
                    .push(Cmd::Translucent(card.inset(0.5), 14., c.card, 0.96));
                ui.panel(card, 14., 0xff000000, Some(c.edge));
                ui.l.cmd.push(Cmd::Pop);
            }
            ui.text(
                format!("保留 {} Hz 刷新率？", target),
                b(x + 12., y + 14., 296., 28.),
                4,
                c.text,
                1,
            );
            ui.text(
                format!(
                    "{} · {} 秒后恢复 {} Hz",
                    s.wording("模拟内屏", "内屏"),
                    seconds,
                    previous
                ),
                b(x + 12., y + 46., 296., 24.),
                1,
                c.muted,
                1,
            );
            for (keep, offset, label) in [(true, 16., "保留  Enter"), (false, 166., "恢复  Esc")]
            {
                let rect = b(x + offset, y + 88., 138., 40.);
                ui.button(Action::FinishRate(keep), rect, keep);
                ui.text(label, rect, 2, if keep { c.accent } else { c.text }, 1);
            }
            return l;
        }
        if full && s.update_dialog.is_some() {
            ui.c = s.palette_for(3);
            ui.update_modal(w, h);
            return l;
        }
        if full && s.details.data_dialog.is_some() {
            ui.c = s.palette_for(3);
            ui.data_modal(w, h);
            return l;
        }
        if full && s.details.tray_draft.is_some() {
            ui.c = s.palette_for(3);
            ui.tray_modal(w, h);
            return l;
        }
        if let Some(msg) = s.notice {
            let y = h - 55. - ui.l.footer;
            let center = (ui.l.body_x + w) / 2.;
            ui.panel(b(center - 116., y, 232., 36.), 9., ui.c.text, None);
            ui.text(msg, b(center - 114., y, 228., 36.), 0, ui.c.bg, 1);
        }
        if full && s.details.ceiling_edit.is_some() {
            ui.c = s.palette_for(3);
            ui.ceiling_layer();
        } else if let Some(menu) = &s.menu {
            ui.c = s.palette_for(2);
            ui.flyout(menu)
        }
        if s.keyboard && !s.editing && s.menu.is_none() && s.board.drag.is_none() {
            let f = l.area(s.focus);
            if f.w > 0. {
                let radius = l.focus_radius.unwrap_or(match s.focus {
                    Action::Move(_) | Action::AddTile => 17.,
                    Action::RemoveTile(_) | Action::Toggle(_) => 12.,
                    _ => 6.,
                });
                let c = s.palette_for(if full { 0 } else { 1 });
                if s.contrast {
                    l.cmd.push(Cmd::Stroke(
                        f.inset(1.),
                        if l.focus_radius.is_some() {
                            radius - 1.
                        } else {
                            radius
                        },
                        c.text,
                        1.,
                        2.,
                    ));
                } else {
                    l.cmd
                        .push(Cmd::Stroke(f.inset(-2.), radius + 2., c.accent, 0.11, 4.));
                    l.cmd
                        .push(Cmd::Stroke(f.inset(-1.), radius + 1., c.accent, 0.66, 1.));
                }
            }
        }
        l
    }
}
fn mix(from: u32, to: u32, t: f32) -> u32 {
    let channel = |shift: u32| {
        let a = ((from >> shift) & 255) as f32;
        let b = ((to >> shift) & 255) as f32;
        (a + (b - a) * t.clamp(0., 1.)).round() as u32
    };
    channel(16) << 16 | channel(8) << 8 | channel(0)
}
fn b(x: f32, y: f32, w: f32, h: f32) -> Box2 {
    Box2::new(x, y, w, h)
}
#[derive(Clone, Copy)]
struct PreviewTransform {
    x: f32,
    y: f32,
    scale: f32,
}
impl PreviewTransform {
    fn map(self, r: Box2) -> Box2 {
        b(
            self.x + self.scale * r.x,
            self.y + self.scale * r.y,
            self.scale * r.w,
            self.scale * r.h,
        )
    }
}
struct Ui<'a> {
    // Static Mini artwork uses the same painter but has no active controls.
    artwork: bool,
    l: &'a mut Layout,
    s: &'a State,
    c: Palette,
}
impl Ui<'_> {
    fn panel(&mut self, b: Box2, r: f32, fill: u32, line: Option<u32>) {
        self.l.cmd.push(Cmd::Panel(b, r, fill, line))
    }
    fn text(&mut self, t: impl Into<String>, r: Box2, font: usize, col: u32, align: i8) {
        self.l.cmd.push(Cmd::Text(r, t.into(), font, col, align))
    }
    fn icon(&mut self, id: &str, x: f32, y: f32, size: f32, compact: bool, on: bool) {
        let name = if id == "OpenRevo" {
            id.into()
        } else {
            format!(
                "{}-{}{}{}",
                id,
                if self.s.dark { "dark" } else { "light" },
                if compact { "-compact" } else { "" },
                if on { "" } else { "-off" }
            )
        };
        self.l.cmd.push(Cmd::Icon(b(x, y, size, size), name))
    }
    fn action(&mut self, a: Action, r: Box2) {
        if !self.s.interactive(a) {
            return;
        }
        if !self.artwork {
            self.l.actions.push((a, r))
        }
    }
    fn button(&mut self, a: Action, r: Box2, selected: bool) {
        let c = self.c;
        let interactive = self.s.interactive(a) && !self.artwork;
        let cold = if selected { c.tint } else { c.card };
        let hot = if selected && !self.s.contrast {
            mix(c.tint, c.accent, 0.07)
        } else if selected {
            c.tint
        } else {
            c.subtle
        };
        if interactive
            && matches!(
                a,
                Action::Mode(_) | Action::Gpu(_) | Action::Tiles | Action::ResetTiles
            )
        {
            self.l.fills.push((a, self.l.cmd.len(), cold, hot));
        }
        const RADIUS: f32 = 9.;
        if !self.artwork && self.s.focus == a {
            self.l.focus_radius = Some(RADIUS);
        }
        self.panel(
            r,
            RADIUS,
            if interactive && self.s.hover == Some(a) {
                hot
            } else {
                cold
            },
            Some(if selected {
                c.selection_edge(self.s.contrast)
            } else {
                c.edge
            }),
        );
        self.action(a, r)
    }
    fn plain_link(&mut self, a: Action, r: Box2) {
        if self.s.hover == Some(a) {
            self.panel(
                r,
                6.,
                self.c.subtle,
                self.s.contrast.then_some(self.c.accent),
            );
        }
        self.action(a, r);
    }
    fn chevron(&mut self, r: Box2) {
        self.icon(
            "utility-chevron",
            r.x + r.w - 25.,
            r.y + (r.h - 14.) / 2.,
            14.,
            false,
            true,
        );
    }
    fn toggle(&mut self, a: Action, x: f32, y: f32, on: bool) {
        let c = self.c;
        let hot = self.s.interactive(a) && !self.artwork && self.s.hover == Some(a);
        self.action(a, b(x - 2., y - 2., 44., 27.));
        let hc = self.s.contrast;
        let base = if on { c.accent } else { c.subtle };
        let fill = if hot && !hc {
            mix(
                base,
                if on { c.text } else { c.edge },
                if on { 0.1 } else { 0.45 },
            )
        } else {
            base
        };
        let edge = if hc {
            c.text
        } else if on {
            fill
        } else {
            c.edge
        };
        self.panel(b(x, y, 40., 23.), 12., fill, Some(edge));
        let bump = if hot && !hc { 0.5 } else { 0. };
        let knob = if on {
            c.bg
        } else if hot {
            mix(c.muted, c.text, 0.24)
        } else {
            c.muted
        };
        self.panel(
            b(x + if on { 20. } else { 4. }, y + 3.5, 16., 16.).inset(-bump),
            8. + bump,
            knob,
            None,
        );
    }
    fn utility(&mut self, a: Action, id: &str, r: Box2, size: f32) {
        if self.s.hover == Some(a) {
            self.panel(r, 5., self.c.subtle, None)
        }
        self.icon(
            id,
            r.x + (r.w - size) / 2.,
            r.y + (r.h - size) / 2.,
            size,
            false,
            true,
        );
        self.action(a, r)
    }
    fn ambient_shadow(&mut self, r: Box2, radius: f32, field: bool) {
        if self.s.contrast {
            return;
        }
        let strength = if self.s.dark { 1.25 } else { 1. };
        let size = if field { 0.45 } else { 1. };
        for (spread, down, opacity) in [
            (6., 3., 0.009),
            (4., 2.5, 0.014),
            (2., 2., 0.023),
            (0.75, 1., 0.036),
        ] {
            let extra = spread * size;
            self.l.cmd.push(Cmd::Translucent(
                r.inset(-extra).shift(0., down * size),
                radius + extra,
                0,
                opacity * strength * if field { 0.65 } else { 1. },
            ));
        }
    }
    fn flyout(&mut self, menu: &Flyout) {
        let r = menu.bounds(self.l);
        let c = self.c;
        self.ambient_shadow(r, 9., false);
        self.panel(r, 9., c.card, Some(c.edge));
        for i in menu.rate_pages() {
            let (rect, page, current) = menu.page_info(self.l, i);
            if current || menu.cursor == Some(i) {
                self.panel(rect, 5., c.tint, None);
            }
            self.text(
                page.to_string(),
                rect,
                1,
                if current { c.accent } else { c.text },
                1,
            );
        }
        for (i, (label, swatch)) in menu.rows.iter().enumerate() {
            let row = menu.row(self.l, i);
            if row.h == 0. {
                continue;
            }
            let enabled = menu.enabled(i);
            if enabled && menu.cursor == Some(i) {
                self.panel(row, 5., c.tint, None)
            }
            if enabled && Some(i) == menu.selected {
                self.text("✓", b(row.x, row.y, 26., row.h), 2, c.accent, 1);
                self.panel(
                    b(row.x, row.y + 5., 3., (row.h - 10.).max(1.)),
                    1.,
                    c.accent,
                    None,
                )
            }
            if let Some(color) = swatch {
                self.panel(
                    b(row.x + 29., row.y + row.h / 2. - 7., 14., 14.),
                    4.,
                    *color,
                    Some(c.edge),
                )
            }
            let pad = if swatch.is_some() {
                54.
            } else {
                Flyout::LABEL_PAD
            };
            if menu.owner == Action::TurboMenu {
                let saved = self
                    .s
                    .turbo_submode
                    .saved
                    .map(|v| usize::from(v == openme_model::TurboSubmode::Silent));
                let hint = if self.s.mode != 2 {
                    if saved == Some(i) {
                        "上次"
                    } else {
                        "切入"
                    }
                } else if menu.selected.is_none() && saved == Some(i) {
                    "上次"
                } else {
                    ""
                };
                self.text(
                    hint,
                    b(row.x + row.w - 40., row.y, 34., row.h),
                    SMALL_TEXT,
                    c.muted,
                    2,
                );
            }
            self.text(
                label,
                b(row.x + pad, row.y, row.w - pad, row.h),
                1,
                if enabled { c.text } else { c.muted },
                0,
            )
        }
    }
    fn caption(&mut self) {
        let c = self.c;
        let w = self.l.width;
        let full = self.l.full;
        self.panel(b(0., 0., w, 32.), 0., c.bg, None);
        self.icon("OpenRevo", 12., 8., 16., false, true);
        self.text(
            self.s.wording("Open-Revo", "Open-Me"),
            b(38., 0., 84., 32.),
            2,
            c.text,
            0,
        );
        if !full && !self.s.candidate {
            self.text("MINI", b(118., 2., 42., 32.), 6, c.muted, 0);
        }
        self.utility(
            Action::Theme,
            if self.s.dark {
                "utility-theme-sun"
            } else {
                "utility-moon"
            },
            b(w - 178., 0., 40., 32.),
            18.,
        );
        for (i, (a, glyph)) in [
            (
                if full {
                    Action::Switch
                } else {
                    Action::Minimize
                },
                "\u{e921}",
            ),
            (
                if full {
                    Action::Maximize
                } else {
                    Action::Switch
                },
                if full && self.s.maximized {
                    "\u{e923}"
                } else {
                    "\u{e922}"
                },
            ),
            (Action::Close, "\u{e8bb}"),
        ]
        .into_iter()
        .enumerate()
        {
            let rect = b(w - 138. + 46. * i as f32, 0., 46., 32.);
            let hot = self.s.hover == Some(a);
            if hot {
                self.panel(rect, 0., if i == 2 { 0xc42b1c } else { c.edge }, None)
            }
            self.text(
                glyph,
                rect,
                7,
                if hot && i == 2 { 0xffffff } else { c.text },
                1,
            );
            self.action(a, rect)
        }
    }
    fn modes(&mut self, x: f32, y: f32, width: f32, gpu: bool) {
        let full = self.l.full && !self.artwork;
        let c = self.c;
        if self.s.declarative && !self.artwork && (gpu || !self.s.panel_wmi || self.s.mode_pending)
        {
            let label = if gpu {
                "暂不支持显卡切换"
            } else if self.s.panel_wmi {
                "档位未确认，请从托盘重新读取并接管"
            } else {
                "暂不支持性能档位切换"
            };
            self.disabled_control(b(x, y, width, if full { 68. } else { 56. }), label);
            return;
        }
        let targets = if gpu && !self.s.integrated {
            self.s.switching.visible_targets()
        } else if gpu || !self.s.custom {
            0..3
        } else {
            0..4
        };
        let n = targets.len();
        let gap = 6.;
        let w = ((width - (n - 1) as f32 * gap) / n as f32).floor();
        let left = if n == 2 {
            (width - 2. * w - gap) / 2.
        } else {
            0.
        };
        for (column, i) in targets.enumerate() {
            let a = if gpu { Action::Gpu(i) } else { Action::Mode(i) };
            let on = if gpu {
                self.s.switching.status.confirmed()
                    && self.s.switching.status != openme_model::GpuStatus::RunningOnly
                    && self.s.gpu == i
            } else {
                !self.s.mode_pending && self.s.mode == i
            };
            let x = x + left + column as f32 * (w + gap);
            let r = b(x, y, w, if full { 68. } else { 56. });
            self.button(a, r, on);
            let id = if gpu {
                ["gpu-integrated", "gpu-hybrid", "gpu-discrete"][i]
            } else {
                use openme_model::TurboSubmode::*;
                let performance = match self.s.confirmed_turbo() {
                    Some(High) => "mode-performance-high",
                    Some(Silent) => "mode-performance-silent",
                    None => "mode-performance",
                };
                ["mode-office", "mode-balanced", performance, "mode-custom"][i]
            };
            let size = if full { 24. } else { 28. };
            let left = x + (w - size) / 2.;
            let top = y + if full { 12. } else { 4.5 };
            if self.s.contrast && !gpu && i == 2 && self.s.confirmed_turbo().is_some() {
                self.l.cmd.push(Cmd::Icon(
                    b(left, top, size, size),
                    format!("{id}-mask-compact"),
                ));
            } else {
                self.icon(id, left, top, size, true, on);
            }
            self.text(
                if gpu { GPU[i] } else { MODES[i] },
                b(x, y + if full { 39. } else { 35. }, w, 18.),
                0,
                if on && !full { c.accent } else { c.text },
                1,
            );
            if !gpu && i == 2 && self.s.can_select_turbo() {
                self.utility(
                    Action::TurboMenu,
                    "utility-chevron",
                    b(x + w - 24., y + 1., 23., 23.),
                    14.,
                );
            }
            if !gpu && i == 3 && !self.s.linked_fans_only {
                self.utility(
                    Action::Gear,
                    "utility-settings",
                    b(x + w - 24., y + 1., 23., 23.),
                    16.,
                );
            }
        }
    }
    fn disabled_control(&mut self, r: Box2, label: &str) {
        self.panel(r, 9., self.c.subtle, Some(self.c.edge));
        self.text(label, r, 0, self.c.muted, 1);
    }
    fn slider(&mut self, a: Action, r: Box2, progress: f32) {
        if a == Action::Slider && !self.s.brightness_available() {
            let y = r.y + r.h / 2.;
            self.panel(b(r.x + 10., y - 2., r.w - 20., 4.), 2., self.c.edge, None);
            self.panel(b(r.x + 2., y - 8., 16., 16.), 8., self.c.muted, None);
            return;
        }
        let gated = matches!(a,Action::Knob(Knob::Tune(i)) if self.s.details.gated(i));
        let ink = if gated { self.c.muted } else { self.c.accent };
        let x = r.x + 10.;
        let y = r.y + r.h / 2.;
        let w = r.w - 20.;
        let p = w * progress;
        self.panel(b(x, y - 2., w, 4.), 2., self.c.edge, None);
        let fill = self.l.cmd.len();
        self.panel(b(x, y - 2., p, 4.), 2., ink, None);
        let d = if self.s.hover == Some(a) { 18. } else { 16. };
        if a == Action::Slider && self.l.full && !self.artwork {
            self.l.brightness_parts = Some((fill, self.l.cmd.len()));
        }
        self.panel(b(x + p - d / 2., y - d / 2., d, d), d / 2., ink, None);
        if !gated {
            self.action(a, r)
        }
    }
    fn scrollbar(&mut self) {
        let h = self.l.height - 36. - self.l.footer;
        if self.l.max_scroll > 0. {
            let thumb = (h * h / (h + self.l.max_scroll)).max(25.);
            self.panel(
                b(
                    self.l.width - 5.,
                    34. + (h - thumb) * self.l.scroll / self.l.max_scroll,
                    3.,
                    thumb,
                ),
                1.5,
                self.c.muted,
                None,
            );
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct SharedWidths {
    digit: f32,
    dot: f32,
    dash: f32,
    max_value: f32,
    unit: f32,
}
impl SharedWidths {
    fn split(self, row: Box2, value: &str, scale: f32) -> (Box2, Box2) {
        // The formatted GB string already includes rounding across the 9.95 boundary.
        let width = if value == "—" {
            self.dash
        } else {
            self.digit * value.len().saturating_sub(1) as f32 + self.dot
        };
        let offset = (((width + 5.) * scale).ceil() / scale).min(row.w);
        (
            b(row.x, row.y, offset, row.h),
            b(row.x + offset, row.y, row.w - offset, row.h),
        )
    }
}
pub struct Fonts(
    Vec<IDWriteTextFormat>,
    pub(crate) f32,
    IDWriteFactory,
    [f32; 5],
);
impl Fonts {
    pub unsafe fn new(write: &IDWriteFactory) -> Result<Self> {
        let mut fonts = Vec::new();
        for (size, bold) in [
            (12., false),
            (14., false),
            (14., true),
            (24., true),
            (16., true),
            (12., true),
            (8., true),
            (10., false),
            (14., false),
            (24., false),
            (10., false), // SMALL_TEXT, not a caption glyph
            (11., true),  // COMPACT_TITLE
            (14., false), // OVERVIEW_PRESET
            (12., true),  // MINI_PRESET
            (12., false), // MODEL_TEXT
            (12., true),  // warning title, private slot 15
            (12., false), // warning body, private wrapping slot 16
        ] {
            let weight = if fonts.len() == 15 {
                DWRITE_FONT_WEIGHT_BOLD
            } else if bold {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_NORMAL
            };
            let font = write.CreateTextFormat(
                if fonts.len() == 7 || fonts.len() == 8 {
                    w!("Segoe MDL2 Assets")
                } else {
                    w!("Segoe UI")
                },
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("zh-CN"),
            )?;
            font.SetParagraphAlignment(if matches!(fonts.len(), 15 | 16) {
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR
            } else {
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER
            })?;
            font.SetWordWrapping(if fonts.len() == 16 {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            })?;
            if matches!(fonts.len(), OVERVIEW_PRESET | MINI_PRESET | MODEL_TEXT) {
                let sign = write.CreateEllipsisTrimmingSign(&font)?;
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                };
                font.SetTrimming(&trimming, &sign)?;
            }
            fonts.push(font);
        }
        // Measure fallback CJK glyphs once per font set. On a metrics failure
        // use stacked swatches instead of rejecting the entire graphics device.
        let mut widest = 0f32;
        for (label, _) in SWATCHES {
            let mut metrics = DWRITE_TEXT_METRICS::default();
            let text = label.encode_utf16().collect::<Vec<_>>();
            if write
                .CreateTextLayout(&text, &fonts[1], 256., 48.)
                .and_then(|layout| layout.GetMetrics(&mut metrics))
                .is_err()
            {
                widest = f32::INFINITY;
                break;
            }
            widest = widest.max(metrics.width.ceil());
        }
        // Cache advances once per font set. No text measurement on a sampling tick.
        let advance = |ch: char| {
            let mut m = DWRITE_TEXT_METRICS::default();
            if write
                .CreateTextLayout(&[ch as u16], &fonts[9], 128., 48.)
                .and_then(|l| l.GetMetrics(&mut m))
                .is_ok()
                && m.width.is_finite()
                && m.width > 0.
            {
                m.width
            } else {
                match ch {
                    '.' => 8.,
                    '—' => 26.,
                    _ => 15.,
                }
            }
        };
        let unit_width = |label: &str| {
            let mut m = DWRITE_TEXT_METRICS::default();
            let text = label.encode_utf16().collect::<Vec<_>>();
            if write
                .CreateTextLayout(&text, &fonts[1], 256., 48.)
                .and_then(|l| l.GetMetrics(&mut m))
                .is_ok()
                && m.width.is_finite()
                && m.width > 0.
            {
                m.width
            } else {
                64.
            }
        };
        let metrics = [
            ('0'..='9').map(advance).fold(0f32, f32::max),
            advance('.'),
            advance('—'),
            unit_width("/ 8.0 GB"),
            unit_width("/ 88.0 GB"),
        ];
        Ok(Self(fonts, widest, write.clone(), metrics))
    }
    pub(crate) unsafe fn fit_plan_menu(&self, menu: &mut Flyout) {
        if menu.owner != Action::PowerPlans {
            return;
        }
        // Measure once on open, including other pages, so paging cannot move the menu.
        for (label, _) in &menu.rows {
            let text = label.encode_utf16().collect::<Vec<_>>();
            let mut metrics = DWRITE_TEXT_METRICS::default();
            if self
                .2
                .CreateTextLayout(&text, &self.0[1], 4096., 32.)
                .and_then(|layout| layout.GetMetrics(&mut metrics))
                .is_ok()
            {
                menu.plan_label_width = menu.plan_label_width.max(metrics.width.ceil());
            }
        }
    }
    pub(crate) fn shared_width(&self, limit: u64, dpi: u32) -> SharedWidths {
        let [digit, dot, dash, one, two] = self.3;
        // Include a possible rounding carry into the next digit.
        let integer = GpuMemory::gib_tenths(limit) / 10;
        let digits = if limit == 0 {
            2
        } else {
            integer.max(1).ilog10() + 1
        };
        let scale = dpi.max(1) as f32 / 96.;
        let span = (digit * (digits + 1) as f32 + dot).max(dash) + 5.;
        let unit = if digits == 1 {
            one
        } else {
            two + (digits - 2) as f32 * digit
        };
        SharedWidths {
            digit,
            dot,
            dash,
            max_value: (span * scale).ceil() / scale,
            unit: ((unit + 2.) * scale).ceil() / scale,
        }
    }
}

fn color(rgb: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 255) as f32 / 255.,
        g: ((rgb >> 8) & 255) as f32 / 255.,
        b: (rgb & 255) as f32 / 255.,
        a,
    }
}

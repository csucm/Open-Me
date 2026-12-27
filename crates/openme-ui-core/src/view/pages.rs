mod display;
mod display_color;
mod lighting;

mod customization;
mod plugins;
mod power;
pub use plugins::PluginControl;
mod service;
use openme_model::service::{Maintenance, Options, Scenario, UpdateView};
pub use service::{DataDialog, ServiceAction};
mod tuning;
use super::*;
use display_color::ColorLayout;
use lighting::LightingLayout;
use openme_model::{Preferences, Range, Tuning, COLOR_LIMITS, LIMITS, TEMPS};
pub use tuning::{CeilingPopover, TuneAction};
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NumericField {
    Duty(usize, usize),
    Response,
    Brightness,
    Tune(usize),
    Ceiling(usize),
}
impl NumericField {
    pub fn control(self) -> Action {
        match self {
            Self::Brightness => Action::Slider,
            Self::Tune(i) => Action::Knob(Knob::Tune(i)),
            Self::Ceiling(i) => Action::Knob(Knob::Ceiling(i)),
            Self::Duty(f, i) => Action::Fan(f, i),
            Self::Response => Action::Knob(Knob::Tune(8)),
        }
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    #[default]
    Overview,
    MiniLayout,
    Display,
    Power,
    Devices,
    Plugins,
    Settings,
    Storage,
    Diagnostics,
    OsdSettings,
    Sleep,
    Color,
    Tuning,
}
impl Page {
    pub const MAIN: [Page; 6] = [
        Self::Overview,
        Self::Display,
        Self::Power,
        Self::Devices,
        Self::Plugins,
        Self::Settings,
    ];
    pub fn nav(self) -> usize {
        match self {
            Self::Overview | Self::Tuning => 0,
            Self::Display | Self::Color => 1,
            Self::Power | Self::Sleep => 2,
            Self::Devices => 3,
            Self::Plugins => 4,
            Self::Settings
            | Self::MiniLayout
            | Self::Storage
            | Self::Diagnostics
            | Self::OsdSettings => 5,
        }
    }
    pub fn tracks_update(self) -> bool {
        matches!(self, Self::Settings | Self::Diagnostics)
    }
    pub fn parent(self) -> Option<Self> {
        let p = Self::MAIN[self.nav()];
        (p != self).then_some(p)
    }
    pub(crate) fn header(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Overview => ("home", "状态总览", "运行状态与常用控制，一眼掌握。"),
            Self::Display => (
                "display",
                "显卡与屏幕",
                "显示模式、内置屏与色彩，各归其位。",
            ),
            Self::Power => (
                "power",
                "电源与电池",
                "电量是当前状态，充电上限是长期策略。",
            ),
            Self::Devices => ("keyboard", "灯光与设备", "预览灯效，调整亮度与颜色。"),
            Self::Sleep => (
                "awake",
                "智能睡眠守护",
                "按系统能力启用，不支持的项目保留原因。",
            ),
            Self::Color => (
                "display",
                "调色控制",
                "全局滤镜影响所有显示器，ICC 只作用于物理内屏。",
            ),
            Self::Tuning => (
                "performance",
                "自定义调校",
                "编辑只修改草稿，参数输入需按回车确认；点击「应用」让参数生效。",
            ),
            Self::Plugins => (
                "plugins",
                "插件管理",
                "授权后可在总览添加只读磁贴。以下均为隔离样例。",
            ),
            Self::MiniLayout => (
                "settings",
                "Mini 布局",
                "拖动或用方向键排序，按 Delete 移除。保存后生效。",
            ),
            Self::Storage => ("settings", "数据存储管理", "管理隔离数据，模拟迁移与重置。"),
            Self::Diagnostics => (
                "settings",
                "诊断与日志",
                "导出诊断报告，查看更新与安装日志。",
            ),
            Self::OsdSettings => ("osd", "OSD 屏幕提示", "隔离后台会保存风格、大小和位置。"),
            Self::Settings => ("settings", "设置与诊断", "应用偏好与诊断"),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Knob {
    Color(usize),
    Tune(usize),
    Ceiling(usize),
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum OptionKey {
    Temp,
    Turbo,
    Boost,
    Fans,
    Smooth,
}
impl OptionKey {
    pub fn flag(self, t: &mut Tuning) -> &mut bool {
        match self {
            Self::Temp => &mut t.temp_limit,
            Self::Turbo => &mut t.turbo,
            Self::Boost => &mut t.boost,
            Self::Fans => &mut t.custom_fans,
            Self::Smooth => &mut t.smooth,
        }
    }
}
#[derive(Default)]
pub struct Details {
    pub hardware: openme_model::service::HardwareControl,
    pub fans: openme_model::FanTopology,
    pub plugins: openme_model::plugins::Plugins,
    pub catalogue: Vec<openme_model::plugins::PluginSummary>,
    pub native_catalogue: Vec<openme_model::NativePluginInfo>,
    pub native_revision: u64,
    pub active_theme: Option<openme_model::ActiveStaticTheme>,
    pub native_scan_error: Option<String>,
    pub options: Options,
    pub tray_draft: Option<openme_model::service::ResidentPrefs>,
    pub scenario: Scenario,
    pub update: UpdateView,
    pub storage: Option<openme_model::service::StorageInfo>,
    pub data_dialog: Option<DataDialog>,
    pub maintenance: Option<Maintenance>,
    pub confirm: Option<Maintenance>,
    pub run_tag: Option<String>,
    pub export_status: Option<&'static str>,
    pub mini_edit: Option<MiniDraft>,
    pub picker: Option<Picker>,
    pub zone: Option<openme_model::ZoneId>,
    pub zone_drag: Option<(openme_model::ZoneId, u8)>,
    before_picker: f32,
    pub prefs: Preferences,
    pub power: openme_model::power::PowerSnapshot,
    pub power_unconfirmed: bool,
    pub tuning_draft: Tuning,
    pub book: openme_model::TuneBook,
    pub fan_tab: bool,
    pub numeric: Option<NumericField>,
    pub ceiling_edit: Option<CeilingPopover>,
    pub(super) metrics: tuning::TuneMetrics,
    pub(super) notice_width: f32,
    pub pending_import: Option<(String, Tuning)>,
    pub baseline: Option<openme_model::baseline::TuningBaseline>,
    pub icc_catalog: Option<openme_model::icc::IccCatalog>,
    pub icc_status: openme_model::icc::IccStatus,
    pub pending_tune: Option<TuneAction>,
    pub naming_new: bool,
    pub tune_unknown: bool,
    pub color_dragging: bool,
    pub pending_color: Option<(usize, i32)>,
    pub color_unconfirmed: bool,
    pub color_status: openme_model::ColorStatus,
}
impl Details {
    pub fn toggle_picker(&mut self, layout: &Layout, rgb: u32, zone_count: usize) -> f32 {
        if self.picker.take().is_some() {
            return self.before_picker;
        }
        self.before_picker = layout.scroll;
        self.picker = Some(Picker::new(rgb));
        let g = LightingLayout::new(
            layout.width - layout.body_x - 48.,
            layout.height,
            true,
            self.zone,
            zone_count,
        );
        // Bring the entire picker into view in the same frame as the preview.
        (132. + g.height() + 8. - layout.height).max(0.)
    }
    pub fn gated(&self, i: usize) -> bool {
        (i == 3 && !self.tuning_draft.temp_limit) || (i == 5 && !self.tuning_draft.boost)
    }
    pub fn toggle_tuning(&mut self, key: OptionKey) {
        let t = &mut self.tuning_draft;
        let flag = key.flag(t);
        *flag = !*flag;
        if *flag {
            match key {
                OptionKey::Turbo => t.boost = false,
                OptionKey::Boost => {
                    t.turbo = false;
                    if t.values[5] == 0 {
                        t.values[5] = 5;
                    }
                }
                _ => (),
            }
        }
    }
    pub fn reload(&mut self) {
        self.pending_tune = None;
        self.pending_import = None;
        self.ceiling_edit = None;
        self.tuning_draft = self.book.saved;
        self.adapt_draft();
    }
}
impl Action {
    pub fn range(self, s: &State) -> Option<(i32, Range)> {
        let d = &s.details;
        Some(match self {
            Action::ZoneLevel(id) if d.zone == Some(id) => {
                let z = s.zone(id)?;
                (z.level as i32, Range(0, z.maximum as i32, 1))
            }
            Action::Light => (s.light, Range(0, s.lighting.max_level()?, 1)),
            Action::Slider if s.brightness_available() => (s.value, BRIGHTNESS_RANGE),
            Action::Knob(Knob::Color(i)) => {
                let confirmed = *d.prefs.color.active().get(i)?;
                (
                    d.pending_color
                        .filter(|p| p.0 == i)
                        .map_or(confirmed, |p| p.1),
                    COLOR_LIMITS[i],
                )
            }
            Action::Knob(Knob::Ceiling(i)) => {
                let pop = d.ceiling_edit.as_ref().filter(|p| p.index == i)?;
                (pop.candidate, d.book.ceiling_range(i)?)
            }
            Action::Knob(Knob::Tune(i)) if d.gated(i) => return None,
            Action::Knob(Knob::Tune(4..=7)) if !s.tuning_access().discrete => return None,
            Action::Knob(Knob::Tune(i @ 4..=5)) if s.candidate => {
                let g = d.baseline?.sample.ok()?.editor_gpu()?;
                let range = if i == 4 {
                    let lo = i32::from(g.floor).max(35);
                    let hi = i32::from(g.base_max).min(115);
                    if lo >= hi || !g.configurable_base {
                        return None;
                    }
                    Range(lo, hi, 1)
                } else {
                    if g.boost_max <= 5 {
                        return None;
                    }
                    Range(5, i32::from(g.boost_max).min(25), 1)
                };
                (d.tuning_draft.values[i], range)
            }
            Action::Knob(Knob::Tune(i)) if i < 3 => {
                (d.tuning_draft.values[i], d.book.power_range(i)?)
            }
            Action::Knob(Knob::Tune(i)) => (*d.tuning_draft.values.get(i)?, LIMITS[i]),
            Action::Fan(f, i) if i < 7 && f < d.fans.count() => {
                (d.tuning_draft.fans.get(f)?[i] as i32, Range(0, 100, 1))
            }
            _ => return None,
        })
    }
}
impl Ui<'_> {
    pub(super) fn details(&mut self, x: f32, w: f32) {
        let s = self.s;
        let page = s.page;
        let d = &s.details;
        let c = self.c;
        let back = page.parent();
        if s.declarative
            && !(s.windows_panel()
                && (matches!(
                    page,
                    Page::Display | Page::Power | Page::Sleep | Page::Color
                ) || page == Page::Devices && s.mrid))
            && !(page == Page::Devices && s.lighting.white())
            && matches!(
                page,
                Page::Devices
                    | Page::Power
                    | Page::Sleep
                    | Page::Display
                    | Page::Color
                    | Page::Tuning
            )
        {
            let (icon, title, _) = page.header();
            self.icon(icon, x, 58., 40., false, true);
            self.text(title, b(x + 50., 58., w - 50., 40.), 3, c.text, 0);
            let card = b(x, 120., w, 112.);
            self.panel(card, 12., c.card, Some(c.edge));
            let note = if s.panel_wmi {
                match page {
                    Page::Devices => "未读到可控制的键盘背光。可从托盘重新读取并接管。",
                    Page::Tuning => {
                        "当前机型可在状态总览选择已确认的原厂档位，暂不支持自定义调校。"
                    }
                    _ => "已识别设备，当前版本暂未接入此页控制。",
                }
            } else {
                "此设备暂未确认该项控制能力。可在设置与诊断中导出报告。"
            };
            self.text("基础面板", b(x + 20., 136., w - 40., 32.), 1, c.text, 0);
            self.text(note, b(x + 20., 172., w - 40., 42.), 0, c.muted, 0);
            self.l
                .descriptions
                .push(("PanelOnly", card, format!("{title}。基础面板。{note}")));
            self.pill(
                Action::Go(Page::Overview),
                b(x, 248., 104., 34.),
                "返回总览",
                false,
            );
            return;
        }
        let h = self.l.height;
        let lighting = LightingLayout::new(
            w,
            h,
            s.picker_rgb().is_some() && d.picker.is_some(),
            d.zone,
            s.zone_count(),
        );
        let color = ColorLayout::new(h);
        let top = match page {
            Page::Display => 120.,
            Page::Devices => lighting.top,
            Page::Color => color.top,
            Page::Tuning => 150.,
            _ if back.is_some() => 165.,
            _ => 132.,
        };
        let warning =
            (page == Page::Tuning).then(|| tuning::note_layout(w - TUNING_NOTICE_CHROME_W, d));
        self.l.footer = warning.map_or(0., |note| 68. + note.height);
        let bottom = match page {
            Page::Display => 20.,
            Page::Devices => lighting.bottom,
            Page::Color => color.bottom,
            Page::Tuning => 10.,
            _ => 24.,
        };
        let available = h - top - bottom - self.l.footer;
        let tune = tuning::TuneLayout::new(x, w, available, self.l.pixel_scale, d);
        let content = match page {
            Page::Display => display::HEIGHT,
            Page::Power | Page::Sleep => power::height(page, w),
            Page::Settings | Page::Storage | Page::Diagnostics | Page::OsdSettings => {
                service::grid(page, self.l.width, x, 0., w, self.s).height
            }
            Page::MiniLayout => customization::workspace(s, w).height(),
            Page::Color => color.height(),
            Page::Devices if s.mrid => 412.,
            Page::Devices => {
                if d.zone
                    .map_or(s.lighting.max_level().is_some(), |id| s.zone(id).is_some())
                {
                    lighting.height()
                } else {
                    lighting.empty_height()
                }
            }
            Page::Tuning if s.candidate && d.book.turbo.is_none() => 98.,
            Page::Tuning if d.book.items.is_empty() => 172.,
            Page::Tuning => tune.height(),
            Page::Plugins => plugins::height(d, self.s.candidate),
            Page::Overview => 0.,
        };
        self.l.max_scroll = (content - available).max(0.);
        self.l.scroll = s.scroll[1].clamp(0., self.l.max_scroll);
        let y = top - self.l.scroll;
        self.l
            .cmd
            .push(Cmd::Clip(b(x - 24., 32., w + 48., h - 32. - self.l.footer)));
        if let Some(parent) = back {
            let label = format!("返回 {}", parent.header().1);
            let top = y - if page == Page::Sleep { 120. } else { 114. };
            let link = b(x, top, 30. + 14. * label.chars().count() as f32, 32.);
            self.plain_link(Action::Go(parent), link);
            self.text("\u{e72b}", b(x, top, 16., 32.), 8, self.c.muted, 1);
            self.text(label, b(x + 22., top, link.w - 22., 32.), 1, self.c.text, 0);
        }
        let (id, title, note) = page.header();
        let note = if s.candidate && page == Page::Tuning {
            "编辑后保存方案，点击「应用」让参数生效。"
        } else {
            note
        };
        let note = if s.candidate {
            match page {
                Page::Plugins => "管理本地插件和静态主题。只有经过校验并获得授权的主题才能应用。",
                Page::Storage => {
                    "管理本机配置、面板布局与自定义方案。保留日志、设备安全记录和自启任务。"
                }
                Page::OsdSettings => "设置屏幕提示的风格、大小和位置。",
                Page::Devices => "根据设备支持的灯区调整亮度和颜色。",
                Page::Color => "矩阵影响所有屏幕，Gamma 仅用于单个本地 SDR 屏幕。",
                Page::Display => "亮度仅调节当前供电档，滤镜作用于所有屏幕。",
                Page::Sleep if s.declarative && !s.windows_panel() => {
                    "基础面板不修改系统睡眠策略。"
                }
                Page::Sleep => "管理智能睡眠守护。可用选项取决于当前电源计划。",
                _ => note,
            }
        } else {
            note
        };
        self.icon(id, x, y - 66., 40., false, true);
        let badge = !s.candidate || s.declarative;
        let space = if badge { 115. } else { 0. };
        self.text(
            title,
            b(x + 50., y - 77., w - 55. - space, 36.),
            3,
            c.text,
            0,
        );
        self.text(
            note,
            b(x + 50., y - 34., w - 50. - space, 20.),
            0,
            c.muted,
            0,
        );
        if badge {
            let rect = b(x + w - 96., y - 63., 96., 28.);
            self.panel(rect, 14., c.tint, None);
            self.text(
                if s.panel_wmi {
                    "设备控制"
                } else if s.declarative {
                    "基础面板"
                } else {
                    "隔离模拟"
                },
                rect,
                5,
                c.accent,
                1,
            );
        }
        match page {
            Page::Display => self.display(x, y, w),
            Page::Color => self.color_page(x, y, w, color),
            Page::Power => self.power(x, y, w),
            Page::Sleep => self.sleep(x, y, w),
            Page::Settings | Page::Storage | Page::Diagnostics | Page::OsdSettings => {
                self.service_page(x, y, w)
            }
            Page::MiniLayout => self.mini_editor(x, y, w),
            Page::Devices if s.mrid => self.mrid_devices(x, y, w),
            Page::Devices => self.lighting(x, y, w, lighting),
            Page::Tuning => self.tuning(x, y, w, tune),
            Page::Plugins => self.plugins_page(x, y, w),
            Page::Overview => unreachable!("overview has its own grid"),
        }
        self.l.cmd.push(Cmd::Pop);

        if let Some(note) = warning {
            self.tune_footer(x, w, h, note);
            if d.pending_tune.is_some() {
                self.l.actions.retain(|(a, _)| a.footer());
            }
        }
        self.scrollbar()
    }
    fn mrid_devices(&mut self, x: f32, y: f32, w: f32) {
        use openme_model::service::PanelAction::*;
        self.section(b(x, y, w, 412.), "keyboard", "键盘与散热");
        self.text(
            "设备不提供状态回读。以下按钮只发送指定命令。",
            b(x + 20., y + 52., w - 40., 26.),
            0,
            self.c.muted,
            0,
        );
        let rows: [(&str, &[(&str, openme_model::service::PanelAction)]); 4] = [
            ("强冷", &[("打开", Cooling(true)), ("关闭", Cooling(false))]),
            ("Fn 锁", &[("锁定", FnLock(true)), ("解锁", FnLock(false))]),
            ("灯效", &[("循环", Cycle), ("关闭", LightOff)]),
            (
                "背光亮度",
                &[
                    ("0", Level(0)),
                    ("1", Level(1)),
                    ("2", Level(2)),
                    ("3", Level(3)),
                ],
            ),
        ];
        for (i, (name, items)) in rows.into_iter().enumerate() {
            let top = y + 92. + i as f32 * 60.;
            self.text(name, b(x + 20., top, 110., 36.), 1, self.c.text, 0);
            for (j, &(label, op)) in items.iter().enumerate() {
                let a = Action::Panel(op);
                let rect = b(x + w - 20. - (items.len() - j) as f32 * 84., top, 76., 36.);
                if self.s.interactive(a) {
                    self.pill(a, rect, label, false);
                } else {
                    self.disabled_control(rect, label);
                }
            }
        }
        self.text(
            "固定颜色",
            b(x + 20., y + 340., 108., 36.),
            1,
            self.c.text,
            0,
        );
        let step = ((w - 156.) / SWATCHES.len() as f32).min(54.);
        for (i, &(_, rgb)) in SWATCHES.iter().enumerate() {
            let rect = b(
                x + w - 28. - (SWATCHES.len() - i) as f32 * step,
                y + 340.,
                step - 6.,
                36.,
            );
            let action = Action::Panel(Fixed(rgb));
            if self.s.interactive(action) {
                self.button(action, rect, false);
            } else {
                self.disabled_control(rect, "");
                continue;
            }
            self.panel(
                b(rect.x + (rect.w - 20.) / 2., rect.y + 8., 20., 20.),
                10.,
                rgb,
                Some(self.c.edge),
            );
        }
    }
    fn section(&mut self, r: Box2, id: &str, title: &str) {
        let c = self.c;
        self.panel(r, 17., c.card, Some(c.edge));
        self.icon(id, r.x + 17., r.y + 15., 24., false, true);
        self.text(title, b(r.x + 50., r.y + 11., r.w - 65., 32.), 4, c.text, 0)
    }
    fn pill(&mut self, a: Action, r: Box2, label: &str, on: bool) {
        self.button(a, r, on);
        self.text(label, r, 1, if on { self.c.accent } else { self.c.text }, 1)
    }
    fn view_link(&mut self, a: Action, r: Box2) {
        self.plain_link(a, r);
        self.text("查看", b(r.x + 8., r.y, 34., r.h), 1, self.c.text, 1);
        self.chevron(r);
    }
    fn row(&mut self, r: Box2, title: &str, note: &str, a: Action, on: Option<bool>, label: &str) {
        let c = self.c;
        if matches!(a,Action::Toggle(i) if !self.s.toggle_caps[i]) {
            self.text(title, b(r.x + 18., r.y + 6., r.w - 36., 22.), 1, c.muted, 0);
            self.text(
                "当前设备不可用",
                b(r.x + 18., r.y + 28., r.w - 36., 20.),
                0,
                c.muted,
                0,
            );
            return;
        }
        let w = r.w - if on.is_some() { 88. } else { 138. };
        self.text(title, b(r.x + 18., r.y + 6., w, 22.), 1, c.text, 0);
        self.text(note, b(r.x + 18., r.y + 28., r.w - 36., 20.), 0, c.muted, 0);
        if let Some(value) = on {
            self.toggle(a, r.x + r.w - 58., r.y + 6., value)
        } else if matches!(a, Action::Go(_)) {
            self.view_link(a, b(r.x + r.w - 89., r.y, 72., 32.));
        } else {
            self.pill(a, b(r.x + r.w - 111., r.y + 2., 94., 28.), label, false)
        }
    }
    fn numeric_field(&mut self, id: NumericField, r: Box2, value: i32, enabled: bool) {
        let c = self.c;
        let a = Action::Field(id);
        let editing = self.s.details.numeric == Some(id);
        if enabled {
            self.action(a, r);
        }
        if editing {
            self.ambient_shadow(r, 7., true);
        }
        let fill = if editing {
            c.input_bg
        } else if !enabled {
            c.subtle
        } else if self.s.hover == Some(a) {
            c.tint
        } else {
            c.card
        };
        self.panel(
            r,
            7.,
            fill,
            Some(if editing { c.input_edge } else { c.edge }),
        );
        if !editing {
            if id == NumericField::Brightness && enabled && !self.artwork {
                self.l.brightness_text = Some(self.l.cmd.len());
            }
            self.text(
                value.to_string(),
                r,
                1,
                if enabled { c.text } else { c.muted },
                1,
            );
        }
    }
}

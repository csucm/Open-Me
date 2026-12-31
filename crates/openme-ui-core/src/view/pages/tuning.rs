use super::*;
mod ceiling;
mod console;
pub use ceiling::CeilingPopover;
use console::Console;
pub use console::TuneMetrics;
use openme_model::TuningAccess;
use Action::Tuning as A;
use TuneAction::*;
impl State {
    fn tuning_status(&self) -> (&'static str, &'static str) {
        let d = &self.details;
        if self.released() {
            return ("仅编辑本地方案", "重新接管并读取设备后才能应用");
        }
        if let Some(reason) = self.candidate_block_reason() {
            return ("暂时无法应用", reason);
        }
        let Some(sample) = d
            .baseline
            .and_then(|b| b.sample.ok())
            .filter(|_| d.book.turbo.is_some() && !d.tune_unknown)
        else {
            return ("设备状态待确认", "请在「更多」中重新读取");
        };
        if d.book.items.is_empty() {
            return ("暂无方案", "请新建或恢复方案");
        }
        if !d.book.fits(&d.tuning_draft) {
            return ("参数超出范围", "请将参数调回允许的范围");
        }
        if d.dirty(self.tuning_access()) {
            return ("修改尚未保存", "本次修改还没有生效");
        }
        let applied = self.tuning_is_applied();
        if self.mode == 3 && !applied && d.tuning_draft.offsets().is_some() {
            return ("方案已保存", "尚未确认显卡频率设置是否生效");
        }
        let title = if applied {
            "当前方案已生效"
        } else {
            "方案已保存，尚未应用"
        };
        let detail = if sample.cached_gpu() {
            "独显状态待确认，应用时会重新检查"
        } else if d.tuning_draft.offsets().is_some() && !sample.gpu_power_ready {
            "独显未就绪，请重新读取后再应用"
        } else if self.fan_curve_skipped && applied {
            "风扇仍使用原厂曲线"
        } else if !sample.gpu_power_ready && !self.fan_curve_writable() {
            "风扇曲线和显卡设置仅保存在本地"
        } else if !sample.gpu_power_ready {
            "显卡设置仅保存在本地"
        } else if !applied {
            match self.mode {
                0 => "电脑当前使用办公模式",
                1 => "电脑当前使用均衡模式",
                2 => "电脑当前使用狂暴模式",
                _ => "点击「应用」切换到此方案",
            }
        } else if d.tuning_draft.offsets().is_some() {
            "显卡正在使用方案中的功耗和频率设置"
        } else if !sample.temperature_writable() {
            "温度上限保持原值"
        } else {
            "核心和显存偏移均为 0 MHz"
        };
        (title, detail)
    }
}

const NOTICE: &str =
    "仅保存不改变硬件设置。应用后，功耗、频偏、温控或风扇设置不当可能影响散热、稳定性或设备寿命。请按需调整，风险由您承担。";

#[derive(Clone, Copy)]
pub(super) struct NoteLayout {
    pub(super) height: f32,
    icon_height: f32,
    first_line: f32,
    title_y: f32,
    pad_y: f32,
}

pub(super) fn note_layout(body_width: f32, details: &Details) -> NoteLayout {
    let body_width = body_width.max(0.);
    let metrics = &details.metrics;
    let measured = metrics.notice_height > 0.
        && metrics.notice_lines > 0
        && (metrics.notice_body_width - body_width).abs() < 0.5;
    let (text_h, first_h) = if measured {
        (metrics.notice_height, metrics.first_height)
    } else {
        let lines = ((NOTICE.chars().count() as f32 * 12.) / body_width.max(1.))
            .ceil()
            .max(1.);
        (lines * 16., 16.)
    };
    let offset = if measured && metrics.title_baseline > 0. {
        metrics.first_baseline - metrics.title_baseline
    } else {
        0.
    };
    let icon_height = if metrics.icon_height > 0. {
        metrics.icon_height + 2.
    } else {
        16.
    };
    let overhang = ((icon_height - first_h) / 2.).max(0.);
    let top = overhang.max(-offset);
    let bottom = text_h
        .max(first_h + overhang)
        .max(offset + metrics.title_height);
    let height = (top + bottom + 12.).max(28.).ceil();
    let pad_y = (height - bottom + top) / 2.;
    NoteLayout {
        height,
        first_line: pad_y + first_h / 2.,
        pad_y,
        title_y: pad_y + offset,
        icon_height,
    }
}

// Column centers, curve handles, labels and editor rectangles share the same
// rounded physical coordinates. The six-degree gap is the limiting pair.
#[derive(Clone, Copy)]
struct FanColumns {
    x: [f32; 8],
    field: f32,
}
impl FanColumns {
    fn new(x: f32, width: f32, scale: f32) -> Self {
        let centers = TEMPS
            .map(|temp| ((x + 50. + (width - 86.) * (temp - 40) as f32 / 55.) * scale).round());
        let gap = centers
            .windows(2)
            .map(|p| p[1] - p[0])
            .fold(f32::INFINITY, f32::min);
        let field = (gap - (4. * scale).ceil()).min((48. * scale).floor()) / scale;
        Self {
            x: centers.map(|px| px / scale),
            field,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct TuneLayout {
    console: Console,
    power_h: f32,
    fans: Option<[Box2; 2]>,
}
impl TuneLayout {
    pub(super) fn new(x: f32, w: f32, h: f32, scale: f32, details: &Details) -> Self {
        let console = Console::new(x, w, scale, &details.metrics);
        let power_h = (h - console.height - 54.).clamp(560., 600.);
        let fans = details.fan_tab.then(|| {
            if details.fans.count() == 1 {
                let row = b(x + 16., 112., w - 32., 296.);
                return [row, row];
            }
            let half = (w - 48.) / 2.;
            let side = [
                b(x + 16., 112., half, 296.),
                b(x + 32. + half, 112., half, 296.),
            ];
            if w >= 924.
                && side
                    .iter()
                    .all(|r| FanColumns::new(r.x, r.w, scale).field >= 34.)
            {
                side
            } else {
                [
                    b(x + 16., 112., w - 32., 296.),
                    b(x + 16., 424., w - 32., 296.),
                ]
            }
        });
        Self {
            console,
            power_h,
            fans,
        }
    }
    fn body_y(self) -> f32 {
        self.console.height + 54.
    }
    pub(super) fn height(self) -> f32 {
        self.body_y()
            + self
                .fans
                .map_or(self.power_h, |rows| rows[1].y + rows[1].h + 202.)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TuneAction {
    Presets,
    More,
    Select(usize),
    New,
    RenamePreset,
    RestoreDefaults,
    Restore,
    Delete,
    Import,
    Export,
    Tab(bool),
    EditLimits(usize),
    DefaultLimit,
    AcceptLimits,
    CancelLimits,
    SaveLocal,
    Revert,
    Read,
    Reacquire,
    Confirm,
    Cancel,
}
impl State {
    pub fn tuning_is_applied(&self) -> bool {
        !self.details.dirty(self.tuning_access()) && self.saved_tuning_is_applied()
    }
    /// Overview and Mini act on the saved selection even with an unsaved edit.
    pub fn saved_tuning_is_applied(&self) -> bool {
        let d = &self.details;
        self.mode == 3
            && !d.tune_unknown
            && self
                .selection
                .applied
                .as_ref()
                .is_some_and(|m| m.id == d.book.active)
            && if self.candidate {
                let a = d.book.saved;
                let b = d.prefs.tuning;
                self.tuning_confirmed
                    && a.offsets() == b.offsets()
                    && a.values[..3] == b.values[..3]
                    && a.values[8] == b.values[8]
                    && d.baseline.and_then(|v| v.sample.ok()).is_none_or(|o| {
                        !o.gpu_power_ready
                            || (o.gpu_request(&a).is_some()
                                && o.gpu_request(&a) == o.gpu_request(&b))
                    })
                    && a.smooth == b.smooth
                    && (self.fan_curve_skipped
                        || (a.custom_fans == b.custom_fans && (!a.custom_fans || a.fans == b.fans)))
                    && (d
                        .baseline
                        .and_then(|r| r.sample.ok())
                        .is_some_and(|o| !o.temperature_writable())
                        || a.temp_limit == b.temp_limit
                            && (!a.temp_limit || a.values[3] == b.values[3]))
            } else {
                self.tuning_access().merge(d.tuning_draft, d.prefs.tuning) == d.prefs.tuning
            }
    }
    pub fn can_apply_tuning(&self) -> bool {
        self.can_commit_tuning()
            && (!self.candidate || self.candidate_block_reason().is_none())
            && self.details.pending_tune.is_none()
            && !self.tuning_is_applied()
    }
    fn can_commit_tuning(&self) -> bool {
        self.details
            .book
            .selected()
            .is_some_and(|p| self.tuning_access().allows(p))
            && self.details.can_submit()
    }
    /// Candidate writes are admitted per confirmed baseline item. A complete
    /// baseline alone does not authorize an unobserved temperature or fan table.
    pub fn tuning_read_only(&self) -> bool {
        self.candidate
            && !self.released()
            && (self.mode == openme_model::MODE_UNKNOWN || !self.declarative && !self.custom_slot)
    }
    pub fn can_reacquire_tuning(&self) -> bool {
        self.page == Page::Tuning
            && self.tuning_read_only()
            && self.details.hardware == openme_model::service::HardwareControl::Active
            && self.native_modes
            && !self.declarative
            && self.mode_pending
            && self.mode == openme_model::MODE_UNKNOWN
    }
    pub fn candidate_block_reason(&self) -> Option<&'static str> {
        if self.released() {
            return Some("请先接管硬件并重新读取");
        }
        if self.mode == openme_model::MODE_UNKNOWN {
            return Some("当前档位未知，调校参数仅供查看");
        }
        if self.candidate && !self.native_modes {
            return Some("当前设备仅支持查看调校参数");
        }
        if self.native_modes && !self.custom_slot {
            return Some("设备未提供自定义档位，调校参数仅供查看");
        }
        if !self.switching.status.confirmed()
            && !(self.native_modes
                && matches!(
                    self.switching.status,
                    openme_model::GpuStatus::Unconfirmed | openme_model::GpuStatus::PanelOnly
                ))
        {
            return Some(match self.switching.status {
                openme_model::GpuStatus::BalanceFailed => "请先切回均衡档，再重新读取",
                _ => "显卡状态未确认，请先刷新显卡状态",
            });
        }
        let Some(baseline) = self.details.baseline.as_ref() else {
            return Some("设备状态待确认，请重新读取");
        };
        let Ok(sample) = baseline.sample else {
            return Some("设备状态读取失败，请重新读取");
        };
        if sample.gpu_request(&self.details.tuning_draft).is_none() {
            return Some("请核对本机基础功耗与动态增强额度");
        }
        let curve = self.details.tuning_draft.custom_fans && !sample.missing_factory_tables();
        if curve && self.toggles[6] {
            return Some("强冷优先，请关闭强冷后再应用曲线");
        }
        if curve && self.tuning_access().fans != openme_model::FanTopology::Dual {
            return Some("双通道风扇未确认");
        }
        sample.before_turbo_block(curve, self.details.options.battery_performance)
    }
    pub fn fan_curve_writable(&self) -> bool {
        self.details
            .baseline
            .and_then(|b| b.sample.ok())
            .is_some_and(|o| {
                self.tuning_access().fans == openme_model::FanTopology::Dual
                    && o.table_ready
                    && !o.missing_factory_tables()
            })
    }
}
impl Details {
    pub fn adapt_draft(&mut self) {
        let Some(obs) = self.baseline.and_then(|b| b.sample.ok()) else {
            return;
        };
        let t = &mut self.tuning_draft;
        if let Some(g) = obs.editor_gpu() {
            for i in [4, 5] {
                if let Some(range) = g.bounds(i) {
                    t.values[i] = t.values[i].clamp(range.0, range.1);
                }
            }
            if t.turbo {
                t.boost = false;
            }
        }
    }
    pub fn invalidate_tuning_metrics(&mut self) {
        self.metrics = Default::default();
    }
    pub fn dirty(&self, access: TuningAccess) -> bool {
        access.merge(self.tuning_draft, self.book.saved) != self.book.saved
    }
    pub fn new_tuning(&self) -> Option<openme_model::Tuning> {
        if self.tune_unknown || self.ceiling_edit.is_some() || !self.book.can_create() {
            return None;
        }
        self.book.extreme_default()
    }
    pub fn can_submit(&self) -> bool {
        self.ceiling_edit.is_none() && self.book.fits(&self.tuning_draft) && !self.tune_unknown
    }
    pub fn tools(&self, access: TuningAccess, candidate: bool) -> Vec<(TuneAction, &'static str)> {
        let mut rows = Vec::new();
        if self.book.items.is_empty() {
            return vec![(New, "新建"), (RestoreDefaults, "恢复默认预设")];
        }
        rows.push((RenamePreset, "重命名"));
        if self.book.current().builtin {
            if access.allows(self.book.current()) {
                rows.push((Restore, "恢复内置"));
            }
        }
        if !self.book.has_defaults() {
            rows.push((RestoreDefaults, "恢复默认预设"));
        }
        rows.extend([(Import, "导入"), (Export, "导出")]);
        if self.hardware != openme_model::service::HardwareControl::Released
            && (candidate || self.tune_unknown)
            && self.book.turbo.is_some()
        {
            rows.push((Read, "重新读取"));
        }
        rows
    }
    fn status_line(
        &self,
        mode: usize,
        access: TuningAccess,
        already_applied: bool,
    ) -> &'static str {
        let [p1, p2, p4, ..] = self.tuning_draft.values;
        let limits = openme_model::TuneBook::effective(self.book.ceilings);
        if self.tune_unknown {
            "上次应用状态待确认，请在「更多」中重新读取"
        } else if self.book.turbo.is_none() {
            "当前机型缺少调校能力，仅供查看"
        } else if p1 > limits[0] {
            "PL1 超出软上限，请调整"
        } else if p2 > limits[1] {
            "PL2 超出软上限，请调整"
        } else if p4 > limits[2] {
            "PL4 超出软上限，请调整"
        } else if self.ceiling_edit.is_some() {
            "确认上限后再应用"
        } else if p1 > p2 {
            "PL1 不能高于 PL2"
        } else if p4 < p2 + 20 {
            "PL4 至少比 PL2 高 20 W"
        } else {
            match (already_applied, mode == 3, self.dirty(access)) {
                (true, _, _) => "当前方案已应用",
                (false, false, true) => "参数已修改 · 点击「应用」保存并启用",
                (false, false, false) => "当前未处于自定义模式 · 点击「应用」生效",
                (false, true, true) => "参数已修改 · 点击「应用」保存并生效",
                (false, true, false) => "已切换方案 · 点击「应用」生效",
            }
        }
    }
}

impl Ui<'_> {
    fn tune_button(&mut self, a: Action, r: Box2, label: &str, enabled: bool) {
        if enabled {
            self.pill(a, r, label, false);
        } else {
            self.panel(r, 9., self.c.subtle, None);
            self.text(label, r, 1, self.c.muted, 1);
        }
    }
    pub(super) fn tuning(&mut self, x: f32, y: f32, w: f32, g: TuneLayout) {
        let c = self.c;
        let s = self.s;
        let d = &s.details;

        if s.tuning_read_only() {
            self.section(b(x, y, w, 248.), "performance", "设备参数 · 只读");
            let reason = s
                .candidate_block_reason()
                .unwrap_or("当前档位未知，调校参数仅供查看");
            let reacquire = s.can_reacquire_tuning();
            let hint = b(
                x + 16.,
                y + 45.,
                w - if reacquire { 290. } else { 150. },
                30.,
            );
            self.text(reason, hint, 1, c.muted, 0);
            self.l
                .descriptions
                .push(("tuning/unavailable", hint, reason.into()));
            if reacquire {
                self.pill(
                    A(Reacquire),
                    b(x + w - 256., y + 42., 132., 36.),
                    "重新读取并接管",
                    false,
                );
            }
            self.pill(
                A(Read),
                b(x + w - 116., y + 42., 100., 36.),
                "重新读取",
                false,
            );
            for (i, (key, label)) in [
                ("tuning/office", "办公"),
                ("tuning/balance", "均衡"),
                ("tuning/turbo", "狂暴"),
            ]
            .into_iter()
            .enumerate()
            {
                let row = b(x + 16., y + 85. + i as f32 * 36., w - 32., 30.);
                let text = d.baseline.and_then(|r| r.factory_raw[i]).map_or_else(
                    || format!("{label} · 原厂功耗待确认"),
                    |[a, b, c]| format!("{label} · 原厂  PL1 {a} W    PL2 {b} W    PL4 {c} W"),
                );
                self.text(text.clone(), row, 1, c.text, 0);
                self.l.descriptions.push((key, row, text));
            }
            let row = b(x + 16., y + 198., w - 32., 30.);
            let text = match d.baseline.map(|b| b.sample) {
                Some(Ok(v)) => {
                    let fan = if v.fan_shape_valid {
                        "风扇表已读取"
                    } else {
                        "风扇表未确认"
                    };
                    let gpu = v.editor_gpu().map_or_else(
                        || "独显功耗范围未确认".into(),
                        |g| {
                            format!(
                                "独显基础功耗 {}–{} W{}",
                                g.floor,
                                g.base_max,
                                if v.cached_gpu() { "（缓存）" } else { "" }
                            )
                        },
                    );
                    format!("{fan} · {gpu}")
                }
                Some(Err(_))
                    if d.baseline
                        .is_some_and(|b| b.factory_raw.iter().any(Option::is_some)) =>
                {
                    "仅显示两次读取一致的原厂功耗，其他参数待确认".into()
                }
                Some(Err(_)) => "此次读取未获得稳定参数，请重新读取".into(),
                None => "等待读取设备参数".into(),
            };
            self.text(text.clone(), row, 1, c.muted, 0);
            self.l.descriptions.push(("tuning/read-only", row, text));
            return;
        }
        if d.book.items.is_empty() && d.book.turbo.is_some() {
            self.section(b(x, y, w, 172.), "performance", "暂无调校方案");
            self.text(
                "可新建，或仅补回缺失的内置预设。",
                b(x + 18., y + 50., w - 36., 30.),
                1,
                c.muted,
                0,
            );
            if s.editing {
                let name = b(x + 18., y + 100., 216., 34.);
                self.action(Action::Rename, name);
                self.panel(name, 6., c.input_bg, Some(c.input_edge));
            } else {
                if s.candidate {
                    self.pill(A(Read), b(x + 460., y + 100., 100., 36.), "重新读取", false);
                }
                let create = b(x + 18., y + 100., 72., 36.);
                if d.new_tuning().is_some() {
                    self.pill(A(New), create, "新建", true);
                } else {
                    self.tune_button(A(New), create, "新建", false);
                }
                self.pill(
                    A(RestoreDefaults),
                    b(x + 104., y + 100., 148., 36.),
                    "恢复默认预设",
                    false,
                );
            }
            return;
        }
        if d.book.turbo.is_none() {
            self.section(b(x, y, w, 98.), "performance", "调校能力未确认");
            if s.candidate {
                use openme_model::baseline::ReadFailure;
                let why = match d.baseline.map(|r| r.sample) {
                    _ if s.released() => "请先接管硬件并读取本机可用参数范围",
                    Some(Err(ReadFailure::Unsupported)) => "当前通道暂不支持调校",
                    Some(Err(ReadFailure::Changed)) => "设备状态已变化，请重新读取",
                    Some(Ok(_)) => "未确认功耗参考值，无法编辑或应用。",
                    _ => "设备参数读取不完整，请重新读取",
                };
                let rect = b(x + 16., y + 49., w - 152., 30.);
                self.text(why, rect, 1, c.muted, 0);
                self.l
                    .descriptions
                    .push(("tuning/unavailable", rect, why.into()));
                self.pill(
                    A(Read),
                    b(x + w - 116., y + 46., 100., 36.),
                    "重新读取",
                    false,
                );
                return;
            }
            self.text(
                "仅显示上次模拟读数，无法编辑或应用。",
                b(x + 16., y + 49., w - 32., 30.),
                1,
                c.muted,
                0,
            );
            let v = d.prefs.tuning.values;
            self.text(
                format!("PL1  {} W     PL2  {} W     PL4  {} W", v[0], v[1], v[2]),
                b(x, y + 110., w, 36.),
                2,
                c.text,
                0,
            );
            return;
        }
        self.console(x, y, w, g.console);
        let body = g.body_y();
        let tabs = b(x, y + g.console.height + 10., w, 34.);
        let half = (w - 16.) / 2.;
        for (i, title) in ["功耗与频率", "风扇曲线与响应"].into_iter().enumerate() {
            self.pill(
                A(Tab(i == 1)),
                b(x + (half + 16.) * i as f32, tabs.y, half, tabs.h),
                title,
                d.fan_tab == (i == 1),
            );
        }
        let y = y + body;
        if let Some(rows) = g.fans {
            self.fan_panel(b(x, y, w, g.height() - body), rows);
        } else {
            self.cpu_card(b(x, y, half, g.power_h));
            self.gpu_card(b(x + half + 16., y, half, g.power_h));
        }
    }
    fn switch_line(&mut self, x: f32, y: f32, w: f32, label: &str, key: OptionKey, on: bool) {
        self.text(label, b(x, y, w - 52., 28.), 1, self.c.text, 0);
        self.toggle(Action::TuneOption(key), x + w - 40., y + 2., on);
    }
    fn tune_param(&mut self, r: Box2, label: &str, field: NumericField, unit: &str) {
        let a = field.control();
        let gated = matches!(field,NumericField::Tune(i) if self.s.details.gated(i));
        let Some((value, range)) = a.range(self.s).or_else(|| {
            if let NumericField::Tune(i) = field {
                if gated {
                    let mut range = openme_model::LIMITS[i];
                    if i == 5 && self.s.candidate {
                        let g = self.s.details.baseline?.sample.ok()?.editor_gpu()?;
                        if g.boost_max <= 5 {
                            return None;
                        }
                        range = g.bounds(i)?;
                    }
                    return Some((self.s.details.tuning_draft.values[i], range));
                }
            }
            None
        }) else {
            if self.s.candidate && matches!(field, NumericField::Tune(4 | 5)) {
                let txt = if matches!(field, NumericField::Tune(4)) {
                    format!("{} W（固定）", self.s.details.tuning_draft.values[4])
                } else {
                    "5 W（固定）".into()
                };
                self.text(
                    label,
                    b(r.x + 18., r.y, r.w - 148., 32.),
                    1,
                    if gated { self.c.muted } else { self.c.text },
                    0,
                );
                self.text(txt, b(r.x + r.w - 146., r.y, 128., 32.), 2, self.c.muted, 2);
            }
            return;
        };
        let c = self.c;
        let x = r.x + 18.;
        let right = r.x + r.w - 18.;
        let warn = value > range.1;
        let tone = if gated {
            c.muted
        } else if warn {
            c.accent
        } else {
            c.text
        };
        let unit_w = if unit == "MHz" { 30. } else { 18. };
        let input = b(right - unit_w - 74., r.y, 68., 28.);
        self.text(label, b(x, r.y, input.x - x - 6., 28.), 1, tone, 0);
        self.numeric_field(field, input, value, !gated);
        self.text(unit, b(right - unit_w, r.y, unit_w, 28.), 0, c.muted, 0);
        self.slider(
            a,
            b(x - 8., r.y + 32., right - x + 16., 22.),
            if range.1 > range.0 {
                range.ratio(value.clamp(range.0, range.1))
            } else {
                0.
            },
        );
        let y = r.y + 56.;
        self.text(
            format!("{} {unit}", range.0),
            b(x, y, 90., 22.),
            0,
            c.muted,
            0,
        );
        if let NumericField::Tune(i @ 0..=2) = field {
            let action = A(EditLimits(i));
            let scale = self.l.pixel_scale;
            let px = |v: f32| (v * scale).round();
            let width = (self.s.details.metrics.links[i] * scale).ceil() + 2. * (7. * scale).ceil();
            let whole =
                width.is_finite() && width > 16. * scale && width <= px(right) - px(x + 92.);
            let width = if whole { width } else { px(64.) };
            let link = b(
                (px(right) - width) / scale,
                px(y) / scale,
                width / scale,
                (px(y + 22.) - px(y)) / scale,
            );
            let text = if whole {
                console::limit_caption(range.1)
            } else {
                self.text(
                    format!("{} W", range.1),
                    b(x + 80., y, link.x - x - 86., 22.),
                    0,
                    if warn { c.accent } else { c.muted },
                    2,
                );
                "调整上限".to_owned()
            };
            self.plain_link(action, link);
            self.text(
                text,
                link,
                0,
                if self.s.hover == Some(action) || warn {
                    c.accent
                } else {
                    c.muted
                },
                1,
            );
        } else {
            self.text(
                format!("{} {unit}", range.1),
                b(right - 100., y, 100., 22.),
                0,
                c.muted,
                2,
            );
        }
    }
    fn cpu_card(&mut self, r: Box2) {
        let d = &self.s.details;
        let c = self.c;
        let t = d.tuning_draft;
        self.section(r, "performance", "CPU 参数");
        let configured = d.book.ceilings;
        let effective = openme_model::TuneBook::effective(configured);
        let gap = 16. + (r.h - 536.) / 4.;
        let mut y = r.y + 54.;
        for (i, label) in ["持续功耗 PL1", "短时功耗 PL2", "瞬时功耗 PL4"]
            .into_iter()
            .enumerate()
        {
            self.tune_param(b(r.x, y, r.w, 78.), label, NumericField::Tune(i), "W");
            y += 78. + gap;
            self.panel(b(r.x + 18., y - gap / 2., r.w - 36., 1.), 0., c.edge, None);
        }
        self.switch_line(
            r.x + 18.,
            y,
            r.w - 36.,
            "自定义温度墙",
            OptionKey::Temp,
            t.temp_limit,
        );
        self.tune_param(
            b(r.x, y + 36., r.w, 78.),
            "温度墙",
            NumericField::Tune(3),
            "°C",
        );
        let note = if effective != configured {
            "联动限制生效 · PL4 至少比 PL2 高 20 W"
        } else {
            "PL1 ≤ PL2   ·   PL4 ≥ PL2 + 20 W"
        };
        self.text(
            note,
            b(r.x + 18., r.y + r.h - 35., r.w - 36., 22.),
            0,
            c.muted,
            0,
        );
    }
    // One layout for enabled and placeholder controls. The 54-unit header
    // and 50-unit footer are shared with the CPU card.
    fn gpu_rows(&mut self, r: Box2, disabled: bool) {
        let c = self.c;
        let t = self.s.details.tuning_draft;
        let caps = self
            .s
            .details
            .baseline
            .and_then(|b| b.sample.ok()?.editor_gpu());
        let base = disabled || !self.s.candidate || caps.is_some_and(|g| g.configurable_base);
        let fixed = !disabled && self.s.candidate && caps.is_some_and(|g| g.boost_max <= 5);
        let heights = [
            46.,
            if base { 78. } else { 0. },
            46.,
            if fixed { 32. } else { 78. },
            78.,
            78.,
        ];
        let gap = (r.h - 104. - heights.iter().sum::<f32>()) / if base { 5. } else { 4. };
        let x = r.x + 18.;
        let w = r.w - 36.;
        let right = x + w;
        let mut y = r.y + 54.;
        for (i, label) in [
            "超级性能",
            "基础功耗",
            "动态增强",
            "动态增强上限",
            "核心频率偏移",
            "显存频率偏移",
        ]
        .into_iter()
        .enumerate()
        {
            let height = heights[i];
            if height == 0. {
                continue;
            }
            if i == 0 || i == 2 {
                let capability;
                let (key, on, hint) = if i == 0 {
                    let hint = if let Some(g) = caps.filter(|_| self.s.candidate) {
                        let max = u16::from(g.base_max) + u16::from(g.boost_max);
                        capability = format!("最高 {max} W，关闭后不写入新的频偏。");
                        capability.as_str()
                    } else {
                        "使用硬件最高功耗额度。"
                    };
                    (OptionKey::Turbo, t.turbo, hint)
                } else {
                    (
                        OptionKey::Boost,
                        t.boost,
                        "关闭超级性能后，应用时使用这里的开关和上限。",
                    )
                };
                if disabled {
                    self.text(label, b(x, y, w - 52., 26.), 1, c.muted, 0);
                    self.panel(
                        b(right - 40., y + 2., 40., 23.),
                        12.,
                        c.subtle,
                        Some(c.edge),
                    );
                    self.panel(b(right - 35., y + 7., 13., 13.), 7., c.muted, None);
                } else {
                    self.switch_line(x, y, w, label, key, on);
                }
                self.text(hint, b(x, y + 28., w, 18.), 0, c.muted, 0);
            } else {
                let field = if i == 1 { 4 } else { i + 2 };
                let unit = if field < 6 { "W" } else { "MHz" };
                if disabled {
                    self.text(label, b(x, y, w - 112., 28.), 1, c.muted, 0);
                    let input = b(right - 105., y, 68., 28.);
                    self.panel(input, 7., c.subtle, Some(c.edge));
                    self.text("—", input, 1, c.muted, 1);
                    self.text(unit, b(right - 30., y, 30., 28.), 0, c.muted, 0);
                    self.panel(b(x + 2., y + 41., w - 4., 4.), 2., c.edge, None);
                    self.panel(b(x + 2., y + 36., 14., 14.), 7., c.muted, None);
                } else {
                    self.tune_param(
                        b(r.x, y, r.w, height),
                        label,
                        NumericField::Tune(field),
                        unit,
                    );
                }
            }
            y += height;
            if i + 1 < heights.len() {
                self.panel(b(x, y + gap / 2. - 0.5, w, 1.), 0., c.edge, None);
                y += gap;
            }
        }
    }
    // Pure artwork: no hit regions, range controls, or native edit anchors.
    fn disabled_gpu_card(&mut self, r: Box2) {
        let c = self.c;
        let x = r.x + 18.;
        self.panel(r, 17., c.subtle, Some(c.edge));
        self.icon("gpu", r.x + 17., r.y + 15., 24., false, false);
        self.text(
            "GPU 参数",
            b(x + 32., r.y + 11., r.w - 65., 32.),
            4,
            c.muted,
            0,
        );
        self.gpu_rows(r, true);
        let note = if self.s.candidate && self.s.tuning_access().discrete {
            "独显休眠或能力未确认，保留原值"
        } else {
            "当前为核显模式（独显已关闭），GPU 参数不可用"
        };
        let area = b(x, r.y + r.h - 40., r.w - 36., 28.);
        self.l
            .descriptions
            .push(("tuning/gpu-disabled", area, note.into()));
        if area.w >= 286. || self.s.candidate && self.s.tuning_access().discrete {
            self.text(note, area, 0, c.muted, 0);
        } else {
            self.text(
                "当前为核显模式（独显已关闭），",
                b(x, area.y - 10., area.w, 21.),
                0,
                c.muted,
                0,
            );
            self.text(
                "GPU 参数不可用",
                b(x, area.y + 11., area.w, 21.),
                0,
                c.muted,
                0,
            );
        }
    }
    fn gpu_card(&mut self, r: Box2) {
        let t = self.s.details.tuning_draft;
        if !self.s.tuning_access().discrete
            || (self.s.candidate
                && self
                    .s
                    .details
                    .baseline
                    .and_then(|b| b.sample.ok()?.editor_gpu())
                    .is_none())
        {
            self.disabled_gpu_card(r);
            return;
        }
        self.section(r, "gpu", "GPU 参数");
        self.gpu_rows(r, false);
        let measured;
        let hint = if self.s.candidate {
            let baseline = self.s.details.baseline;
            let sample = baseline.and_then(|b| b.sample.ok());
            if sample.is_some_and(|o| o.cached_gpu()) {
                "可编辑，应用时重新确认独显功耗"
            } else if !sample.is_some_and(|o| o.gpu_power_ready) {
                "GPU 功耗未确认，功耗与频率仅保存"
            } else if let Some([core, memory]) = baseline.and_then(|b| b.clock_khz) {
                let effect = if t.offsets().is_some() {
                    "退出归零"
                } else {
                    "不下发频偏"
                };
                measured = format!(
                    "偏移回读  核心 {:+} / 显存 {:+} MHz · {effect}",
                    core as f64 / 1000.,
                    memory as f64 / 1000.
                );
                measured.as_str()
            } else {
                "未读到可靠频偏，非零偏移不可应用"
            }
        } else if t.turbo {
            "最高额度与偏移生效，动态增强暂不生效"
        } else if t.boost {
            "使用基础功耗与动态增强，频率偏移暂不生效"
        } else {
            "仅使用基础功耗，频率偏移暂不生效"
        };
        self.text(
            hint,
            b(r.x + 16., r.y + r.h - 36., r.w - 32., 22.),
            0,
            self.c.muted,
            0,
        );
    }
    fn fan_panel(&mut self, r: Box2, rows: [Box2; 2]) {
        let c = self.c;
        let t = self.s.details.tuning_draft;
        self.section(r, "fan", "风扇曲线与响应");
        let lower = r.y + rows[1].y + rows[1].h + 10.;
        for y in [r.y + 49., lower, lower + 72.] {
            self.panel(b(r.x + 18., y, r.w - 36., 1.), 0., c.edge, None);
        }
        self.row(
            b(r.x, r.y + 53., r.w, 55.),
            "自定义风扇曲线",
            if self.s.candidate && !self.s.fan_curve_writable() {
                "风扇恢复条件未确认，曲线仅保存到本地。"
            } else {
                "应用时自动准备狂暴档，退出后恢复对应档位的风扇控制。"
            },
            Action::TuneOption(OptionKey::Fans),
            Some(t.custom_fans),
            "",
        );
        for (i, row) in rows
            .into_iter()
            .take(self.s.details.fans.count())
            .enumerate()
        {
            self.fan_chart(i, row.shift(0., r.y));
        }
        self.row(
            b(r.x, lower + 10., r.w, 54.),
            "平滑调速",
            "控制每一级响应时间。",
            Action::TuneOption(OptionKey::Smooth),
            Some(t.smooth),
            "",
        );
        let start = lower + 86.;
        self.text("每级响应时间", b(r.x + 18., start, 190., 34.), 1, c.text, 0);
        self.numeric_field(
            NumericField::Response,
            b(r.x + r.w - 134., start, 88., 34.),
            t.values[8],
            true,
        );
        self.text("ms", b(r.x + r.w - 39., start, 27., 34.), 0, c.muted, 0);
        self.slider(
            Action::Knob(Knob::Tune(8)),
            b(r.x + 10., start + 42., r.w - 20., 26.),
            LIMITS[8].ratio(t.values[8]),
        );
        self.text(
            "100 ms",
            b(r.x + 18., start + 72., 105., 24.),
            0,
            c.muted,
            0,
        );
        self.text(
            "12700 ms",
            b(r.x + r.w - 123., start + 72., 105., 24.),
            0,
            c.muted,
            2,
        );
    }
    fn fan_chart(&mut self, f: usize, r: Box2) {
        let c = self.c;
        let values = self.s.details.tuning_draft.fans[f];
        let cols = FanColumns::new(r.x, r.w, self.l.pixel_scale);
        let chart = b(cols.x[0], r.y + 70., cols.x[7] - cols.x[0], 106.);
        self.l.plots[f] = chart;
        self.panel(r, 13., c.subtle, Some(c.edge));
        self.text(
            format!(
                "{}{}曲线",
                self.s.fan_label(f),
                if self.s.integrated && self.s.details.fans.count() == 2 {
                    " "
                } else {
                    ""
                }
            ),
            b(r.x + 14., r.y + 13., r.w - 28., 30.),
            1,
            c.text,
            0,
        );
        self.text("转速 %", b(r.x + 12., r.y + 43., 76., 20.), 0, c.muted, 0);
        let ink = Series::FANS[f].pen(self.s).0;
        let bottom = chart.y + chart.h;
        for tick in [0, 50, 100] {
            let y = bottom - chart.h * tick as f32 / 100.;
            self.panel(b(chart.x, y, chart.w, 1.), 0., c.edge, None);
            self.text(
                tick.to_string(),
                b(r.x + 5., y - 9., 28., 18.),
                NODE_NUMBER,
                c.muted,
                2,
            );
        }
        let points: [_; 8] =
            std::array::from_fn(|i| (cols.x[i], bottom - chart.h * values[i] as f32 / 100.));
        for x in cols.x {
            self.panel(b(x, chart.y, 1., chart.h), 0., c.edge, None);
        }
        for pair in points.windows(2) {
            self.l.cmd.push(Cmd::Line(pair[0], pair[1], ink));
        }
        for (i, (x, y)) in points.into_iter().enumerate() {
            let a = Action::Fan(f, i);
            let hot = i < 7 && (self.s.hover == Some(a) || self.s.focus == a);
            if i < 7 {
                self.action(a, b(x - 11., y - 11., 22., 22.));
            }
            let radius = if hot { 6. } else { 4.5 };
            self.panel(
                b(x - radius, y - radius, 2. * radius, 2. * radius),
                radius,
                ink,
                None,
            );
            let rad = radius - 1.8;
            self.panel(b(x - rad, y - rad, 2. * rad, 2. * rad), rad, c.card, None);
            let left = x - cols.field / 2.;
            self.text(
                format!("{}°C", TEMPS[i]),
                b(left, bottom + 14., cols.field, 22.),
                0,
                c.muted,
                1,
            );
            self.numeric_field(
                NumericField::Duty(f, i),
                b(left, bottom + 42., cols.field, 36.),
                values[i] as i32,
                i < 7,
            );
            self.text("%", b(left, bottom + 83., cols.field, 22.), 0, c.muted, 1);
        }
    }
    pub(super) fn tune_footer(&mut self, x: f32, w: f32, h: f32, geometry: NoteLayout) {
        let c = self.c;
        let right = x + w;
        let note_y = h - geometry.height;
        let bar_y = note_y - 64.;
        self.panel(
            b(x - 24., h - self.l.footer, w + 48., self.l.footer),
            0.,
            c.bg,
            None,
        );
        let note = b(x, note_y, w, geometry.height);
        let accent = if self.s.contrast {
            c.accent
        } else if self.s.dark {
            0xe8b97a
        } else {
            0x944e14
        };
        let body_color = if self.s.contrast { c.text } else { c.muted };
        if self.s.contrast {
            self.panel(b(x, note_y, w, 1.), 0., c.text, None);
        }
        let first_line = note.y + geometry.first_line;
        self.text(
            "\u{e7ba}",
            b(
                x + 4.,
                first_line - geometry.icon_height / 2.,
                16.,
                geometry.icon_height,
            ),
            8,
            accent,
            1,
        );
        self.text(
            "警告",
            b(
                x + 24.,
                note.y + geometry.title_y,
                32.,
                note.h - geometry.title_y,
            ),
            15,
            accent,
            0,
        );
        let body = b(
            x + 58.,
            note.y + geometry.pad_y,
            (w - TUNING_NOTICE_CHROME_W).max(0.),
            (note.h - geometry.pad_y).max(0.),
        );
        self.l
            .descriptions
            .push(("tuning/disclaimer", note, format!("警告，{NOTICE}")));
        self.text(NOTICE, body, 16, body_color, 0);
        let d = &self.s.details;
        self.panel(b(x, bar_y, w, 64.), 14., c.card, Some(c.edge));
        if let Some(op) = self.s.details.pending_tune {
            let import = format!(
                "新建「{}」并放弃当前草稿？",
                d.pending_import.as_ref().map_or("", |p| p.0.as_str())
            );
            let title = match op {
                Import => &import as &str,
                Delete => "删除此方案并放弃当前草稿？",
                Restore => "用内置值覆盖此方案及草稿？",
                Revert => "用已存方案替换当前草稿？",
                Read => "用当前参数替换草稿？",
                _ => "确认操作？",
            };
            self.text(title, b(x + 18., bar_y + 5., w - 247., 54.), 1, c.text, 0);
            self.pill(
                A(Cancel),
                b(right - 208., bar_y + 14., 90., 36.),
                "取消",
                false,
            );
            self.pill(
                A(Confirm),
                b(right - 110., bar_y + 14., 94., 36.),
                "确认",
                true,
            );
            return;
        }
        let access = self.s.tuning_access();
        if self.s.candidate {
            let ready = d.book.turbo.is_some()
                && (self.s.released() || d.baseline.is_some_and(|b| b.sample.is_ok()))
                && !d.tune_unknown;
            let (status, detail) = self.s.tuning_status();
            // The headline shares the buttons' centerline. The caption
            // occupies the remaining space below it, with the same left inset.
            let title_box = b(x + 16., bar_y + 22., w - 317., 20.);
            let detail_box = b(title_box.x, title_box.y + title_box.h, title_box.w, 20.);
            self.text(status, title_box, 1, c.text, 0);
            self.text(detail, detail_box, 0, c.muted, 0);
            self.l.descriptions.push((
                "tuning/status",
                b(
                    title_box.x,
                    title_box.y,
                    title_box.w,
                    title_box.h + detail_box.h,
                ),
                format!("{status}。{detail}"),
            ));
            let selected = ready && d.book.selected().is_some_and(|p| access.allows(p));
            self.tune_button(
                A(Revert),
                b(right - 289., bar_y + 14., 90., 36.),
                "还原草稿",
                selected && d.dirty(access),
            );
            self.tune_button(
                A(SaveLocal),
                b(right - 190., bar_y + 14., 100., 36.),
                "保存到本地",
                selected && d.can_submit() && d.dirty(access),
            );
            self.tune_button(
                Action::Apply,
                b(right - 81., bar_y + 14., 65., 36.),
                "应用",
                self.s.can_apply_tuning(),
            );
            return;
        }
        let r = b(x + 18., bar_y + 5., w - 242., 54.);
        if d.book.items.is_empty() {
            let note = if self.s.mode == 3 && !self.s.mode_pending {
                "已应用参数仍在生效，当前没有已保存方案"
            } else {
                "请先新建或恢复方案"
            };
            self.l.descriptions.push(("tuning/status", r, note.into()));
            self.text(note, r, 1, c.text, 0);
        } else if d.tune_unknown || d.book.turbo.is_none() || access.allows(d.book.current()) {
            let status = if self.s.mode_pending {
                "档位待确认，请选择性能档位"
            } else {
                d.status_line(self.s.mode, access, self.s.tuning_is_applied())
            };
            self.l
                .descriptions
                .push(("tuning/status", r, status.into()));
            self.text(status, r, 1, c.text, 0);
        } else {
            let warning = "当前方案需开启独显，请切换「极致静音」或新建纯 CPU 方案";
            self.l
                .descriptions
                .push(("tuning/gpu-required", r, warning.into()));
            if r.w >= 392. {
                self.text(warning, r, 1, c.text, 0);
            } else {
                self.text(
                    "当前方案需开启独显，请切换",
                    b(r.x, r.y, r.w, 27.),
                    0,
                    c.text,
                    0,
                );
                self.text(
                    "「极致静音」或新建纯 CPU 方案",
                    b(r.x, r.y + 27., r.w, 27.),
                    0,
                    c.text,
                    0,
                );
            }
        }
        self.tune_button(
            A(Revert),
            b(right - 208., bar_y + 14., 98., 36.),
            "还原草稿",
            !d.book.items.is_empty() && d.dirty(access),
        );
        let r = b(right - 102., bar_y + 14., 86., 36.);
        let ok = self.s.can_apply_tuning();
        if ok {
            self.action(Action::Apply, r);
        }
        self.panel(r, 9., if ok { c.accent } else { c.subtle }, None);
        self.text(
            if self.s.candidate && self.s.details.book.turbo.is_none() {
                "暂不可用"
            } else {
                "应用"
            },
            r,
            2,
            if ok { c.bg } else { c.muted },
            1,
        );
    }
}

#[cfg(test)]
mod access_tests {
    use super::*;
    use openme_model::FanTopology::*;
    #[test]
    fn r32_manual_tuning_offers_explicit_reacquire_without_apply() {
        let mut s = State::default();
        s.page = Page::Tuning;
        s.candidate = true;
        s.native_modes = true;
        s.mode_pending = true;
        s.details.hardware = openme_model::service::HardwareControl::Active;
        s.mode = openme_model::MODE_UNKNOWN;
        for dpi in [96, 120, 144, 168, 192] {
            let l = Layout::at_dpi(true, 920., 600., &s, dpi);
            let button = l.area(A(Reacquire));
            assert!(button.w > 0. && button.x + button.w < l.area(A(Read)).x);
            assert_eq!(l.area(Action::Apply).w, 0.);
            assert!(!s.can_apply_tuning());
        }
        s.mode = 1;
        assert!(!s.can_reacquire_tuning() && s.tuning_read_only());
        s.mode = openme_model::MODE_UNKNOWN;
        s.details.hardware = openme_model::service::HardwareControl::Released;
        assert!(!s.can_reacquire_tuning());
    }

    #[test]
    fn r30_unknown_mode_shows_only_real_factory_readback() {
        let mut s = State::default();
        s.page = Page::Tuning;
        s.candidate = true;
        s.native_modes = true;
        s.mode_pending = true;
        s.details.hardware = openme_model::service::HardwareControl::Active;
        s.mode = openme_model::MODE_UNKNOWN;
        let mut b = openme_model::baseline::TuningBaseline::simulated(1, Some([80, 80, 100]));
        b.factory_raw[2] = Some([80, 80, 80]);
        assert!(b.valid());
        s.details.baseline = Some(b);
        for recovery in [true, false] {
            s.custom_slot = recovery;
            for dpi in [96, 144, 192] {
                let l = Layout::at_dpi(true, 920., 600., &s, dpi);
                assert!(l.area(A(Read)).w > 0.);
                assert_eq!(l.area(Action::Apply).w, 0.);
                assert_eq!(l.footer, 0.);
                assert_eq!(l.max_scroll, 0.);
                assert!(l
                    .descriptions
                    .iter()
                    .any(|(key, r, _)| *key == "tuning/read-only" && r.y + r.h <= l.height));
                assert!(l
                    .descriptions
                    .iter()
                    .any(|(k, _, t)| *k == "tuning/turbo" && t.contains("PL4 80 W")));
                assert!(!s.can_apply_tuning());
            }
        }
        b.factory_raw[2] = Some([99, 99, 99]);
        assert!(!b.valid());
        b.sample = Err(openme_model::baseline::ReadFailure::Incomplete);
        assert!(b.valid());
        b.factory_raw[2] = Some([255; 3]);
        assert!(!b.valid());
    }

    #[test]
    fn narrow_header_only_has_new_delete_more_and_file_actions_live_in_more() {
        let mut s = State::default();
        s.page = Page::Tuning;
        for dpi in [96, 120, 144, 192] {
            let l = Layout::at_dpi(true, 920., 600., &s, dpi);
            let mut r = l.area(A(Presets));
            assert!(r.w >= 200., "selector {}", r.w);
            let name = r;
            let header = l
                .actions
                .iter()
                .filter_map(|(op, rect)| (rect.y == name.y && rect.x > name.x).then_some(*op))
                .collect::<Vec<_>>();
            assert_eq!(header, [A(New), A(Delete), A(More)]);
            for op in [Import, Export] {
                assert_eq!(l.area(A(op)).w, 0.);
            }
            for op in [New, Delete, More] {
                let next = l.area(A(op));
                assert!(
                    next.w >= 52. && next.x >= r.x + r.w + 4. && next.x + next.w <= 920.,
                    "{op:?} {} {}",
                    next.x,
                    next.w
                );
                r = next;
            }
            assert!(l.area(A(New)).x >= name.x + name.w + 79.);
        }
        let tools = |s: &State| {
            s.details
                .tools(s.tuning_access(), s.candidate)
                .into_iter()
                .map(|v| v.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(tools(&s), [RenamePreset, Restore, Import, Export]);
        s.details.book.remove_selected();
        assert_eq!(
            tools(&s),
            [RenamePreset, Restore, RestoreDefaults, Import, Export]
        );
        s.details.tune_unknown = true;
        assert_eq!(
            tools(&s),
            [RenamePreset, Restore, RestoreDefaults, Import, Export, Read]
        );
        assert_eq!(Layout::new(true, 920., 600., &s).area(A(New)).w, 0.);
    }
    #[test]
    fn q46_defaults_are_independent_of_live_offsets_and_user_edits() {
        use openme_model::baseline::{GpuRange, GpuSample, LimitsSample, TuningBaseline};
        let mut book = openme_model::TuneBook::default();
        let mut read = TuningBaseline::simulated(1, book.turbo);
        let mut obs = read.sample.unwrap();
        obs.office = LimitsSample::Observed([25, 40, 75]);
        obs.balance = LimitsSample::Observed([45, 65, 100]);
        for gpu in [
            GpuSample::Unavailable,
            GpuSample::Awake(GpuRange {
                floor: 115,
                base_max: 115,
                boost_max: 25,
                configurable_base: false,
                base: None,
                boost: None,
            }),
        ] {
            obs.gpu = gpu;
            book.project_factory(Some(obs));
            let factory = book.extreme_default().unwrap();
            read.clock_khz = Some([10000, 100000]);
            obs.custom = LimitsSample::Observed([65, 75, 110]);
            for item in book.items.clone() {
                book.active = item.id.clone();
                let original = book.default_for(&item).unwrap();
                let mut edited = factory;
                edited.values[..3].copy_from_slice(&[65, 75, 110]);
                edited.values[6..8].copy_from_slice(&[10, 100]);
                book.saved = edited;
                book.project_factory(Some(obs));
                assert_eq!(book.project_saved(edited), edited);
                assert_eq!(book.extreme_default().unwrap(), factory);
                assert_eq!(factory.values[6..8], [0, 0]);
                assert_eq!(TuningAccess::creation_seed(edited).values[6..8], [0, 0]);
                assert!(book.restore());
                assert_eq!(book.saved, original);
                assert_eq!(book.saved.values[6..8], [0, 0]);
                assert_eq!(read.clock_khz, Some([10000, 100000]));
            }
        }
    }
    fn writable_tuning_state() -> State {
        State {
            page: Page::Tuning,
            candidate: true,
            native_modes: true,
            custom_slot: true,
            ..State::default()
        }
    }

    #[test]
    fn tuning_status_distinguishes_saved_and_confirmed_settings() {
        use openme_model::baseline::{GpuRange, GpuSample, LimitsSample, Supply, TuningBaseline};
        let mut s = writable_tuning_state();
        s.mode = 1;
        s.details.prefs.running_gpu = 1;
        s.details.tune_unknown = false;
        let mut b = TuningBaseline::simulated(1, s.details.book.turbo);
        let o = b.sample.as_mut().unwrap();
        o.supply = Supply::AcWithAdapterBit;
        o.standard = true;
        o.custom_active = Some(false);
        o.isolated = Some(false);
        o.custom = LimitsSample::Uninitialized;
        o.thermal_verified = true;
        o.keep_safe = true;
        let g = GpuRange {
            floor: 115,
            base_max: 115,
            boost_max: 25,
            configurable_base: false,
            base: None,
            boost: None,
        };
        o.gpu = GpuSample::Awake(g);
        o.gpu_power_ready = true;
        s.details.baseline = Some(b);
        let t = &mut s.details.book.saved;
        t.values[4..8].copy_from_slice(&[115, 25, 0, 0]);
        t.turbo = true;
        t.boost = false;
        s.details.tuning_draft = *t;
        assert_eq!(
            s.tuning_status(),
            ("方案已保存，尚未应用", "电脑当前使用均衡模式")
        );
        s.mode = 3;
        s.details.book.saved.values[6] = 10;
        s.details.tuning_draft = s.details.book.saved;
        s.details.prefs.tuning = s.details.book.saved;
        s.selection.applied = Some(s.details.book.current().clone());
        assert!(s.tuning_status().1.contains("尚未确认"));
        s.tuning_confirmed = true;
        assert_eq!(
            s.tuning_status(),
            ("当前方案已生效", "显卡正在使用方案中的功耗和频率设置")
        );
        let o = s
            .details
            .baseline
            .as_mut()
            .unwrap()
            .sample
            .as_mut()
            .unwrap();
        o.gpu = GpuSample::Cached(g);
        o.gpu_power_ready = false;
        assert!(s.tuning_status().1.contains("待确认"));
        s.details.tuning_draft.smooth ^= true;
        assert_eq!(s.tuning_status().0, "修改尚未保存");
    }

    #[test]
    fn tuning_status_left_aligns_with_headline_on_button_centerline() {
        let mut s = writable_tuning_state();
        for dpi in [96, 120, 144, 168, 192] {
            for width in [920., 1180., 1440.] {
                for compact in [false, true] {
                    s.compact = Some(compact);
                    let l = Layout::at_dpi(true, width, 600., &s, dpi);
                    let (_, area, words) = l
                        .descriptions
                        .iter()
                        .find(|v| v.0 == "tuning/status")
                        .unwrap();
                    let (title, scope) = words.split_once('。').unwrap();
                    let text = |label: &str| {
                        l.cmd
                            .iter()
                            .find_map(|cmd| match cmd {
                                Cmd::Text(r, t, slot, _, align) if t == label => {
                                    Some((*r, *slot, *align))
                                }
                                _ => None,
                            })
                            .unwrap()
                    };
                    let (top, headline, a) = text(title);
                    let (bottom, font, b) = text(scope);
                    let (button, _, _) = text("还原草稿");
                    assert_eq!((a, b, headline, font), (0, 0, 1, 0));
                    assert_eq!((top.x, top.w), (bottom.x, bottom.w));
                    assert!(top.x + top.w < button.x && top.y + top.h <= bottom.y);
                    assert_eq!(top.y + top.h / 2., button.y + button.h / 2.);
                    assert_eq!(bottom.y, top.y + top.h);
                    assert!(bottom.y + bottom.h <= button.y + button.h + 14.);
                    assert!(bottom.w >= scope.chars().count() as f32 * 12.);
                    assert!(area.y <= top.y && area.y + area.h >= bottom.y + bottom.h);
                }
            }
        }
    }

    #[test]
    fn warning_follows_operation_card_and_uses_the_full_available_width() {
        let mut s = writable_tuning_state();
        s.notice = Some("测试消息");
        s.details.book.turbo = None;
        for dpi in [96, 120, 144, 168, 192] {
            for (width, compact, height) in [
                (920., false, 44.),
                (920., true, 28.),
                (1180., false, 28.),
                (1180., true, 28.),
                (1440., false, 28.),
                (1440., true, 28.),
            ] {
                s.compact = Some(compact);
                let text_w = s.tuning_for_measurement(width).notice_width;
                for (dark, contrast) in [(false, false), (true, false), (false, true)] {
                    s.dark = dark;
                    s.contrast = contrast;
                    let c = s.palette();
                    let accent = if contrast {
                        c.accent
                    } else if dark {
                        0xe8b97a
                    } else {
                        0x944e14
                    };
                    let body = if contrast { c.text } else { c.muted };
                    for pending in [None, Some(Revert)] {
                        s.details.pending_tune = pending;
                        let l = Layout::at_dpi(true, width, 600., &s, dpi);
                        let (_, note, _) = l
                            .descriptions
                            .iter()
                            .find(|v| v.0 == "tuning/disclaimer")
                            .unwrap();
                        assert_eq!(note.h, height);
                        assert_eq!(l.footer, 68. + height);
                        assert_eq!(note.y + note.h, l.height);
                        let edge = l.height - l.footer;
                        assert!(l
                            .cmd
                            .iter()
                            .any(|cmd| matches!(cmd, Cmd::Clip(r) if r.y+r.h == edge)));
                        assert!(l.cmd.iter().any(|cmd| matches!(cmd,
                            Cmd::Panel(r, 14., fill, Some(line)) if r.y == edge+4. && r.h == 64.
                                && r.y+r.h==note.y && *fill==c.card && *line==c.edge
                        )));
                        assert_eq!(l.cmd.iter().any(|cmd| matches!(cmd,
                            Cmd::Panel(r, 0., fill, None) if r.y == note.y && r.h == 1. && *fill == c.text
                        )),contrast);
                        let text = |label: &str| {
                            l.cmd
                                .iter()
                                .find_map(|cmd| match cmd {
                                    Cmd::Text(r, name, slot, color, _) if name == label => {
                                        Some((*r, *slot, *color))
                                    }
                                    _ => None,
                                })
                                .unwrap()
                        };
                        let (r, slot, color) = text(NOTICE);
                        assert_eq!((slot, color), (16, body));
                        assert_eq!(r.w, text_w);
                        assert_eq!(r.x + r.w, note.x + note.w - 4.);
                        assert_eq!(r.y + r.h, l.height);
                        assert!(r.h >= height - 12. + 5.);
                        for (label, expected) in [("\u{e7ba}", 8), ("警告", 15)] {
                            let (left, slot, color) = text(label);
                            assert_eq!((slot, color), (expected, accent));
                            if expected == 8 {
                                assert_eq!(left.y + left.h / 2., r.y + 8.);
                            } else {
                                assert_eq!(left.y, r.y);
                            }
                            assert!(left.x + left.w <= r.x);
                        }
                        let toast = text("测试消息").0;
                        assert!(toast.y + toast.h <= edge);
                        assert_eq!(l.hit(note.x + note.w / 2., note.y + height / 2.), None);
                        if pending.is_some() {
                            for op in [Cancel, Confirm] {
                                let button = l.area(A(op));
                                assert_eq!(button.y, edge + 18.);
                                assert_eq!(l.hit(button.x + 1., button.y + 1.), Some(A(op)));
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn directwrite_wraps_only_the_warning_body_and_measures_without_a_baseline() {
        let mut s = State::default();
        s.page = Page::Tuning;
        s.details.book.turbo = None;
        let fonts = unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
            let fonts = Fonts::new(&factory).unwrap();
            for font in &fonts.0[..16] {
                assert_eq!(font.GetWordWrapping(), DWRITE_WORD_WRAPPING_NO_WRAP);
            }
            let title = &fonts.0[15];
            let body = &fonts.0[16];
            assert_eq!(title.GetFontSize(), 12.);
            assert_eq!(
                title.GetParagraphAlignment(),
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR
            );
            assert_eq!(title.GetFontWeight(), DWRITE_FONT_WEIGHT_BOLD);
            assert_eq!(body.GetFontSize(), 12.);
            assert_eq!(body.GetFontWeight(), DWRITE_FONT_WEIGHT_NORMAL);
            assert_eq!(body.GetWordWrapping(), DWRITE_WORD_WRAPPING_WRAP);
            assert_eq!(
                body.GetParagraphAlignment(),
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR
            );
            fonts
        };
        for dpi in [96, 120, 144, 168, 192] {
            for (width, compact) in [(1180., false), (920., false), (920., true), (1440., false)] {
                s.compact = Some(compact);
                let d = s.tuning_for_measurement(width);
                unsafe { fonts.measure_tuning(d, dpi) };
                let m = &d.metrics;
                assert_eq!(m.notice_body_width, d.notice_width);
                assert!(m.notice_height > 0. && m.notice_lines > 0);
                if width >= 1180. || compact {
                    assert_eq!(m.notice_lines, 1);
                }
                let note = note_layout(d.notice_width, d);
                assert!(note.height >= m.notice_height.ceil() + 12.);
                assert_eq!(note_layout(300., d).height, 60.);
                let (body_base, title_base, title_h, first_h, text_h) = (
                    m.first_baseline,
                    m.title_baseline,
                    m.title_height,
                    m.first_height,
                    m.notice_height,
                );
                assert!(body_base > 0. && title_base > 0. && m.icon_height > 0.);
                for (dark, contrast) in [(false, false), (true, false), (false, true), (true, true)]
                {
                    s.dark = dark;
                    s.contrast = contrast;
                    let l = Layout::at_dpi(true, width, 600., &s, dpi);
                    assert_eq!(l.footer, 68. + note.height);
                    let rect = |label: &str| {
                        l.cmd
                            .iter()
                            .find_map(|cmd| match cmd {
                                Cmd::Text(r, name, ..) if name == label => Some(*r),
                                _ => None,
                            })
                            .unwrap()
                    };
                    let (title, body, icon) = (rect("警告"), rect(NOTICE), rect("\u{e7ba}"));
                    let px = |y: f32| (y * dpi as f32 / 96.).round();
                    assert!((px(title.y + title_base) - px(body.y + body_base)).abs() <= 1.);
                    assert!((px(icon.y + icon.h / 2.) - px(body.y + first_h / 2.)).abs() <= 1.);
                    assert!(body.h >= text_h && title.h >= title_h);
                    for r in [title, body, icon] {
                        assert!(r.y >= 600. - note.height && r.y + r.h <= 600.001);
                    }
                }
            }
        }
    }

    #[test]
    fn narrow_footer_distinguishes_applied_saved_and_pending_parameters() {
        fn check(s: &State, message: &str, enabled: bool) {
            let l = Layout::new(true, 920., 600., s);
            let (_, status, text) = l
                .descriptions
                .iter()
                .find(|v| v.0 == "tuning/status")
                .unwrap();
            assert_eq!(text, message);
            assert!(status.w >= message.chars().count() as f32 * 14.);
            assert_eq!(l.area(Action::Apply).w > 0., enabled);
            let mut buttons = Vec::new();
            for c in &l.cmd {
                if let Cmd::Text(r, label, _, color, _) = c {
                    if r.y == status.y + 9. && r.h == 36. {
                        buttons.push(label.as_str());
                        assert!(r.x > status.x + status.w);
                        if label == "应用" && !enabled {
                            assert_eq!(*color, s.palette().muted);
                        }
                    }
                    assert_ne!(label, "重新读取");
                }
            }
            assert_eq!(buttons, ["还原草稿", "应用"]);
        }
        let mut s = State::default();
        s.page = Page::Tuning;
        s.mode = 1;
        s.details.tuning_draft = s.details.book.saved;
        check(&s, "当前未处于自定义模式 · 点击「应用」生效", true);
        s.details.tuning_draft.set_power(0, 30);
        check(&s, "参数已修改 · 点击「应用」保存并启用", true);
        s.mode = 3;
        check(&s, "参数已修改 · 点击「应用」保存并生效", true);
        s.selection.applied = Some(s.details.book.current().clone());
        s.details.prefs.tuning = s.details.tuning_draft;
        check(&s, "参数已修改 · 点击「应用」保存并生效", true);
        s.details.book.saved = s.details.tuning_draft;
        check(&s, "当前方案已应用", false);
        s.details.book.active = "preset_quiet".into();
        check(&s, "已切换方案 · 点击「应用」生效", true);
        s.details.tune_unknown = true;
        check(&s, "上次应用状态待确认，请在「更多」中重新读取", false);
        s.details.tune_unknown = false;
        s.details.book.turbo = None;
        check(&s, "当前机型缺少调校能力，仅供查看", false);
    }

    #[test]
    fn applied_comparison_uses_only_accessible_parameters() {
        let mut s = State::default();
        s.mode = 3;
        s.details.book.active = "preset_quiet".into();
        s.selection.applied = Some(s.details.book.current().clone());
        s.details.tuning_draft = s.details.prefs.tuning;
        s.details.book.saved = s.details.prefs.tuning;
        assert!(s.tuning_is_applied());
        s.details.tuning_draft.boost ^= true;
        assert!(s.can_apply_tuning());
        s.details.prefs.running_gpu = 0;
        assert!(s.tuning_is_applied());
        s.details.tuning_draft.set_duty(1, 0, 50);
        assert!(s.can_apply_tuning());
        s.details.fans = Single;
        assert!(s.tuning_is_applied());
        s.details.tuning_draft.smooth ^= true;
        assert!(s.can_apply_tuning());
    }

    #[test]
    fn r31_gpu_controls_and_text_follow_the_same_bound_range() {
        use openme_model::baseline::{GpuRange, GpuSample, TuningBaseline};
        let mut s = writable_tuning_state();
        s.details.prefs.running_gpu = 1;
        for (floor, max, db) in [(50, 100, 15), (115, 115, 25), (80, 150, 30), (35, 175, 35)] {
            let g = GpuRange {
                floor,
                base_max: max,
                boost_max: db,
                configurable_base: floor < max,
                base: None,
                boost: None,
            };
            for gpu in [GpuSample::Awake(g), GpuSample::Cached(g)] {
                let mut b = TuningBaseline::simulated(1, s.details.book.turbo);
                let obs = b.sample.as_mut().unwrap();
                obs.gpu = gpu;
                obs.gpu_power_ready = !obs.cached_gpu();
                s.details.baseline = Some(b);
                let t = &mut s.details.tuning_draft;
                t.turbo = false;
                t.boost = true;
                t.values[4..6].copy_from_slice(&[200, 40]);
                s.details.adapt_draft();
                let t = &s.details.tuning_draft;
                assert_eq!(t.values[4..6], [i32::from(max), i32::from(db)]);
                let knob = |i| Action::Knob(Knob::Tune(i)).range(&s);
                assert_eq!(
                    knob(4).map(|(_, r)| r.1),
                    (floor < max).then_some(max.into())
                );
                assert_eq!(knob(5).unwrap().1 .1, i32::from(db));
                let expected = format!("最高 {} W", u16::from(max) + u16::from(db));
                let l = Layout::new(true, 1180., 850., &s);
                assert!(l
                    .cmd
                    .iter()
                    .any(|c| matches!(c,Cmd::Text(_,v,..) if v.starts_with(&expected))));
                let obs = b.sample.unwrap();
                let power = obs.gpu_request(t).unwrap();
                if obs.cached_gpu() {
                    assert_eq!(power, openme_model::baseline::GpuPower::Keep);
                } else {
                    assert!(matches!(
                        power,
                        openme_model::baseline::GpuPower::Ranged { .. }
                    ));
                    assert_eq!(power.target(), Some((max, db)));
                    assert_eq!(power.clock_target(t), None);
                }
            }
        }
    }

    #[test]
    fn gpu_rows_share_card_bounds_with_even_gaps_for_all_capabilities() {
        use openme_model::baseline::{GpuRange, GpuSample, TuningBaseline};
        let mut s = writable_tuning_state();
        s.details.prefs.running_gpu = 1;
        for (width, height) in [(920., 600.), (1180., 850.), (1440., 1100.)] {
            for dpi in [96, 120, 144, 168, 192] {
                for (base, boost) in [(false, 5), (false, 25), (true, 5), (true, 25), (true, 0)] {
                    let mut baseline = TuningBaseline::simulated(1, s.details.book.turbo);
                    if boost != 0 {
                        baseline.sample.as_mut().unwrap().gpu = GpuSample::Awake(GpuRange {
                            floor: if base { 35 } else { 115 },
                            base_max: 115,
                            boost_max: boost,
                            configurable_base: base,
                            base: None,
                            boost: None,
                        });
                    }
                    s.details.baseline = Some(baseline);
                    s.details.tuning_draft.boost = true;
                    let l = Layout::at_dpi(true, width, height, &s, dpi);
                    let cards = l
                        .cmd
                        .iter()
                        .filter_map(|c| match c {
                            Cmd::Panel(r, 17., _, _) if r.h >= 560. && r.h <= 600. => Some(*r),
                            _ => None,
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(cards.len(), 2);
                    let r = cards[1];
                    assert!(
                        cards[0].y == r.y
                            && cards[0].h == r.h
                            && cards[0].x + cards[0].w < r.x
                            && r.x + r.w <= width
                    );
                    let row = |name: &str| {
                        l.cmd.iter().find_map(|c| match c {
                            Cmd::Text(q, t, ..)
                                if t == name && q.x >= r.x && q.y >= r.y && q.y < r.y + r.h =>
                            {
                                Some(*q)
                            }
                            _ => None,
                        })
                    };
                    assert_eq!(row("基础功耗").is_some(), base);
                    assert_eq!(
                        l.area(Action::Knob(Knob::Tune(4))).w > 0.,
                        base && boost != 0
                    );
                    assert_eq!(l.area(Action::Knob(Knob::Tune(5))).w > 0., boost > 5);
                    let mut bottom = None;
                    let mut gap = None;
                    for (label, h) in [
                        ("超级性能", 46.),
                        ("基础功耗", 78.),
                        ("动态增强", 46.),
                        ("动态增强上限", if boost == 5 { 32. } else { 78. }),
                        ("核心频率偏移", 78.),
                        ("显存频率偏移", 78.),
                    ] {
                        if label == "基础功耗" && !base {
                            continue;
                        }
                        let rect = row(label).unwrap();
                        assert!(rect.x + rect.w <= r.x + r.w && rect.y >= r.y + 54.);
                        if let Some(y) = bottom {
                            let dy: f32 = rect.y - y;
                            assert!(dy >= 10. && (dy - *gap.get_or_insert(dy)).abs() < 0.01);
                            assert!(l.cmd.iter().any(|c|matches!(c,Cmd::Panel(line,..) if line.x>=r.x && line.h==1. && line.y>y && line.y+1.<rect.y)));
                        }
                        bottom = Some(rect.y + h);
                    }
                    assert!((bottom.unwrap() - (r.y + r.h - 50.)).abs() < 0.01);
                    let hint = if boost == 0 {
                        "使用硬件最高功耗额度。".to_owned()
                    } else {
                        format!("最高 {} W，关闭后不写入新的频偏。", 115 + boost)
                    };
                    for (label, note) in [
                        ("超级性能", hint.as_str()),
                        ("动态增强", "关闭超级性能后，应用时使用这里的开关和上限。"),
                    ] {
                        let q = row(note).unwrap();
                        assert_eq!(q.y, row(label).unwrap().y + 28.);
                        assert!(q.x + q.w <= r.x + r.w && q.h == 18.);
                    }
                }
            }
        }
    }
    #[test]
    fn new_label_and_availability_ignore_dirty_power_limits() {
        let mut s = State::default();
        s.page = Page::Tuning;
        s.details.tuning_draft.values[0] = 999;
        for empty in [false, true] {
            if empty {
                while s.details.book.remove_selected() {}
                assert_eq!(s.details.tools(s.tuning_access(), false)[0], (New, "新建"));
            }
            let l = Layout::new(true, 920., 600., &s);
            assert!(l.area(A(New)).w > 0.);
            assert!(l
                .cmd
                .iter()
                .any(|c| matches!(c,Cmd::Text(_,t,..) if t=="新建")));
            s.details.tune_unknown = true;
            assert_eq!(Layout::new(true, 920., 600., &s).area(A(New)).w, 0.);
            s.details.tune_unknown = false;
        }
    }
    #[test]
    fn q41_gpu_controls_remain_editable_before_and_after_custom() {
        use openme_model::baseline::{GpuRange, GpuSample, TuningBaseline};
        let mut s = writable_tuning_state();
        s.details.prefs.running_gpu = 1;
        let g = GpuRange {
            floor: 115,
            base_max: 115,
            boost_max: 25,
            configurable_base: false,
            base: None,
            boost: None,
        };
        let mut b = TuningBaseline::simulated(1, s.details.book.turbo);
        for (mode, gpu) in [
            (1, GpuSample::Cached(g)),
            (3, GpuSample::Awake(g)),
            (3, GpuSample::Cached(g)),
        ] {
            b.sample.as_mut().unwrap().gpu = gpu;
            assert!(b.valid());
            s.mode = mode;
            s.details.baseline = Some(b);
            s.details.reload();
            s.details.tuning_draft.boost = true;
            s.details.tuning_draft.turbo = false;
            let layout = Layout::new(true, 1360., 1100., &s);
            for a in [
                Action::TuneOption(OptionKey::Turbo),
                Action::TuneOption(OptionKey::Boost),
                Action::Knob(Knob::Tune(5)),
                Action::Field(NumericField::Tune(5)),
            ] {
                assert!(layout.area(a).w > 0., "missing {a:?} in mode {mode}");
            }
            assert!(Action::Knob(Knob::Tune(4)).range(&s).is_none());
            assert!(Action::Knob(Knob::Tune(5)).range(&s).is_some());
        }
        b.sample.as_mut().unwrap().standard = true;
        b.sample.as_mut().unwrap().gpu_power_ready = true;
        assert!(!b.valid());
        s.details.prefs.running_gpu = 0;
        assert!(Action::Knob(Knob::Tune(5)).range(&s).is_none());
        assert_eq!(
            Layout::new(true, 1360., 1100., &s)
                .area(Action::TuneOption(OptionKey::Boost))
                .w,
            0.
        );
    }
    #[test]
    fn fixed_boost_stays_fixed_with_switch_on_or_off() {
        use openme_model::baseline::{GpuRange, GpuSample, TuningBaseline};
        let mut s = writable_tuning_state();
        s.details.prefs.running_gpu = 1;
        let mut baseline = TuningBaseline::simulated(1, s.details.book.turbo);
        baseline.sample.as_mut().unwrap().gpu = GpuSample::Awake(GpuRange {
            floor: 35,
            base_max: 115,
            boost_max: 5,
            configurable_base: true,
            base: None,
            boost: None,
        });
        s.details.baseline = Some(baseline);
        s.details.tuning_draft.values[5] = 5;
        for on in [false, true] {
            s.details.tuning_draft.boost = on;
            let l = Layout::new(true, 1360., 1100., &s);
            assert_eq!(
                l.cmd
                    .iter()
                    .filter(|c| matches!(c,Cmd::Text(_,v,..) if v=="5 W（固定）"))
                    .count(),
                1
            );
            assert_eq!(l.area(Action::Knob(Knob::Tune(5))).w, 0.);
            assert_eq!(l.area(Action::Field(NumericField::Tune(5))).w, 0.);
            assert!(Action::Knob(Knob::Tune(5)).range(&s).is_none());
        }
    }
    #[test]
    fn disabled_gpu_has_no_controls_or_ranges_and_cpu_drafts_remain_available() {
        let mut s = State::default();
        s.page = Page::Tuning;
        s.details.prefs.running_gpu = 0;
        s.details.tuning_draft.set_power(0, 30);
        let l = Layout::new(true, 1360., 1100., &s);
        let text = |label: &str| {
            l.cmd
                .iter()
                .filter(|c| matches!(c,Cmd::Text(_,v,..) if v==label))
                .count()
        };
        assert_eq!(text("独显已关闭"), 4);
        assert!(text("—") >= 4);
        assert_eq!(text("当前为核显模式（独显已关闭），GPU 参数不可用"), 1);
        for i in 4..=7 {
            let k = Action::Knob(Knob::Tune(i));
            assert_eq!(l.area(k).w, 0.);
            assert!(k.range(&s).is_none());
            assert_eq!(l.area(Action::Field(NumericField::Tune(i))).w, 0.);
        }
        for a in [
            Action::TuneOption(OptionKey::Turbo),
            Action::TuneOption(OptionKey::Boost),
            Action::Apply,
        ] {
            assert_eq!(l.area(a).w, 0.);
        }
        assert!(l.area(Action::Knob(Knob::Tune(0))).w > 0.);
        s.details.book.active = "preset_quiet".into();
        let quiet = Layout::new(true, 1360., 1100., &s);
        assert!(quiet.area(Action::Apply).w > 0.);
        s.details.prefs.running_gpu = 1;
        let awake = Layout::new(true, 1360., 1100., &s);
        assert!(awake.area(Action::TuneOption(OptionKey::Boost)).w > 0.);
        assert!(awake.area(Action::Knob(Knob::Tune(7))).w > 0.);
    }

    #[test]
    fn fan_editor_has_only_the_installed_channels() {
        for (integrated, fans, labels) in [
            (false, Dual, vec!["CPU 风扇曲线", "GPU 风扇曲线"]),
            (true, Dual, vec!["风扇 1 曲线", "风扇 2 曲线"]),
            (true, Single, vec!["系统风扇曲线"]),
        ] {
            let mut s = State::default();
            s.integrated = integrated;
            s.page = Page::Tuning;
            s.details.fan_tab = true;
            s.details.fans = fans;
            let l = Layout::new(true, 920., 850., &s);
            for label in labels {
                assert!(l
                    .cmd
                    .iter()
                    .any(|c| matches!(c,Cmd::Text(_,t,..) if t==label)));
            }
            assert_eq!(l.plots[1].w > 0., fans == Dual);
            assert_eq!(Action::Fan(1, 0).range(&s).is_some(), fans == Dual);
            assert_eq!(
                l.area(Action::Field(NumericField::Duty(1, 0))).w > 0.,
                fans == Dual
            );
        }
    }
}

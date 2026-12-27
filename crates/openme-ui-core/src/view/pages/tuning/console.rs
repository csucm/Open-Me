use super::*;

const LABELS: [&str; 8] = [
    "PL1",
    "PL2",
    "PL4",
    "温度墙",
    "基础 TGP",
    "动态增强",
    "核心偏移",
    "显存偏移",
];

#[derive(Default)]
pub struct TuneMetrics {
    dpi: u32,
    name: String,
    limits: [i32; 3],
    pub(super) links: [f32; 3],
    cell: f32,
    name_width: f32,
    pub(super) notice_height: f32,
    pub(super) first_height: f32,
    pub(super) first_baseline: f32,
    pub(super) title_baseline: f32,
    pub(super) title_height: f32,
    pub(super) icon_height: f32,
    pub(super) notice_lines: u32,
    pub(super) notice_body_width: f32,
}
impl Fonts {
    pub(crate) unsafe fn measure_tuning(&self, d: &mut Details, dpi: u32) {
        let body_width = d.notice_width;
        let name = d.book.selected().map_or("", |p| p.name.as_str());
        let limits = openme_model::TuneBook::effective(d.book.ceilings);
        let cache = &mut d.metrics;
        let dpi_reset = cache.dpi != dpi;
        let notice_reset = dpi_reset || cache.notice_body_width != body_width;
        if !notice_reset && cache.name == name && cache.limits == limits {
            return;
        }
        let measure = |label: &str, font: usize| {
            let text = label.encode_utf16().collect::<Vec<_>>();
            let mut m = DWRITE_TEXT_METRICS::default();
            if self
                .2
                .CreateTextLayout(&text, &self.0[font], 1024., 64.)
                .and_then(|layout| layout.GetMetrics(&mut m))
                .is_ok()
                && m.width.is_finite()
                && m.width > 0.
            {
                m.width
            } else {
                f32::INFINITY
            }
        };
        let line = |label: &str, slot: usize, width: f32| {
            let text = label.encode_utf16().collect::<Vec<_>>();
            let layout = self
                .2
                .CreateTextLayout(&text, &self.0[slot], width.max(1.), 256.)
                .ok()?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics).ok()?;
            let mut lines = vec![DWRITE_LINE_METRICS::default(); metrics.lineCount as usize];
            let mut count = 0;
            layout.GetLineMetrics(Some(&mut lines), &mut count).ok()?;
            let first = lines.first()?;
            (count == metrics.lineCount
                && first.height > 0.
                && first.baseline > 0.
                && metrics.height.is_finite()
                && metrics.height > 0.)
                .then_some((metrics.height, count, first.height, first.baseline))
        };
        if notice_reset {
            (
                cache.notice_height,
                cache.notice_lines,
                cache.first_height,
                cache.first_baseline,
            ) = line(NOTICE, 16, body_width).unwrap_or_default();
        }
        if dpi_reset {
            let (_, _, height, baseline) = line("警告", 15, 32.).unwrap_or_default();
            cache.title_height = height;
            cache.title_baseline = baseline;
            cache.icon_height = line("\u{e7ba}", 8, 16.).map_or(0., |m| m.2);
            // Reserve the widest labels and readouts, independent of current slider values.
            let labels = LABELS
                .iter()
                .chain(["未生效", "未开启", "独显已关闭"].iter())
                .map(|s| measure(s, 0));
            let values = [
                "↑235 W",
                "↑255 W",
                "100 °C",
                "最高额度",
                "默认",
                "+1000 MHz",
                "+999 MHz",
                "+200 MHz",
            ];
            cache.cell = labels
                .chain(values.iter().map(|s| measure(s, 2)))
                .fold(0., f32::max);
        }
        if dpi_reset || cache.limits != limits {
            cache.links = limits.map(|cap| measure(&limit_caption(cap), 0));
            cache.limits = limits;
        }
        if dpi_reset || cache.name != name {
            cache.name_width = measure(name, 1);
            cache.name = name.to_owned();
        }
        cache.dpi = dpi;
        cache.notice_body_width = body_width;
    }
}
pub(super) fn limit_caption(cap: i32) -> String {
    format!("{cap} W  调整上限")
}

#[derive(Clone, Copy)]
pub(super) struct Console {
    center: f32,
    cells: [Box2; 8],
    name_w: f32,
    pub(super) height: f32,
}
impl Console {
    pub(super) fn new(x: f32, w: f32, scale: f32, metrics: &TuneMetrics) -> Self {
        let px = |n: f32| (n * scale).round();
        let mid = px(x + w / 2.);
        let gap = (8. * scale).ceil();
        let pad = (16. * scale).ceil();
        let cells = |cols: usize| -> [Box2; 8] {
            std::array::from_fn(|i| {
                let (start, end) = if i < 4 {
                    (px(x), mid)
                } else {
                    (mid, px(x + w))
                };
                let stride = (end - start - 2. * pad + gap) / cols as f32;
                let col = (i % cols) as f32;
                let left = start + pad + (stride * col).round();
                let right = start + pad + (stride * (col + 1.)).round() - gap;
                b(
                    left / scale,
                    60. + (i % 4 / cols) as f32 * 64.,
                    (right - left) / scale,
                    64.,
                )
            })
        };
        let mut boxes = cells(4);
        let required = ((metrics.cell + 2.) * scale).ceil();
        let narrow = metrics.cell <= 0. || boxes.iter().any(|r| (r.w * scale).round() < required);
        if narrow {
            boxes = cells(2);
        }
        // Keep 12 full-width characters visible even when the menu is closed.
        let text_w = if metrics.name_width.is_finite() {
            metrics.name_width.ceil()
        } else {
            220.
        };
        let name_w = (text_w + 44.).max(212.).min(w - 388.);
        Self {
            center: mid / scale,
            cells: boxes,
            name_w,
            height: if narrow { 196. } else { 132. },
        }
    }
}
impl Ui<'_> {
    pub(super) fn console(&mut self, x: f32, y: f32, w: f32, g: Console) {
        let s = self.s;
        let c = self.c;
        let d = &s.details;
        let t = d.tuning_draft;
        let v = t.values;
        let caps = openme_model::TuneBook::effective(d.book.ceilings);
        let edge = x + w - 16.;
        self.panel(b(x, y, w, g.height), 17., c.card, Some(c.edge));
        let name = b(x + 16., y + 9., g.name_w, 34.);
        let naming = s.editing && d.numeric.is_none();
        if naming {
            self.action(Action::Rename, name);
            self.ambient_shadow(name, 6., true);
            self.panel(name, 6., c.input_bg, Some(c.input_edge));
        } else {
            self.button(A(Presets), name, false);
            self.text(
                &d.book.current().name,
                b(name.x + 10., name.y, name.w - 40., 34.),
                1,
                c.text,
                0,
            );
            self.chevron(name);
        }
        let kind = if naming && d.naming_new {
            "新建"
        } else if d.book.current().builtin {
            "内置方案"
        } else {
            "我的方案"
        };
        let status = if d.tune_unknown {
            "未确认"
        } else if d.ceiling_edit.is_some() {
            "上限待确认"
        } else if (0..3).any(|i| v[i] > caps[i]) {
            "草稿超限"
        } else if d.dirty(s.tuning_access()) {
            "已修改"
        } else if s.tuning_is_applied() {
            "已应用"
        } else {
            if s.candidate {
                "方案草稿"
            } else {
                "待应用"
            }
        };
        let mx = name.x + name.w + 10.;
        let start = edge - 70. - 2. * 60.;
        if start - mx >= 149. {
            self.text(format!("{kind}  ·"), b(mx, name.y, 68., 34.), 0, c.muted, 0);
            self.text(
                status,
                b(mx + 69., name.y, start - mx - 73., 34.),
                5,
                c.accent,
                0,
            );
        } else {
            self.text(
                kind,
                b(mx, name.y - 2., start - mx - 4., 18.),
                0,
                c.muted,
                0,
            );
            self.text(
                status,
                b(mx, name.y + 16., start - mx - 4., 18.),
                0,
                c.accent,
                0,
            );
        }
        for (i, (op, label)) in [(New, "新建"), (Delete, "删除")].into_iter().enumerate() {
            let enabled = op != New || d.new_tuning().is_some();
            self.tune_button(
                A(op),
                b(start + i as f32 * 60., name.y, 54., 34.),
                label,
                enabled,
            );
        }
        let more = b(edge - 70., name.y, 70., 34.);
        self.button(A(More), more, false);
        self.text("更多", b(more.x + 7., more.y, 34., 34.), 1, c.text, 1);
        self.chevron(more);
        self.panel(b(x + 16., y + 52., w - 32., 1.), 0., c.edge, None);
        self.panel(
            b(g.center - 0.5, y + 60., 1., g.height - 68.),
            0.,
            c.edge,
            None,
        );
        for (i, rect) in g.cells.into_iter().enumerate() {
            let r = rect.shift(0., y);
            let warn = i < 3 && v[i] > caps[i];
            let offline = i >= 4
                && (!s.tuning_access().discrete
                    || s.candidate
                        && d.baseline
                            .and_then(|b| b.sample.ok()?.editor_gpu())
                            .is_none());
            let disabled = match i {
                _ if offline && s.candidate => "保留原值",
                _ if offline => "独显已关闭",
                5 if t.turbo => "未生效",
                5 if !t.boost => "未开启",
                6 | 7 if !t.turbo => "未生效",
                _ => "",
            };
            let value = match i {
                _ if offline => "—".into(),
                3 if !t.temp_limit => "默认".into(),
                3 => format!("{} °C", v[i]),
                4 if t.turbo => "最高额度".into(),
                6 | 7 => format!("{:+} MHz", v[i]),
                _ => format!("{}{} W", if warn { "↑" } else { "" }, v[i]),
            };
            let ink = if warn {
                c.accent
            } else if disabled.is_empty() {
                c.text
            } else {
                c.muted
            };
            self.text(LABELS[i], b(r.x, r.y, r.w, 19.), 0, c.muted, 1);
            self.text(value, b(r.x, r.y + 20., r.w, 24.), 2, ink, 1);
            if !disabled.is_empty() {
                self.text(disabled, b(r.x, r.y + 45., r.w, 18.), 0, c.muted, 1);
            }
        }
    }
}

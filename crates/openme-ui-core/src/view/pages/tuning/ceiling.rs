use super::*;

/// Transient input is independent of the profile, power draft and readback.
pub struct CeilingPopover {
    pub index: usize,
    pub profile: usize,
    pub revision: u64,
    pub active: String,
    pub baseline: [i32; 3],
    pub candidate: i32,
    pub text: String,
    pub valid: bool,
}
impl CeilingPopover {
    pub fn new(
        index: usize,
        profile: usize,
        revision: u64,
        book: &openme_model::TuneBook,
    ) -> Option<Self> {
        book.ceiling_range(index)?;
        let candidate = book.ceilings[index];
        Some(Self {
            index,
            profile,
            revision,
            active: book.active.clone(),
            baseline: book.ceilings,
            candidate,
            text: candidate.to_string(),
            valid: true,
        })
    }
    pub fn set_text(&mut self, text: String, range: Range) {
        self.text = text;
        let value = self.text.trim();
        let parsed = value
            .parse::<i32>()
            .ok()
            .filter(|&v| value.bytes().all(|b| b.is_ascii_digit()) && range.valid(v));
        self.valid = parsed.is_some();
        if let Some(v) = parsed {
            self.candidate = v;
        }
    }
    pub fn set(&mut self, value: i32) {
        self.candidate = value;
        self.text = value.to_string();
        self.valid = true;
    }
}

impl Ui<'_> {
    pub(in crate::view) fn ceiling_layer(&mut self) {
        let d = &self.s.details;
        let Some(pop) = d.ceiling_edit.as_ref() else {
            return;
        };
        let i = pop.index;
        let Some(range) = d.book.ceiling_range(i) else {
            return;
        };
        let Some(default) = d.book.ceiling_default(i) else {
            return;
        };
        let anchor = self.l.area(A(EditLimits(i)));
        let top = 40.;
        let bottom = self.l.height - self.l.footer - 8.;
        let left = self.l.body_x + 24.;
        let right = self.l.width - 24.;
        if anchor.w <= 0.
            || anchor.y + anchor.h <= 32.
            || anchor.y >= bottom + 8.
            || bottom - top < 164.
            || right - left < 272.
        {
            return;
        }
        let width = (right - left).min(308.);
        let height = (bottom - top).min(202.);
        let x = (anchor.x + anchor.w - width).clamp(left, (right - width).max(left));
        let below = anchor.y + anchor.h + 6.;
        let above = anchor.y - height - 6.;
        let y = if below + height <= bottom {
            below
        } else {
            above.clamp(top, (bottom - height).max(top))
        };
        let card = b(x, y, width, height);
        self.l.ceiling_box = Some(card);
        // Only these actions participate in focus traversal and hit testing.
        self.l.actions.clear();
        let c = self.c;
        self.ambient_shadow(card, 12., false);
        self.panel(
            card,
            12.,
            c.card,
            Some(if self.s.contrast { c.text } else { c.edge }),
        );
        let left = x + 14.;
        let right = x + width - 14.;
        let inner = right - left;
        let tight = height < 196.;
        let title = if tight { y + 3. } else { y + 9. };
        self.text(
            format!("调整 {} 软上限", ["PL1", "PL2", "PL4"][i]),
            b(left, title, 144., 22.),
            2,
            c.text,
            0,
        );
        self.text(
            format!("默认 {default} W"),
            b(left + 145., title, inner - 145., 22.),
            0,
            c.muted,
            2,
        );
        let field_y = title + if tight { 23. } else { 29. };
        self.text("配置值", b(left, field_y, inner - 112., 28.), 1, c.text, 0);
        let field = NumericField::Ceiling(i);
        let rect = b(right - 98., field_y, 74., 28.);
        if pop.valid || d.numeric == Some(field) {
            self.numeric_field(field, rect, pop.candidate, true);
        } else {
            self.action(Action::Field(field), rect);
            self.panel(rect, 7., c.card, Some(c.accent));
            self.text("无效", rect, 0, c.accent, 1);
        }
        self.text("W", b(right - 19., field_y, 19., 28.), 0, c.muted, 1);
        let slider_y = field_y + if tight { 28. } else { 32. };
        self.slider(
            Action::Knob(Knob::Ceiling(i)),
            b(left - 8., slider_y, inner + 16., 22.),
            range.ratio(pop.candidate),
        );
        self.text(
            format!("{} W", range.0),
            b(left, slider_y + 22., 90., 17.),
            0,
            c.muted,
            0,
        );
        self.text(
            format!("{} W", range.1),
            b(right - 90., slider_y + 22., 90., 17.),
            0,
            c.muted,
            2,
        );
        let mut preview = pop.baseline;
        preview[i] = pop.candidate;
        let [p1, p2, p4] = openme_model::TuneBook::effective(preview);
        let line = if pop.valid {
            format!("生效上限   PL1 {p1}  ·  PL2 {p2}  ·  PL4 {p4} W")
        } else {
            format!("请输入 {}–{} W 范围内的整数", range.0, range.1)
        };
        self.text(
            line,
            b(left, slider_y + if tight { 39. } else { 44. }, inner, 20.),
            0,
            if pop.valid { c.text } else { c.accent },
            0,
        );
        let buttons = y + height - if tight { 34. } else { 44. };
        self.pill(
            A(DefaultLimit),
            b(left, buttons, 84., 30.),
            "恢复默认",
            false,
        );
        self.pill(
            A(CancelLimits),
            b(right - 144., buttons, 68., 30.),
            "取消",
            false,
        );
        self.pill(
            A(AcceptLimits),
            b(right - 68., buttons, 68., 30.),
            "确认",
            true,
        );
    }
}

use super::*;
use openme_model::CustomPrompt::*;

impl State {
    pub fn open_prompt(&mut self, reason: openme_model::CustomPrompt) {
        self.menu = None;
        self.hover = None;
        self.details.tray_draft = None;
        self.prompt = Some(reason);
        self.focus = Action::ResolveCustom(false);
    }
    pub(crate) fn prompt_text(&self) -> (&'static str, &'static str) {
        match self.prompt {
            Some(First) => ("尚未选择自定义方案", "请先选择或新建一个方案"),
            Some(Missing) => ("上次选择的方案已失效", "请重新选择可用的自定义方案"),
            Some(Discrete) => ("当前方案需要开启独显", "独显已关闭，请选择其他方案"),
            Some(Balanced) => ("因独显已关闭，原自定义方案已停用", "并已切换回均衡模式"),
            None => ("", ""),
        }
    }
    pub(crate) fn prompt_label(&self, go: bool) -> &'static str {
        match (self.prompt == Some(Balanced), go) {
            (true, true) => "前往自定义调校重选",
            (true, false) => "保持均衡",
            (false, true) => "前往自定义调校选择",
            (false, false) => "取消",
        }
    }
}
impl Ui<'_> {
    pub(super) fn custom_modal(&mut self, w: f32, h: f32) {
        self.l.actions.clear();
        // Keep sampling the visible background. Region redraws replay the modal last.
        self.l.footer = 0.;
        self.l.max_scroll = 0.;
        let c = self.s.palette_for(3);
        let x = (w - 344.) / 2.;
        let y = (h - 160.) / 2.;
        let card = b(x, y, 344., 160.);
        if !self.s.contrast {
            self.l
                .cmd
                .push(Cmd::Translucent(b(0., 0., w, h), 0., 0x101620, 0.36));
            self.ambient_shadow(card, 14., false);
        }
        self.panel(
            card,
            14.,
            c.card,
            Some(if self.s.contrast { c.text } else { c.edge }),
        );
        let (reason, detail) = self.s.prompt_text();
        self.text(reason, b(x + 8., y + 14., 328., 30.), 2, c.text, 1);
        self.text(detail, b(x + 8., y + 46., 328., 26.), 1, c.muted, 1);
        if let Some(msg) = self.s.notice {
            self.text(msg, b(x + 8., y + 72., 328., 20.), 0, c.muted, 1);
        }
        for (go, r) in [
            (true, b(x + 16., y + 102., 190., 40.)),
            (false, b(x + 216., y + 102., 112., 40.)),
        ] {
            let a = Action::ResolveCustom(go);
            self.button(a, r, go);
            self.text(
                self.s.prompt_label(go),
                r,
                2,
                if go { c.accent } else { c.text },
                1,
            );
            if self.s.keyboard && self.s.focus == a {
                self.l.cmd.push(Cmd::Stroke(
                    r.inset(-2.),
                    10.,
                    if self.s.contrast { c.text } else { c.accent },
                    1.,
                    2.,
                ));
            }
        }
    }
}

use super::*;
use openme_model::service::{Group, ResidentPrefs};

impl ServiceAction {
    pub fn tray_control(self) -> bool {
        matches!(
            self,
            TrayGroup(_) | TrayMove(..) | TrayDefaults | TrayCancel | TraySave
        )
    }
}
impl Details {
    // Only the two edited fields belong to this dialog. Preserve fresh OSD and hover preferences.
    pub fn tray_action(&mut self, op: ServiceAction) -> Option<Preference> {
        match op {
            TrayOpen if self.tray_draft.is_none() => self.tray_draft = Some(self.options.resident),
            TrayCancel => self.tray_draft = None,
            TraySave => {
                let draft = self.tray_draft.take()?;
                return Some(Preference::Resident(ResidentPrefs {
                    order: draft.order,
                    enabled: draft.enabled,
                    ..self.options.resident
                }));
            }
            TrayDefaults => {
                let d = self.tray_draft.as_mut()?;
                let defaults = ResidentPrefs::default();
                d.order = defaults.order;
                d.enabled = defaults.enabled;
            }
            TrayGroup(g) => self.tray_draft.as_mut()?.enabled[g as usize] ^= true,
            TrayMove(g, down) => self.tray_draft.as_mut()?.move_group(g, down)?,
            _ => (),
        }
        None
    }
}
impl Ui<'_> {
    pub(crate) fn tray_modal(&mut self, w: f32, h: f32) {
        let Some(d) = self.s.details.tray_draft else {
            return;
        };
        self.l.actions.clear();
        self.l.footer = 0.;
        self.l.max_scroll = 0.;
        let width = 544f32.min(w - 32.);
        let height = 542f32.min(h - 48.);
        let x = (w - width) / 2.;
        let y = (h - height) / 2. + 8.;
        let card = b(x, y, width, height);
        let c = self.c;
        if !self.s.contrast {
            self.l
                .cmd
                .push(Cmd::Translucent(b(0., 0., w, h), 0., 0x101620, 0.38));
            self.ambient_shadow(card, 14., false);
        }
        self.panel(
            card,
            14.,
            c.card,
            Some(if self.s.contrast { c.text } else { c.edge }),
        );
        self.text(
            "托盘内容",
            b(x + 22., y + 14., width - 44., 32.),
            4,
            c.text,
            0,
        );
        self.text(
            "仅改变托盘显示；设置与退出始终保留。左键继续使用唤醒面板偏好。",
            b(x + 22., y + 47., width - 44., 25.),
            1,
            c.muted,
            0,
        );
        let edge = x + width - 22.;
        let row = (height - 158.) / 6.;
        for (i, g) in d.order.into_iter().enumerate() {
            let top = y + 80. + i as f32 * row;
            let mid = top + row / 2.;
            self.rule(x + 22., top, width - 44.);
            let optional = matches!(g, Group::Cooling | Group::Awake);
            self.text(
                g.title(),
                b(
                    x + 24.,
                    mid - if optional { 23. } else { 14. },
                    width - 240.,
                    28.,
                ),
                1,
                c.text,
                0,
            );
            if optional {
                self.text(
                    "可选快捷操作",
                    b(x + 24., mid + 2., width - 240., 22.),
                    0,
                    c.muted,
                    0,
                );
            }
            self.toggle(
                A(TrayGroup(g)),
                edge - 184.,
                mid - 12.,
                d.enabled[g as usize],
            );
            for down in [false, true] {
                let r = b(edge - if down { 60. } else { 128. }, mid - 16., 60., 32.);
                let label = if down { "下移" } else { "上移" };
                if i == if down { 5 } else { 0 } {
                    self.panel(r, 7., c.subtle, None);
                    self.text(label, r, 1, c.muted, 1);
                } else {
                    self.pill(A(TrayMove(g, down)), r, label, false);
                }
            }
        }
        let base = y + height;
        self.rule(x + 22., base - 78., width - 44.);
        self.pill(
            A(TrayDefaults),
            b(x + 22., base - 57., 106., 36.),
            "恢复默认",
            false,
        );
        self.pill(
            A(TraySave),
            b(edge - 196., base - 57., 94., 36.),
            "保存",
            true,
        );
        self.pill(
            A(TrayCancel),
            b(edge - 94., base - 57., 94., 36.),
            "取消",
            false,
        );
        if self.s.keyboard {
            let r = self.l.area(self.s.focus);
            if r.w > 0. {
                self.l.cmd.push(Cmd::Stroke(
                    r.inset(-2.),
                    8.,
                    if self.s.contrast { c.text } else { c.accent },
                    1.,
                    2.,
                ));
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn draft_cancel_reset_save_once() {
        let mut s = State::default();
        let d = &mut s.details;
        d.options.resident.live = true;
        d.options.resident.style = 2;
        let initial = d.options.resident;
        for op in [
            TrayOpen,
            TrayMove(Group::Mode, true),
            TrayGroup(Group::Cooling),
            TrayCancel,
        ] {
            assert!(d.tray_action(op).is_none());
        }
        assert_eq!(d.options.resident, initial);
        assert!(d.tray_draft.is_none());
        for op in [
            TrayOpen,
            TrayGroup(Group::Cooling),
            TrayMove(Group::Gpu, false),
            TrayDefaults,
        ] {
            assert!(d.tray_action(op).is_none());
        }
        assert_eq!(
            d.tray_draft.unwrap().enabled,
            [true, true, true, true, false, false]
        );
        assert_eq!(d.tray_draft.unwrap().order, Group::ALL);
        d.tray_action(TrayMove(Group::Mode, true));
        d.tray_action(TrayGroup(Group::Awake));
        let key = d.tray_action(TraySave).unwrap();
        assert!(d.tray_action(TraySave).is_none());
        assert_eq!(d.options.resident, initial);
        d.options.apply(key);
        let q = d.options.resident;
        assert_eq!(q.order[0], Group::Gpu);
        assert!(q.live && q.enabled[5]);
        assert_eq!(q.style, 2);
    }
}

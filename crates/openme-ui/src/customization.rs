use super::*;
use view::Slot;
use MiniAction::*;
impl App {
    pub(super) async unsafe fn mini_action(&mut self, a: MiniAction) -> Result<()> {
        if self.active != 1 || self.state.page != Page::MiniLayout {
            return Ok(());
        }
        let s = &mut self.state;
        if a == Begin && s.details.mini_edit.is_none() {
            s.details.mini_edit = Some(MiniDraft::new(&s.mini));
            s.focus = Action::Mini(Reset);
            return self.render(1);
        }
        let Some(d) = &mut s.details.mini_edit else {
            return Ok(());
        };
        s.hover = None;
        if d.drag.is_some() {
            return Ok(());
        }
        d.cancel_drag();
        let a = match a {
            Tool(k, 0) => Remove(k),
            Tool(k, n) => Move(k, n),
            a => a,
        };
        if let Library(quick) = a {
            d.quick = quick;
            d.selected = None;
            d.confirming = false;
        } else if let Row(k) = a {
            if matches!(k, Slot::Pool(_)) {
                if let Some(f) = d.place(k) {
                    s.focus = Action::Mini(f);
                } else {
                    s.notice = Some("请先选择要替换的快捷位置");
                }
            } else {
                d.select(k);
            }
        } else if a == Add {
            d.quick = false;
            d.selected = None;
            d.confirming = false;
            s.focus = Action::Mini(Library(false));
        } else if let Some(menu) = d.menu(a) {
            s.menu = Some(menu);
        } else if a == Back {
            d.confirming = false;
            s.focus = Action::Mini(Save);
        } else if a == Cancel {
            s.details.mini_edit = None;
            s.focus = Action::Mini(Begin);
            s.scroll[1] = 0.;
        } else if matches!(a, Save | Confirm) {
            if let Some((layout, replace)) = d.request(&s.mini, a == Confirm) {
                let accepted =
                    submit(&mut self.host, s, Command::SaveMini { layout, replace }).await;
                if accepted {
                    s.details.mini_edit = None;
                    s.scroll[1] = 0.;
                    s.scroll[0] = 0.;
                    shell::fit_mini(self.windows.0[0], s, self.mini_temporary)?;
                }
                s.focus = Action::Mini(if accepted { Begin } else { Save });
            } else if d.confirming {
                // Keep the second, destructive choice away from held Enter and double clicks.
                s.focus = Action::Mini(Back);
            }
        } else if let Some(f) = d.edit(a) {
            s.focus = Action::Mini(f)
        }
        self.render(1)
    }
    pub(super) unsafe fn mini_key(&self, key: VIRTUAL_KEY) -> Option<MiniAction> {
        self.state.details.mini_edit.as_ref()?;
        if key == VK_ESCAPE
            && self
                .state
                .details
                .mini_edit
                .as_ref()
                .is_some_and(|d| d.confirming)
        {
            return Some(Back);
        }
        if key.0 == 0x5a && GetKeyState(VK_CONTROL.0 as i32) < 0 {
            return Some(Undo);
        }
        let Action::Mini(op) = self.state.focus else {
            return None;
        };
        let k = op.slot()?;
        edit_key(k, key)
    }
    pub(super) async unsafe fn mini_mouse(
        &mut self,
        msg: u32,
        x: f32,
        y: f32,
        hit: Option<Action>,
    ) -> Result<bool> {
        let hwnd = self.active_hwnd();
        let animate = self.animations && !self.state.details.options.panel.motion_off();
        let Some(d) = &mut self.state.details.mini_edit else {
            return Ok(false);
        };
        if let Some(from) = d.drag {
            let dest = match hit {
                Some(Action::Mini(Row(k) | Tool(k, _))) => Some(k),
                _ => None,
            };
            if msg == WM_MOUSEMOVE && x == -100. && y == -100. {
                return Ok(true);
            }
            d.sample_drag(x, y, dest);
            if msg == WM_LBUTTONUP {
                let captured = GetCapture() == hwnd;
                let click = captured && !d.moved && dest == Some(from);
                let moved = if captured && d.moved {
                    d.drop_drag(&self.layouts[1], now(), self.probe.hz, animate)
                } else {
                    d.cancel_drag();
                    None
                };
                self.release_capture();
                self.state.hover = None;
                if click {
                    self.invoke(Action::Mini(Row(from))).await?;
                } else {
                    if let Some(a) = moved {
                        self.state.focus = Action::Mini(a);
                    }
                    self.render(1)?;
                }
            } else if msg == WM_MOUSEMOVE {
                if d.moved && matches!(from, Slot::Top(_)) && x > self.layouts[1].body_x && y >= 32.
                {
                    let layout = &self.layouts[1];
                    let step = if y < 60. {
                        -12.
                    } else if y > layout.height - 28. {
                        12.
                    } else {
                        0.
                    };
                    let offset = (layout.scroll + step).clamp(0., layout.max_scroll);
                    if offset != layout.scroll {
                        self.state.scroll[1] = offset;
                        self.state.hover = None;
                        self.render(1)?;
                        return Ok(true);
                    }
                }
                self.state.hover = dest.map(|k| Action::Mini(Row(k)));
            }
            return Ok(true);
        }
        if let (WM_LBUTTONDOWN, Some(Action::Mini(Row(k)))) = (msg, hit) {
            SetCapture(hwnd);
            if GetCapture() != hwnd {
                return Ok(false);
            }
            d.begin_drag(k, x, y, &self.layouts[1]);
            self.dragging = true;
            self.state.focus = Action::Mini(Row(k));
            self.state.keyboard = false;
            self.state.notice = None;
            self.render(1)?;
            return Ok(true);
        }
        Ok(false)
    }
}

fn edit_key(k: Slot, key: VIRTUAL_KEY) -> Option<MiniAction> {
    if matches!(k, Slot::Pool(_)) {
        return None;
    }
    Some(match key {
        VK_DELETE => Remove(k),
        VK_LEFT | VK_UP => Move(k, -1),
        VK_DOWN | VK_RIGHT => Move(k, 1),
        VK_HOME => Move(k, -6),
        VK_END => Move(k, 6),
        _ => return None,
    })
}

#[test]
fn keyboard_moves_and_removes_without_changing_the_confirmed_layout() {
    let s = State::default();
    let mut d = MiniDraft::new(&s.mini);
    let original = s.mini.effective.clone();
    for (key, from, to) in [
        (VK_END, 0, 5),
        (VK_LEFT, 5, 4),
        (VK_HOME, 4, 0),
        (VK_RIGHT, 0, 1),
    ] {
        let op = edit_key(Slot::Quick(from), key).unwrap();
        assert_eq!(d.edit(op), Some(Row(Slot::Quick(to))));
        assert_eq!(d.value.quick[to], original.quick[0]);
    }
    d.edit(edit_key(Slot::Quick(1), VK_DELETE).unwrap());
    assert_eq!(d.value.quick[1], None);
    let k = Slot::Top(original.top[0]);
    for (key, pos) in [(VK_DOWN, 1), (VK_UP, 0), (VK_END, 5), (VK_HOME, 0)] {
        d.edit(edit_key(k, key).unwrap());
        assert_eq!(d.index(k), Some(pos));
    }
    assert_eq!(s.mini.effective, original);
}

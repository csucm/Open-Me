use super::*;

impl App {
    pub(crate) unsafe fn close_ceiling(&mut self, restore: bool) -> bool {
        let Some(pop) = self.state.details.ceiling_edit.take() else {
            return false;
        };
        self.cancel_input();
        self.release_capture();
        if let Some(mut ed) = self.editor.take() {
            ed.restore_focus = restore;
        }
        self.state.editing = false;
        self.state.details.numeric = None;
        self.state.focus = Action::Tuning(EditLimits(pop.index));
        self.state.hover = None;
        true
    }

    // Read synchronously as well as on EN_CHANGE. A button press can arrive
    // before a pending blur, and must never submit the last *valid* value.
    unsafe fn sync_ceiling(&mut self) -> bool {
        let Some(ed) = &self.editor else { return false };
        let d = &mut self.state.details;
        let Some(pop) = &mut d.ceiling_edit else {
            return false;
        };
        let text = ed.raw_text();
        if text == pop.text {
            return false;
        }
        if let Some(range) = d.book.ceiling_range(pop.index) {
            pop.set_text(text, range);
        }
        true
    }

    async unsafe fn confirm_ceiling(&mut self) {
        let d = &self.state.details;
        let Some(p) = &d.ceiling_edit else { return };
        if !p.valid {
            self.state.focus = Action::Field(view::NumericField::Ceiling(p.index));
            self.state.keyboard = true;
            return;
        }
        let snap = self.host.session.snapshot();
        if d.tune_unknown
            || snap.profile != p.profile
            || snap.revision.0 != p.revision
            || snap.book.active != p.active
            || d.book.active != p.active
            || snap.book.ceilings != p.baseline
            || d.book.ceilings != p.baseline
        {
            self.close_ceiling(true);
            if self.state.candidate {
                self.state.details.baseline = None;
                self.state.details.tune_unknown = true;
                self.state.notice = Some("状态已变化，上限未提交，请重新读取");
                return;
            }
            let ok = submit(&mut self.host, &mut self.state, Command::ReadTuning).await;
            self.state.details.tune_unknown = !ok;
            self.state.notice = Some(if ok {
                "状态已变化，已重读，请重新调整"
            } else {
                "上限未提交，重读状态失败"
            });
            return;
        }
        let mut caps = snap.book.ceilings;
        caps[p.index] = p.candidate;
        self.close_ceiling(true);
        if self.manage_tune(TuneEdit::Ceilings(caps)).await {
            self.state.notice = Some("上限已确认 · 应用状态未变");
        }
    }

    pub(crate) async unsafe fn ceiling_press(
        &mut self,
        action: Action,
        pointer: Option<(f32, f32)>,
    ) -> Result<()> {
        self.sync_ceiling();
        if action == Action::Tuning(AcceptLimits)
            && self
                .state
                .details
                .ceiling_edit
                .as_ref()
                .is_some_and(|p| !p.valid)
        {
            self.confirm_ceiling().await;
            return self.render(1);
        }
        if matches!(action, Action::Field(_)) && self.editor.is_some() {
            return Ok(());
        }
        self.end_edit(EditEnd::Cancel, true).await;
        self.state.focus = action;
        match action {
            Action::Field(field) => return self.open_number(field),
            Action::Knob(Knob::Ceiling(_)) => {
                if let Some((x, y)) = pointer {
                    let hwnd = self.active_hwnd();
                    let _ = SetCapture(hwnd);
                    self.dragging = GetCapture() == hwnd;
                    self.set_slider(x, y).await;
                }
            }
            Action::Tuning(DefaultLimit) => {
                let d = &mut self.state.details;
                if let Some(p) = &mut d.ceiling_edit {
                    if let Some(v) = d.book.ceiling_default(p.index) {
                        p.set(v);
                    }
                }
            }
            Action::Tuning(CancelLimits) => {
                self.close_ceiling(true);
            }
            Action::Tuning(AcceptLimits) => self.confirm_ceiling().await,
            _ => (),
        }
        self.render(1)
    }

    async unsafe fn ceiling_key(&mut self, key: u16, shift: bool) -> Result<()> {
        self.state.keyboard = true;
        let vk = VIRTUAL_KEY(key);
        match vk {
            VK_ESCAPE => {
                self.close_ceiling(true);
            }
            VK_F6 => return self.switch().await,
            VK_F8 => {
                self.close_ceiling(true);
                return self.key(key, shift).await;
            }
            _ if self.dragging => return Ok(()),
            VK_TAB => {
                self.sync_ceiling();
                self.end_edit(EditEnd::Cancel, true).await;
                let actions = &self.layouts[1].actions;
                let count = actions.len();
                if let Some(i) = actions.iter().position(|v| v.0 == self.state.focus) {
                    self.state.focus = actions[(i + if shift { count - 1 } else { 1 }) % count].0;
                }
            }
            VK_RETURN if self.editor.is_some() => {
                self.sync_ceiling();
                if self
                    .state
                    .details
                    .ceiling_edit
                    .as_ref()
                    .is_some_and(|p| p.valid)
                {
                    self.end_edit(EditEnd::Cancel, true).await;
                }
            }
            VK_RETURN | VK_SPACE => return self.ceiling_press(self.state.focus, None).await,
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END => {
                let action = match self.state.focus {
                    Action::Field(field) => field.control(),
                    a @ Action::Knob(Knob::Ceiling(_)) => a,
                    _ => return Ok(()),
                };
                self.adjust_value(action, vk).await;
            }
            _ => return Ok(()),
        }
        self.render(1)
    }

    // The popover owns input until dismissal. Only system events fall through.
    pub(crate) async unsafe fn route_ceiling(&mut self, event: &Event) -> Result<bool> {
        match *event {
            Event::NumericChanged(..) => {
                if self.sync_ceiling() {
                    self.render(1)?;
                }
            }
            Event::NumericBlur(h, _) => {
                if GetFocus() != h {
                    self.sync_ceiling();
                    self.end_edit(EditEnd::Cancel, false).await;
                    self.render(1)?;
                }
            }
            Event::Edit(key, shift, _) | Event::Key(key, shift) => {
                self.ceiling_key(key, shift).await?
            }
            Event::Wheel(_) => (),
            Event::Mouse(msg, x, y) => {
                if self.dragging {
                    if GetCapture() != self.active_hwnd() {
                        self.end_drag().await;
                    } else if (msg == WM_MOUSEMOVE && (x, y) != (-100., -100.))
                        || msg == WM_LBUTTONUP
                    {
                        let changed = self.set_slider(x, y).await;
                        if msg == WM_LBUTTONUP {
                            self.end_drag().await;
                        }
                        if changed {
                            self.render(1)?;
                        }
                    }
                    return Ok(true);
                }
                let layout = &self.layouts[1];
                let hit = layout.hit(x, y);
                if msg == WM_LBUTTONDOWN {
                    self.state.keyboard = false;
                    if !layout.ceiling_box.is_some_and(|r| r.contains(x, y)) {
                        self.close_ceiling(true);
                        self.render(1)?;
                    } else if let Some(a) = hit {
                        self.ceiling_press(a, Some((x, y))).await?;
                    }
                } else if msg == WM_MOUSEMOVE && self.state.hover != hit {
                    self.state.hover = hit;
                    self.render(1)?;
                }
            }
            Event::Dismiss | Event::LostFocus => {
                self.close_ceiling(!matches!(event, Event::LostFocus));
                self.render(1)?;
                return Ok(matches!(event, Event::Dismiss));
            }
            Event::Close => {
                self.close_ceiling(false);
                return Ok(false);
            }
            Event::CaptureLost => self.end_drag().await,
            _ => return Ok(false),
        }
        Ok(true)
    }
}

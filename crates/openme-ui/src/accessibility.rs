//! Only this side of the queue may touch App, the session or native focus.
use super::*;
use uia::{Op, Target as Control};

pub(super) fn snapshot(hwnd: HWND, focused: bool) -> Option<uia::Publication> {
    APP.with(|cell| {
        let guard = cell.try_borrow().ok()?;
        let a = guard.as_ref()?;
        let i = a.active;
        (a.active_hwnd() == hwnd && a.accessible()).then(|| {
            uia::snapshot(
                &a.layouts[i],
                &a.state,
                a.access_lease(),
                a.sizes[i].2,
                focused,
            )
        })
    })
}
impl App {
    fn access_lease(&self) -> (u64, u64) {
        let key = self.host.session.lease();
        (key.generation.0, key.serial)
    }
    fn accessible(&self) -> bool {
        self.motion.is_none()
            && self.exit.is_none()
            && *self.host.session.phase() == Phase::Active
            && self.sizes[self.active].2 != 0
    }
    pub(super) unsafe fn publish_accessibility(&self) {
        self.publish_view(false);
    }
    pub(super) unsafe fn publish_view(&self, visual_only: bool) {
        let i = self.active;
        let hwnd = self.active_hwnd();
        if !self.accessible() {
            uia::hide(hwnd);
            return;
        }
        uia::publish(
            hwnd,
            self.sizes[i].2,
            &self.layouts[i],
            &self.state,
            self.access_lease(),
            visual_only,
        );
    }
    pub(super) async unsafe fn accessible_action(&mut self, hwnd: HWND) -> Result<()> {
        let i = self.active;
        let Some((target, op)) =
            uia::take(hwnd, self.access_lease(), &self.layouts[i], &self.state)
        else {
            return Ok(());
        };
        if self.motion.is_some()
            || self.dragging
            || self.state.board.drag.is_some()
            || self.exit.is_some()
            || *self.host.session.phase() != Phase::Active
            || shell::lifecycle_pending(hwnd)
        {
            return Ok(());
        }
        let Some(target) = target else {
            // A root focus request must not displace the native EDIT or its IME.
            if self.editor.is_none() && !self.state.editing && matches!(op, Op::Focus) {
                let _ = SetFocus(hwnd);
            }
            return Ok(());
        };
        self.state.keyboard = true;
        self.state.hover = None;
        if target==Control::UpdateNotes{
            if let (Some(d),Op::Set(y))=(&mut self.state.update_dialog,op){
                d.scroll=(y as f32).clamp(0.,self.layouts[i].update_scroll.max);
                return self.render(i);
            }
            return Ok(())
        }
        if let Control::Row(owner, index) = target {
            let Some(menu) = self.state.menu.as_mut().filter(|m| {
                m.owner == owner && (m.enabled(index) || m.rate_pages().contains(&index))
            }) else {
                return Ok(());
            };
            menu.cursor = Some(index);
            if matches!(op, Op::Invoke) {
                return self.choose(Some(index)).await;
            }
            let _ = SetFocus(hwnd);
            return self.render(i);
        }
        let Control::Action(a) = target else {
            return Ok(());
        };
        if a == Action::TurboMenu && self.state.menu.as_ref().is_some_and(|m| m.owner == a) {
            if matches!(op, Op::Invoke) {
                return self.choose(None).await;
            }
            if let Some(m) = self.state.menu.as_mut() {
                m.cursor = None;
            }
            let _ = SetFocus(hwnd);
            return self.render(i);
        }
        if matches!(op, Op::Invoke) {
            if self.state.details.ceiling_edit.is_some() {
                return self.ceiling_press(a, None).await;
            }
            return self.invoke(a).await;
        }
        self.end_edit(EditEnd::Cancel, true).await;
        self.state.focus = a;
        let _ = SetFocus(hwnd);
        if let Op::Set(value) = op {
            match a {
                Action::Pick(p) => {
                    if let Some(rgb) = self
                        .state
                        .details
                        .picker
                        .as_mut()
                        .and_then(|picker| picker.set_scalar(p, value))
                    {
                        self.commit_rgb(rgb).await;
                    }
                }
                _ => {
                    self.set_value(value).await;
                }
            }
        }
        self.render(i)
    }
}

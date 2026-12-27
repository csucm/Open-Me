//! Windows owns restored bounds in workspace coordinates. Animation offsets
//! use screen coordinates and must never become restored bounds.
use super::*;

unsafe fn placement(hwnd: HWND) -> Option<WINDOWPLACEMENT> {
    let mut p = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    GetWindowPlacement(hwnd, &mut p).ok()?;
    Some(p)
}

#[derive(Default)]
pub(super) struct FullPlacement {
    saved: Option<WINDOWPLACEMENT>,
}

impl FullPlacement {
    fn leave(&mut self, source: usize, read: impl FnOnce() -> Option<WINDOWPLACEMENT>) {
        if source == 1 {
            self.saved = read().filter(|p| p.showCmd == SW_SHOWMAXIMIZED.0 as u32);
        }
    }

    // A hidden maximized window may be reported as normal during reveal.
    // Even a final zero offset would move it to the maximized screen origin.
    fn allows_motion(&self, index: usize, zoomed: bool) -> bool {
        !zoomed && !(index == 1 && self.saved.is_some())
    }

    fn return_to_full(&mut self, current: Option<WINDOWPLACEMENT>) -> Option<WINDOWPLACEMENT> {
        let saved = self.saved.take()?;
        // Repair only a changed show state or restored rectangle.
        if current.is_some_and(|p| {
            p.showCmd == saved.showCmd && p.rcNormalPosition == saved.rcNormalPosition
        }) {
            return None;
        }
        Some(saved)
    }
}

impl Windows {
    pub unsafe fn begin_switch(&mut self, source: usize) {
        // rcNormalPosition includes the pre-maximize rectangle for both
        // caption actions and native Windows shortcuts.
        self.1.leave(source, || placement(self.0[1]));
    }

    pub unsafe fn prepare_reveal(&mut self, index: usize) {
        let hwnd = self.0[index];
        if index == 1 && self.1.saved.is_some() {
            if let Some(saved) = self.1.return_to_full(placement(hwnd)) {
                if SetWindowPlacement(hwnd, &saved).is_err() {
                    // A placement failure must not terminate the panel session.
                    eprintln!("Panel placement could not be restored");
                    let _ = ShowWindow(hwnd, SW_SHOWMAXIMIZED);
                }
            }
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
    }

    pub(crate) unsafe fn show_transition(&self, index: usize) {
        let hwnd = self.0[index];
        // SW_SHOWNOACTIVATE may normalize a maximized window.
        let _ = ShowWindow(
            hwnd,
            if index == 1 {
                SW_SHOWNA
            } else {
                SW_SHOWNOACTIVATE
            },
        );
        attribute(hwnd, DWMWA_CLOAK, 0);
    }

    pub(crate) unsafe fn transition_bounds(&self) -> Result<[RECT; 2]> {
        let mut bounds = [RECT::default(); 2];
        for (hwnd, rect) in self.0.into_iter().zip(bounds.iter_mut()) {
            GetWindowRect(hwnd, rect)?;
        }
        Ok(bounds)
    }

    pub(crate) unsafe fn move_transition(
        &self,
        index: usize,
        home: RECT,
        dx: i32,
        dy: i32,
    ) -> Result<()> {
        let hwnd = self.0[index];
        if !self.1.allows_motion(index, IsZoomed(hwnd).as_bool()) {
            return Ok(());
        }
        SetWindowPos(
            hwnd,
            None,
            home.left + dx,
            home.top + dy,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn full() -> WINDOWPLACEMENT {
        WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            showCmd: SW_SHOWMAXIMIZED.0 as u32,
            rcNormalPosition: RECT {
                left: -1630,
                top: 120,
                right: -410,
                bottom: 890,
            },
            ..Default::default()
        }
    }

    #[test]
    fn q59_maximized_round_trip_keeps_pre_maximize_workspace_bounds() {
        let mut state = FullPlacement::default();
        let original = full();
        state.leave(1, || Some(original));
        let mut lost = original;
        lost.showCmd = SW_SHOWNORMAL.0 as u32;
        lost.rcNormalPosition = RECT {
            left: -8,
            top: -8,
            right: 1928,
            bottom: 1088,
        };
        state.leave(0, || panic!("Mini must not overwrite the Full placement"));
        let fix = state.return_to_full(Some(lost)).unwrap();
        assert_eq!(fix.showCmd, SW_SHOWMAXIMIZED.0 as u32);
        assert_eq!(fix.rcNormalPosition, original.rcNormalPosition);
        assert!(state.return_to_full(Some(lost)).is_none());
    }

    #[test]
    fn q59_normalized_hidden_full_cannot_inherit_animation_origin() {
        let mut state = FullPlacement::default();
        assert!(state.allows_motion(1, false));
        assert!(!state.allows_motion(1, true));
        state.leave(1, || Some(full()));
        assert!(state.allows_motion(0, false));
        assert!(!state.allows_motion(1, false));
        let mut moved = full();
        moved.rcNormalPosition.left = 0;
        assert_eq!(
            state.return_to_full(Some(moved)).unwrap().rcNormalPosition,
            full().rcNormalPosition
        );
        assert!(state.allows_motion(1, false));
    }

    #[test]
    fn q59_reversal_and_normal_windows_do_not_reapply_stale_bounds() {
        let mut state = FullPlacement::default();
        let mut p = full();
        state.leave(1, || Some(p));
        assert!(state.return_to_full(Some(p)).is_none());
        p.showCmd = SW_SHOWNORMAL.0 as u32;
        state.leave(1, || Some(p));
        assert!(state.return_to_full(None).is_none());
        state.leave(1, || None);
        assert!(state.return_to_full(None).is_none());
    }
}

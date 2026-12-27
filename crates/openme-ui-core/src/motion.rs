use crate::{now, shell};
use windows::{
    core::Result,
    Win32::{
        Foundation::*,
        UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
    },
};
fn unlayered(style: i32) -> Option<i32> {
    let mask = WS_EX_LAYERED.0 as i32;
    (style & mask != 0).then_some(style & !mask)
}
#[test]
fn finish_only_clears_existing_layered_bit() {
    let other = (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 as i32;
    let layered = WS_EX_LAYERED.0 as i32;
    assert_eq!(unlayered(0), None);
    assert_eq!(unlayered(other), None);
    assert_eq!(unlayered(layered), Some(0));
    assert_eq!(unlayered(other | layered), Some(other));
}
pub struct Motion {
    pub progress: f32,
    pub to_full: bool,
    pub last: i64,
    home: [RECT; 2],
    delta: (f32, f32),
    previous: [Option<Frame>; 2],
}
fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
#[derive(Clone, Copy, PartialEq, Debug)]
struct Frame {
    offset: (i32, i32),
    alpha: u8,
}
fn frames(progress: f32, delta: (f32, f32)) -> [Frame; 2] {
    let p = 1. - progress;
    let values = [smooth((p - 0.36) / 0.64), 1. - smooth(p / 0.67)];
    std::array::from_fn(|i| {
        let value = values[i];
        let f = if i == 0 { value - 1. } else { 1. - value };
        Frame {
            offset: ((delta.0 * f).round() as i32, (delta.1 * f).round() as i32),
            alpha: (value * 255.).round() as u8,
        }
    })
}

#[test]
fn transition_plateaus_and_reversals_use_the_same_frames() {
    let delta = (13., -7.);
    let mini = frames(0., delta);
    let full = frames(1., delta);
    assert_eq!(
        mini[0],
        Frame {
            offset: (0, 0),
            alpha: 255
        }
    );
    assert_eq!(full[1], mini[0]);
    assert_eq!(mini[1].alpha, 0);
    assert_eq!(full[0].alpha, 0);
    assert_eq!(frames(0.8, delta)[0], full[0]);
    assert_eq!(frames(0.2, delta)[1], mini[1]);
    for i in 0..100 {
        let a = frames(i as f32 / 100., delta);
        let b = frames((i + 1) as f32 / 100., delta);
        assert!(a[0].alpha >= b[0].alpha && a[1].alpha <= b[1].alpha);
    }
}

unsafe fn alpha(h: HWND, value: u8) -> Result<()> {
    let style = GetWindowLongW(h, GWL_EXSTYLE);
    if style & WS_EX_LAYERED.0 as i32 == 0 {
        SetWindowLongW(h, GWL_EXSTYLE, style | WS_EX_LAYERED.0 as i32);
    }
    SetLayeredWindowAttributes(h, COLORREF(0), value, LWA_ALPHA)
}
impl Motion {
    pub unsafe fn new(windows: &shell::Windows, source: usize) -> Result<Self> {
        let home = windows.transition_bounds()?;
        let [a, b] = home;
        let x = (a.left + a.right - b.left - b.right) as f32 / 2.;
        let y = (a.top + a.bottom - b.top - b.bottom) as f32 / 2.;
        let scale =
            (16. * GetDpiForWindow(windows.0[source]) as f32 / 96. / x.hypot(y).max(1.)).min(1.);
        Ok(Self {
            progress: source as f32,
            to_full: source == 0,
            last: now(),
            home,
            delta: (x * scale, y * scale),
            previous: [None; 2],
        })
    }
    pub unsafe fn show(&self, windows: &shell::Windows, target: usize) {
        windows.show_transition(target);
    }
    pub unsafe fn apply(&mut self, windows: &shell::Windows) -> Result<usize> {
        let current = frames(self.progress, self.delta);
        let dominant = usize::from(current[1].alpha > current[0].alpha);
        shell::allow(windows.0[dominant]);
        for (i, frame) in current.into_iter().enumerate() {
            // The outgoing window spends the last third of the transition at
            // alpha zero. Don't invalidate its HWND or DWM surface on every tick.
            let prev = self.previous[i];
            if prev.map(|v| v.offset) != Some(frame.offset) {
                windows.move_transition(i, self.home[i], frame.offset.0, frame.offset.1)?;
            }
            if prev.map(|v| v.alpha) != Some(frame.alpha) {
                alpha(windows.0[i], frame.alpha)?;
            }
            self.previous[i] = Some(frame);
        }
        Ok(dominant)
    }
    pub unsafe fn finish(self, windows: &shell::Windows, dest: usize) {
        let old = 1 - dest;
        let target = windows.0[dest];
        shell::allow(target);
        let _ = windows.move_transition(dest, self.home[dest], 0, 0);
        // Changing the redirection style on a visible Mica window can discard
        // its committed frame. Keep it opaque until it is the hidden source.
        if let Some(style) = unlayered(GetWindowLongW(target, GWL_EXSTYLE)) {
            if SetLayeredWindowAttributes(target, COLORREF(0), 255, LWA_ALPHA).is_err() {
                SetWindowLongW(target, GWL_EXSTYLE, style);
            }
        }
        if IsWindowVisible(target).as_bool() && !IsIconic(target).as_bool() {
            let _ = SetForegroundWindow(target);
        }
        let _ = ShowWindow(windows.0[old], SW_HIDE);
        let _ = windows.move_transition(old, self.home[old], 0, 0);
        if let Some(style) = unlayered(GetWindowLongW(windows.0[old], GWL_EXSTYLE)) {
            SetWindowLongW(windows.0[old], GWL_EXSTYLE, style);
        }
    }
}

//! Mini uses the visible frame and the work area, both in desktop pixels.
//! Only a completed user move may produce a preference for the resident.
use super::*;
use openme_model::service::{DisplayName, MiniPosition, PanelPrefs};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Placement {
    Corner,
    Current,
    Saved(MiniPosition),
}

impl Placement {
    fn requested(panel: &PanelPrefs, temporary: bool) -> Self {
        if temporary {
            Self::Current
        } else if panel.remember_mini_position {
            panel.mini_position.map_or(Self::Corner, Self::Saved)
        } else {
            Self::Corner
        }
    }
}

#[derive(Clone, Copy)]
struct Screen {
    work: RECT,
    device: Option<DisplayName>,
    primary: bool,
}

unsafe fn screen(handle: HMONITOR) -> Result<Screen> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    GetMonitorInfoW(handle, std::ptr::addr_of_mut!(info).cast()).ok()?;
    let n = info
        .szDevice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szDevice.len());
    Ok(Screen {
        work: info.monitorInfo.rcWork,
        device: String::from_utf16(&info.szDevice[..n])
            .ok()
            .and_then(|s| s.try_into().ok()),
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
    })
}

unsafe extern "system" fn collect(handle: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    if let Ok(display) = screen(handle) {
        (*(data.0 as *mut Vec<Screen>)).push(display);
    }
    BOOL(1)
}

fn target(current: Screen, screens: &[Screen], requested: Placement) -> (Screen, Placement) {
    let all = || std::iter::once(current).chain(screens.iter().copied());
    match requested {
        Placement::Current => return (current, requested),
        Placement::Saved(pos) => {
            if let Some(found) = all().find(|s| s.device == Some(pos.device)) {
                return (found, requested);
            }
        }
        Placement::Corner => {}
    }
    // A disconnected display is a temporary fallback, never a new saved position.
    (
        all().find(|s| s.primary).unwrap_or(current),
        Placement::Corner,
    )
}

unsafe fn resolve(hwnd: HWND, requested: Placement) -> Result<(Screen, Placement)> {
    let current = screen(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST))?;
    let mut screens = Vec::<Screen>::new();
    if match requested {
        Placement::Current => false,
        Placement::Corner => !current.primary,
        Placement::Saved(pos) => current.device != Some(pos.device),
    } {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(std::ptr::addr_of_mut!(screens) as isize),
        );
    }
    Ok(target(current, &screens, requested))
}

struct Axis {
    start: i32,
    span: i32,
}
impl Axis {
    fn new(start: i32, end: i32, size: i32, inset: i32) -> Self {
        let span = (end - start - size).max(0);
        let inset = inset.min(span / 2);
        Self {
            start: start + inset,
            span: span - 2 * inset,
        }
    }
    fn fraction(&self, point: i32) -> u16 {
        if self.span == 0 {
            return 0;
        }
        let offset = (point - self.start).clamp(0, self.span);
        ((i64::from(offset) * i64::from(MiniPosition::SCALE) + i64::from(self.span / 2))
            / i64::from(self.span)) as u16
    }
    fn point(&self, fraction: u16) -> i32 {
        let scale = i64::from(MiniPosition::SCALE);
        self.start + ((i64::from(self.span) * i64::from(fraction) + scale / 2) / scale) as i32
    }
}

unsafe fn bounds(hwnd: HWND) -> Result<(RECT, RECT)> {
    let mut outer = RECT::default();
    GetWindowRect(hwnd, &mut outer)?;
    let mut visible = RECT::default();
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS,
        (&mut visible as *mut RECT).cast(),
        size_of::<RECT>() as u32,
    )
    .is_err()
        || visible.right <= visible.left
        || visible.bottom <= visible.top
        || visible.left < outer.left
        || visible.top < outer.top
        || visible.right > outer.right
        || visible.bottom > outer.bottom
    {
        // DWM can still report a previous frame while the window is cloaked.
        visible = outer;
    }
    Ok((outer, visible))
}

fn axes(work: RECT, visible: RECT, dpi: u32) -> (Axis, Axis) {
    let inset = (2 * dpi).div_ceil(96) as i32;
    (
        Axis::new(work.left, work.right, visible.right - visible.left, inset),
        Axis::new(work.top, work.bottom, visible.bottom - visible.top, inset),
    )
}

unsafe fn fit(hwnd: HWND, height: f32, requested: Placement) -> Result<()> {
    let (display, placement) = resolve(hwnd, requested)?;
    let work = display.work;
    // The first move to another display can synchronously deliver WM_DPICHANGED.
    // Re-read the actual DPI and frame once after it, without persisting that move.
    for _ in 0..2 {
        let dpi = GetDpiForWindow(hwnd);
        let scale = dpi as f32 / 96.;
        let width = ((400. * scale).round() as i32 - 2 * frame(dpi))
            .min(work.right - work.left - 40)
            .max(1);
        let h = ((height * scale).ceil() as i32)
            .min(work.bottom - work.top - 40)
            .max(1);
        let (outer, visible) = bounds(hwnd)?;
        let dx = visible.left - outer.left;
        let dy = visible.top - outer.top;
        let mut resized = visible;
        resized.right += width - (outer.right - outer.left);
        resized.bottom += h - (outer.bottom - outer.top);
        let (x, y) = axes(work, resized, dpi);
        let (left, top) = match placement {
            Placement::Corner => (x.start + x.span, y.start + y.span),
            Placement::Current => (
                visible.left.clamp(x.start, x.start + x.span),
                visible.top.clamp(y.start, y.start + y.span),
            ),
            Placement::Saved(pos) => (x.point(pos.x), y.point(pos.y)),
        };
        if left == visible.left && top == visible.top && resized == visible {
            break;
        }
        SetWindowPos(
            hwnd,
            None,
            left - dx,
            top - dy,
            width,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )?;
    }
    Ok(())
}

pub(super) unsafe fn initial(hwnd: HWND) -> Result<()> {
    fit(hwnd, MINI.1, Placement::Corner)
}

pub unsafe fn fit_mini(hwnd: HWND, state: &crate::view::State, temporary: bool) -> Result<()> {
    fit(
        hwnd,
        state.content_height(),
        Placement::requested(&state.details.options.panel, temporary),
    )
}

pub unsafe fn mini_position(hwnd: HWND) -> Result<Option<MiniPosition>> {
    let display = screen(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST))?;
    let (_, visible) = bounds(hwnd)?;
    let (x, y) = axes(display.work, visible, GetDpiForWindow(hwnd));
    Ok(display.device.map(|device| MiniPosition {
        device,
        x: x.fraction(visible.left),
        y: y.fraction(visible.top),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_position_round_trips_negative_desktop_pixels_and_clamps() {
        let x = Axis::new(-2560, 0, 510, 3);
        for px in -2557..=-513 {
            assert_eq!(x.point(x.fraction(px)), px);
        }
        assert_eq!(x.fraction(-4000), 0);
        assert_eq!(x.fraction(100), MiniPosition::SCALE);
        let narrow = Axis::new(-50, 50, 150, 2);
        assert_eq!(narrow.fraction(10), 0);
        assert_eq!(narrow.point(10000), -50);
        let wide = Axis::new(40, 1960, 400, 2);
        assert_eq!(wide.point(5000), 800);
        assert_eq!(wide.point(10000), 1558);
    }

    #[test]
    fn scaling_and_taskbar_changes_use_remaining_space_after_resize() {
        let work = RECT {
            left: -1920,
            top: 40,
            right: 0,
            bottom: 1080,
        };
        let visible = RECT {
            right: 400,
            bottom: 500,
            ..Default::default()
        };
        let (x, y) = axes(work, visible, 96);
        let saved = (x.fraction(-1160), y.fraction(578));
        assert_eq!(saved, (5000, 10000));
        let (x, y) = axes(
            RECT {
                left: -2560,
                top: 0,
                right: 0,
                bottom: 1380,
            },
            RECT {
                right: 600,
                bottom: 780,
                ..Default::default()
            },
            144,
        );
        assert_eq!((x.point(saved.0), y.point(saved.1)), (-1580, 597));
    }

    #[test]
    fn disconnect_and_disable_keep_the_saved_display_for_reopening() {
        let primary = Screen {
            work: RECT::default(),
            device: Some(String::from(r"\\.\DISPLAY1").try_into().unwrap()),
            primary: true,
        };
        let second = Screen {
            device: Some(String::from(r"\\.\DISPLAY2").try_into().unwrap()),
            primary: false,
            ..primary
        };
        let pos = MiniPosition {
            device: second.device.unwrap(),
            x: 7000,
            y: 5000,
        };
        let mut panel = PanelPrefs {
            mini_position: Some(pos),
            ..Default::default()
        };
        assert_eq!(Placement::requested(&panel, true), Placement::Current);
        assert_eq!(Placement::requested(&panel, false), Placement::Corner);
        assert!(target(second, &[primary], Placement::Corner).0.primary);
        panel.remember_mini_position = true;
        let saved = Placement::requested(&panel, false);
        assert_eq!(target(primary, &[], saved).1, Placement::Corner);
        let (screen, placement) = target(primary, &[second], saved);
        assert_eq!(screen.device, second.device);
        assert_eq!(placement, Placement::Saved(pos));
        assert_eq!(panel.mini_position, Some(pos));
    }
}

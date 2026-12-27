//! Render a premultiplied surface once per notification, then animate only its opacity.
use super::*;
#[path = "osd/art.rs"]
mod art;
pub use art::Message;
use art::{Artwork, Style};
use windows::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            HiDpi::*,
            WindowsAndMessaging::*,
        },
    },
};
struct Surface {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    size: SIZE,
    point: POINT,
    started: Instant,
    enter: u128,
    leave: u128,
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp);
            let _ = DeleteDC(self.dc);
        }
    }
}

fn opacity(ms: u128, enter: u128, leave: u128) -> Option<u8> {
    let exit = enter + 1600;
    if ms >= exit + leave {
        return None;
    }
    let f = if ms < enter {
        1. - (1. - ms as f64 / enter as f64).powi(3)
    } else if ms >= exit {
        1. - ((ms - exit) as f64 / leave as f64).powi(2)
    } else {
        1.
    };
    Some((f * 255.).round_ties_even() as u8)
}
fn origin(work: RECT, size: SIZE, p: usize, dpi: f64) -> POINT {
    let width = work.right - work.left;
    let height = work.bottom - work.top;
    POINT {
        x: if p == 0 {
            (work.left + width * 8 / 100).min(work.right - size.cx)
        } else {
            work.left + (width - size.cx) / 2
        },
        y: match p {
            0 => (work.top + height * 12 / 100).min(work.bottom - size.cy),
            1 => work
                .top
                .max(work.bottom - size.cy - (24. * dpi).round_ties_even() as i32),
            _ => work.top + (height - size.cy) / 2,
        },
    }
}
struct Font(HFONT);
impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.0);
        }
    }
}
impl Surface {
    unsafe fn draw(p: ResidentPrefs, message: &Message) -> Result<Self> {
        let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as _,
            ..Default::default()
        };
        GetMonitorInfoW(monitor, &mut info).ok()?;
        let (mut dpi, mut dy) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy);
        let mut contrast = HIGHCONTRASTW {
            cbSize: std::mem::size_of::<HIGHCONTRASTW>() as _,
            ..Default::default()
        };
        let _ = SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            Some(std::ptr::addr_of_mut!(contrast).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        let hc = contrast.dwFlags.contains(HCF_HIGHCONTRASTON);
        let mut effects = BOOL(0);
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(std::ptr::addr_of_mut!(effects).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );

        let dpi = dpi.clamp(96, 576) as f64 / 96.;
        let scale = dpi * [0.8, 1., 1.2, 1.4][p.size];
        let px = |n: f64| (n * scale).round_ties_even().max(1.) as i32;
        let style = [Style::Cinema, Style::Fade, Style::Pill][p.style];
        let font = Font(CreateFontW(
            -px([21., 20., 19.][p.style]),
            0,
            0,
            0,
            700,
            0,
            0,
            0,
            1,
            0,
            0,
            ANTIALIASED_QUALITY.0 as u32,
            0,
            w!("Segoe UI"),
        ));
        if font.0.is_invalid() {
            return Err("OSD font".into());
        }
        let mut text: Vec<_> = message.text.encode_utf16().collect();
        let mut measured = RECT::default();
        let measure_dc = CreateCompatibleDC(None);
        if measure_dc.is_invalid() {
            return Err("OSD measurement DC".into());
        }
        let prior = SelectObject(measure_dc, font.0);
        let height = DrawTextW(
            measure_dc,
            &mut text,
            &mut measured,
            DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
        );
        let _ = SelectObject(measure_dc, prior);
        let _ = DeleteDC(measure_dc);
        if height == 0 {
            return Err("OSD measurement".into());
        }
        let padding = px(if style == Style::Fade { 14. } else { 10. });
        let badge = px(24.);
        let adornment = if message.steps.is_some() {
            px(68.)
        } else if message.dot.is_some() {
            px(20.)
        } else {
            0
        };
        let area = info.rcWork;
        let size = SIZE {
            cx: (measured.right + 3 * padding + badge + adornment).min(area.right - area.left),
            cy: px(42.)
                .max(measured.bottom + px(14.))
                .min(area.bottom - area.top),
        };
        if size.cx <= 0 || size.cy <= 0 {
            return Err("empty work area".into());
        }
        let point = origin(area, size, p.position, dpi);
        let animate = !hc && effects.as_bool();
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as _,
                biWidth: size.cx,
                biHeight: -size.cy,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut ptr = std::ptr::null_mut();
        let bmp = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut ptr, None, 0)?;
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            let _ = DeleteObject(bmp);
            return Err("OSD memory DC".into());
        }
        let old = SelectObject(dc, bmp);
        let surface = Self {
            dc,
            bmp,
            old,
            point,
            size,
            started: Instant::now(),
            enter: if animate { 180 } else { 0 },
            leave: if animate { 150 } else { 0 },
        };
        if old.is_invalid() || ptr.is_null() {
            return Err("OSD bitmap".into());
        }
        let pixels = size.cx as usize * size.cy as usize;
        std::ptr::write_bytes(ptr.cast::<u32>(), 0, pixels);

        let prior = SelectObject(dc, font.0);
        let _ = SetTextColor(dc, COLORREF(0xffffff));
        let _ = SetBkMode(dc, TRANSPARENT);
        let rect = RECT {
            left: 2 * padding + badge,
            top: 0,
            right: size.cx - padding - adornment,
            bottom: size.cy,
        };
        let mut bounds = rect;
        DrawTextW(
            dc,
            &mut text,
            &mut bounds,
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        let _ = SelectObject(dc, prior);
        if !GdiFlush().as_bool() {
            return Err("OSD text rendering".into());
        }
        let buf = std::slice::from_raw_parts_mut(ptr.cast::<u32>(), pixels);
        Artwork {
            size,
            text: rect,
            padding,
            badge,
            style,
            contrast: hc,
        }
        .compose(buf, message);
        Ok(surface)
    }
}
pub struct Overlay {
    h: HWND,
    surface: Option<Surface>,
}
impl Overlay {
    pub unsafe fn new(tag: &str) -> Result<Self> {
        let h = tray::window(
            &format!("OpenMe.Isolated.ResidentOsd.{tag}"),
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            Some(window_proc),
        )?;
        Ok(Self { h, surface: None })
    }
    pub fn handle(&self) -> HWND {
        self.h
    }
    pub unsafe fn hide(&mut self) {
        let _ = KillTimer(self.h, 1);
        let _ = ShowWindow(self.h, SW_HIDE);
        self.surface = None;
    }
    pub unsafe fn show(&mut self, p: ResidentPrefs, message: &Message) -> Result<()> {
        let mut surface = Surface::draw(p, message)?;
        surface.started = Instant::now();

        if self.surface.is_some() {
            surface.enter = 0;
        }
        self.surface = Some(surface);
        self.tick();
        if self.surface.is_some() {
            let _ = ShowWindow(self.h, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }
    pub unsafe fn tick(&mut self) {
        let Some(s) = &self.surface else { return };
        let elapsed = s.started.elapsed().as_millis();
        let Some(a) = opacity(elapsed, s.enter, s.leave) else {
            self.hide();
            return;
        };
        let wait = if (s.enter..s.enter + 1600).contains(&elapsed) {
            (s.enter + 1600 - elapsed).max(16) as u32
        } else {
            16
        };
        let blend = BLENDFUNCTION {
            BlendOp: 0,
            BlendFlags: 0,
            SourceConstantAlpha: a,
            AlphaFormat: 1,
        };
        if SetTimer(self.h, 1, wait, None) == 0
            || UpdateLayeredWindow(
                self.h,
                None,
                Some(&s.point),
                Some(&s.size),
                s.dc,
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .is_err()
        {
            self.hide();
        }
    }
}
unsafe extern "system" fn window_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_CLOSE {
        return LRESULT(0);
    }
    DefWindowProcW(h, m, w, l)
}
impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            self.hide();
            let _ = DestroyWindow(self.h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn placement_alpha_and_three_surfaces() {
        let area = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1040,
        };
        let size = SIZE { cx: 174, cy: 42 };
        assert_eq!(origin(area, size, 0, 1.).x, -1767);
        assert_eq!(origin(area, size, 1, 1.5).y, 962);
        assert_eq!(origin(area, size, 2, 1.).y, 499);
        assert_eq!(opacity(0, 0, 0), Some(255));
        assert_eq!(opacity(1600, 0, 0), None);
        assert_eq!(opacity(90, 180, 150), Some(223));
        assert_eq!(opacity(1779, 180, 150), Some(255));
        assert_eq!(opacity(1930, 180, 150), None);
        let draw = |style, contrast| {
            let a = Artwork {
                size,
                text: RECT {
                    left: 44,
                    top: 0,
                    right: 144,
                    bottom: 42,
                },
                padding: 10,
                badge: 24,
                style,
                contrast,
            };
            let mut px = vec![0; 174 * 42];
            a.compose(&mut px, &Message::feature("caps_lock", true));
            px
        };
        let cinema = draw(Style::Cinema, false);
        let fade = draw(Style::Fade, false);
        let pill = draw(Style::Pill, false);
        assert_eq!(cinema[174 * 21 + 80] >> 24, 156);
        assert!(fade[174 * 21 + 55] >> 24 > fade[174 * 21 + 125] >> 24);
        assert_eq!(pill[0], 0);
        assert_ne!(pill[174 * 10 + 80], pill[174 * 30 + 80]);
        assert_eq!(draw(Style::Cinema, true)[174 * 21 + 80], 0xff000000);
        for v in cinema.into_iter().chain(fade).chain(pill) {
            for c in [0, 8, 16] {
                assert!((v >> c) & 255 <= v >> 24);
            }
        }
    }
}

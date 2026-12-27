use crate::{
    shell::{enqueue, Event},
    view::{Box2, Palette},
};
use std::cell::Cell;
use windows::{
    core::{w, Result, HSTRING},
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{
            Controls::{EM_SETLIMITTEXT, EM_SETMARGINS, EM_SETSEL},
            HiDpi::*,
            Input::{Ime::*, KeyboardAndMouse::*},
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
};
thread_local! {
 static GENERATION:Cell<u64>=const{Cell::new(0)};
 static OWNER:Cell<HWND>=Cell::new(HWND::default());
 static COLOR:Cell<(u32,u32,HBRUSH)>=Cell::new((0,0,HBRUSH::default()));
 static COMPOSING:Cell<bool>=const{Cell::new(false)};
 // USER32 may reset the IME context before the queued frame/deactivation event runs.
 static INTERRUPTED:Cell<bool>=const{Cell::new(false)};
 static NUMBER_RANGE:Cell<Option<openme_model::Range>>=const{Cell::new(None)};
}
pub(crate) fn generation() -> u64 {
    GENERATION.get()
}
pub fn active(hwnd: HWND) -> bool {
    OWNER.get() == hwnd
}
pub fn rgb(c: u32) -> COLORREF {
    COLORREF((c & 0xff00) | ((c & 255) << 16) | (c >> 16))
}
pub unsafe fn color(wp: WPARAM) -> LRESULT {
    let (bg, text, brush) = COLOR.get();
    let dc = HDC(wp.0 as _);
    SetTextColor(dc, rgb(text));
    SetBkColor(dc, rgb(bg));
    LRESULT(brush.0 as isize)
}
unsafe fn composing(hwnd: HWND) -> bool {
    if COMPOSING.get() {
        return true;
    }
    let ctx = ImmGetContext(hwnd);
    if ctx.is_invalid() {
        return false;
    }
    let pending = ImmGetCompositionStringW(ctx, GCS_COMPSTR, None, 0) > 0;
    let _ = ImmReleaseContext(hwnd, ctx);
    pending
}
pub(crate) fn leaving(owner: HWND) {
    if active(owner) && COMPOSING.get() {
        INTERRUPTED.set(true);
    }
}
unsafe extern "system" fn edit_proc(
    h: HWND,
    m: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    kind: usize,
) -> LRESULT {
    if kind == 0 {
        match m {
            WM_KILLFOCUS | WM_CANCELMODE | WM_IME_SETCONTEXT
                if m != WM_IME_SETCONTEXT || w.0 == 0 =>
            {
                if composing(h) {
                    INTERRUPTED.set(true);
                }
            }
            // Do not clear on WM_CHAR: an IME may emit it while losing focus.
            WM_KEYDOWN | WM_PASTE | WM_CUT | WM_CLEAR | WM_IME_STARTCOMPOSITION => {
                INTERRUPTED.set(false)
            }
            _ => (),
        }
    }
    match m {
        WM_KEYDOWN if kind != 0 && matches!(w.0, 38 | 40) && !composing(h) => {
            let Some(range) = NUMBER_RANGE.get() else {
                return DefSubclassProc(h, m, w, l);
            };
            // Keep arrow edits local until Enter. Left/right still move the caret.
            let mut buf = [0u16; 33];
            let len = GetWindowTextW(h, &mut buf) as usize;
            let text = String::from_utf16_lossy(&buf[..len]);
            if let Ok(value) = text.trim().parse::<i32>() {
                if !range.valid(value) && !(value > range.1 && w.0 == 40) {
                    return LRESULT(0);
                }
                let step = if w.0 == 38 { range.2 } else { -range.2 };
                let next = (value + step).clamp(range.0, range.1);
                let _ = SetWindowTextW(h, &HSTRING::from(next.to_string()));
                SendMessageW(h, EM_SETSEL, WPARAM(0), LPARAM(-1));
            }
            return LRESULT(0);
        }
        WM_KILLFOCUS if kind != 0 => {
            COMPOSING.set(false);
            enqueue(OWNER.get(), Event::NumericBlur(h, generation()));
        }
        WM_IME_STARTCOMPOSITION => COMPOSING.set(true),
        WM_IME_ENDCOMPOSITION | WM_KILLFOCUS | WM_CANCELMODE | WM_NCDESTROY => COMPOSING.set(false),
        WM_IME_SETCONTEXT if w.0 == 0 => COMPOSING.set(false),
        WM_KEYDOWN if matches!(w.0, 9 | 117 | 119) || (matches!(w.0, 13 | 27) && !composing(h)) => {
            if l.0 & (1 << 30) == 0 {
                enqueue(
                    OWNER.get(),
                    Event::Edit(
                        w.0 as u16,
                        GetKeyState(VK_SHIFT.0 as i32) < 0,
                        Some((h, generation())),
                    ),
                );
            }
            return LRESULT(0);
        }
        WM_CHAR if matches!(w.0, 13 | 27 | 9) && !composing(h) => return LRESULT(0),
        _ => (),
    }
    DefSubclassProc(h, m, w, l)
}
pub struct Editor {
    pub hwnd: HWND,
    pub generation: u64,
    pub restore_focus: bool,
    numeric: bool,
    line: i32,
    style: EditStyle,
}
#[derive(Default)]
struct EditStyle {
    font: HFONT,
    brush: HBRUSH,
    dpi: u32,
    colors: (u32, u32),
}
impl EditStyle {
    fn release(&self, mut delete: impl FnMut(HGDIOBJ)) {
        if !self.font.is_invalid() {
            delete(self.font.into());
        }
        if !self.brush.is_invalid() {
            delete(self.brush.into());
        }
    }
    fn replace(
        &mut self,
        next: Self,
        publish: impl FnOnce(&Self),
        delete: impl FnMut(HGDIOBJ),
    ) -> bool {
        if next.font.is_invalid() || next.brush.is_invalid() {
            next.release(delete);
            return false;
        }
        // WM_SETFONT may repaint synchronously. Keep both old objects alive until it returns.
        publish(&next);
        self.release(delete);
        *self = next;
        true
    }
}
impl Editor {
    pub unsafe fn new(owner: HWND, name: &str, r: Box2, c: Palette) -> Result<Self> {
        Self::create(owner, name, r, c, false, None)
    }
    pub unsafe fn number(
        owner: HWND,
        arrows: Option<openme_model::Range>,
        value: &str,
        r: Box2,
        c: Palette,
    ) -> Result<Self> {
        Self::create(owner, value, r, c, true, arrows)
    }
    unsafe fn create(
        owner: HWND,
        name: &str,
        r: Box2,
        c: Palette,
        numeric: bool,
        arrows: Option<openme_model::Range>,
    ) -> Result<Self> {
        let style = ES_AUTOHSCROLL | if numeric { ES_CENTER } else { 0 };
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED,
            w!("EDIT"),
            &HSTRING::from(name),
            WS_CHILD | WS_TABSTOP | WINDOW_STYLE(style as u32),
            0,
            0,
            1,
            1,
            owner,
            None,
            None,
            None,
        )?;
        GENERATION.set(generation().wrapping_add(1));
        let mut ed = Self {
            generation: generation(),
            hwnd,
            restore_focus: false,
            numeric,
            line: 0,
            style: EditStyle::default(),
        };
        OWNER.set(owner);
        INTERRUPTED.set(false);
        COMPOSING.set(false);
        NUMBER_RANGE.set(arrows);
        // Keep all native EDIT drawing (including direct DC updates) on an
        // opaque child surface above the parent's DirectComposition tree.
        SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
        let kind = usize::from(numeric);
        SetWindowSubclass(hwnd, Some(edit_proc), 1, kind).ok()?;
        SendMessageW(hwnd, EM_SETLIMITTEXT, WPARAM(32), LPARAM(0));
        SendMessageW(hwnd, EM_SETMARGINS, WPARAM(3), LPARAM(0));
        ed.position(r, c)?;
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetFocus(hwnd);
        SendMessageW(hwnd, EM_SETSEL, WPARAM(0), LPARAM(-1));
        Ok(ed)
    }
    pub unsafe fn position(&mut self, r: Box2, c: Palette) -> Result<()> {
        let dpi = GetDpiForWindow(OWNER.get());
        let px = |v: f32| (v * dpi as f32 / 96.).round() as i32;
        let colors = (c.input_bg, c.text);
        if self.style.dpi != dpi || self.style.colors != colors {
            let font = CreateFontW(
                -px(13.),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                w!("Microsoft YaHei UI"),
            );
            let brush = CreateSolidBrush(rgb(c.input_bg));
            let next = EditStyle {
                font,
                brush,
                dpi,
                colors,
            };
            if self.style.replace(
                next,
                |style| {
                    COLOR.set((style.colors.0, style.colors.1, style.brush));
                    SendMessageW(
                        self.hwnd,
                        WM_SETFONT,
                        WPARAM(style.font.0 as usize),
                        LPARAM(1),
                    );
                },
                |object| {
                    let _ = DeleteObject(object);
                },
            ) {
                self.line = px(20.);
                let dc = GetDC(self.hwnd);
                if !dc.is_invalid() {
                    let old = SelectObject(dc, font);
                    if !old.is_invalid() {
                        let mut metric = TEXTMETRICW::default();
                        if GetTextMetricsW(dc, &mut metric).as_bool() && metric.tmHeight > 0 {
                            self.line = metric.tmHeight;
                        }
                        SelectObject(dc, old);
                    }
                    ReleaseDC(self.hwnd, dc);
                }
            } else if self.style.font.is_invalid() {
                // Initial creation has no usable fallback. A failed refresh retries next frame.
                return Err(E_OUTOFMEMORY.into());
            }
        }
        let margin = if self.numeric { 2. } else { 5. };
        let (top, height) = center_line(px(r.y), px(r.y + r.h), self.line);
        SetWindowPos(
            self.hwnd,
            None,
            px(r.x + margin),
            top,
            px((r.w - 2. * margin).max(8.)),
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    }
    pub unsafe fn raw_text(&self) -> String {
        let mut buf = [0u16; 33];
        let len = GetWindowTextW(self.hwnd, &mut buf) as usize;
        String::from_utf16_lossy(&buf[..len])
    }
    pub unsafe fn selection(&self, outside: bool) -> Option<String> {
        if (outside && INTERRUPTED.get()) || composing(self.hwnd) {
            return None;
        }
        let name = self.raw_text().trim().to_string();
        (!name.is_empty()).then_some(name)
    }
}
impl Drop for Editor {
    fn drop(&mut self) {
        unsafe {
            let owner = OWNER.get();
            // Discard any pending composition while the EDIT still owns its input context.
            let ctx = ImmGetContext(self.hwnd);
            if !ctx.is_invalid() {
                let _ = ImmNotifyIME(ctx, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
                let _ = ImmReleaseContext(self.hwnd, ctx);
            }
            let _ = RemoveWindowSubclass(self.hwnd, Some(edit_proc), 1);
            if self.restore_focus && GetForegroundWindow() == owner {
                let _ = SetFocus(owner);
            }
            let _ = DestroyWindow(self.hwnd);
            OWNER.set(HWND::default());
            NUMBER_RANGE.set(None);
            COMPOSING.set(false);
            COLOR.set((0, 0, HBRUSH::default()));
            self.style.release(|object| {
                let _ = DeleteObject(object);
            });
        }
    }
}

fn center_line(top: i32, bottom: i32, line: i32) -> (i32, i32) {
    let h = (bottom - top).max(1);
    let height = line.clamp(1, h);
    (top + (h - height) / 2, height)
}
#[test]
fn edit_line_centered_in_physical_pixels() {
    for dpi in [96, 120, 144, 192] {
        for h in [24, 28, 32] {
            let bottom = 7 + h * dpi / 96;
            for line in [17 * dpi / 96, 20 * dpi / 96, bottom] {
                let (y, n) = center_line(7, bottom, line);
                assert!(y >= 7 && y + n <= bottom && ((y - 7) - (bottom - y - n)).abs() <= 1);
            }
        }
    }
}

#[test]
fn interrupted_ime_survives_deferred_deactivation() {
    let owner = HWND(1usize as _);
    OWNER.set(owner);
    COMPOSING.set(true);
    leaving(owner);
    COMPOSING.set(false);
    assert!(INTERRUPTED.get());
    INTERRUPTED.set(false);
    leaving(owner);
    assert!(!INTERRUPTED.get());
    OWNER.set(HWND::default());
}

#[test]
fn h5_edit_style_publishes_only_complete_pairs() {
    let pair = |font: usize, brush: usize, dpi, colors| EditStyle {
        font: HFONT(font as _),
        brush: HBRUSH(brush as _),
        dpi,
        colors,
    };
    for (old_font, old_brush) in [(0, 0), (1, 2), (0, 2), (1, 0)] {
        for (dpi, colors) in [(144, (1, 2)), (96, (3, 4))] {
            for (font, brush) in [(0, 0), (0, 4), (3, 0), (3, 4)] {
                let mut style = pair(old_font, old_brush, 96, (1, 2));
                let mut published = None;
                let mut deleted = Vec::new();
                let ok = style.replace(
                    pair(font, brush, dpi, colors),
                    |s| published = Some((s.font.0 as usize, s.brush.0 as usize, s.dpi, s.colors)),
                    |h| deleted.push(h.0 as usize),
                );
                let complete = font != 0 && brush != 0;
                assert_eq!(ok, complete);
                assert_eq!(published, complete.then_some((font, brush, dpi, colors)));
                let expected = published.unwrap_or((old_font, old_brush, 96, (1, 2)));
                assert_eq!(
                    (
                        style.font.0 as usize,
                        style.brush.0 as usize,
                        style.dpi,
                        style.colors
                    ),
                    expected
                );
                let retired = if complete {
                    [old_font, old_brush]
                } else {
                    [font, brush]
                };
                assert_eq!(
                    deleted,
                    retired.into_iter().filter(|&h| h != 0).collect::<Vec<_>>()
                );
            }
        }
    }
}

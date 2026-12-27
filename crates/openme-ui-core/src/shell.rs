use crate::view::{Layout, FULL, MINI};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::mem::size_of;
use windows::{
    core::{w, Error, Result, PCWSTR},
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Accessibility::*, Controls::WM_MOUSELEAVE, HiDpi::*, Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
};

pub const DRAIN: u32 = WM_APP + 12;
pub const NOTICE: usize = 4;
pub const IDLE: usize = 2;
pub const SETTLE: usize = 3;

#[derive(Clone, Copy)]
pub enum ModalPulse {
    Timer(usize),
    Moving,
    Sizing,
}
type ModalSampler = unsafe fn(HWND, ModalPulse) -> bool;
pub fn install_modal_sampler(sample: ModalSampler) {
    MODAL_SAMPLER.set(Some(sample));
}
unsafe fn modal_pulse(hwnd: HWND, pulse: ModalPulse) -> bool {
    SIZE_MOVE.get() == hwnd
        && MODAL_SAMPLER
            .get()
            .is_some_and(|sample| sample(hwnd, pulse))
}

pub enum Event {
    Accessibility,
    SyncAccessibility,
    Visibility(bool),
    Paint,
    Edit(u16, bool, Option<(HWND, u64)>),
    FrameLeave(u64),
    NumericBlur(HWND, u64),
    NumericChanged(HWND, u64),
    Wheel(f32),
    Switch,
    Maximize,
    Resize,
    Dpi,
    DpiDuringMove,
    Dismiss,
    Settings,
    Activated,
    Close,
    LostFocus,
    CaptureLost,
    Mouse(u32, f32, f32),
    Key(u16, bool),
    AltArrow(u16),
    Timer(usize),
    Moved,
}

struct Snapshot {
    hwnd: HWND,
    dpi: u32,
    generation: u64,
    full: bool,
    ceiling: bool,
    mini_editor: bool,
    buttons: Vec<(crate::view::Action, crate::view::Box2)>,
}

#[derive(Clone, Copy)]
struct MoveGesture {
    origin: (i32, i32),
    moving: bool,
}
impl MoveGesture {
    fn dropped(self, end: RECT) -> bool {
        self.moving && self.origin != (end.left, end.top)
    }
}

#[test]
fn mini_position_ignores_clicks_cancelled_moves_and_automatic_resize() {
    let mut gesture = MoveGesture {
        origin: (-800, 150),
        moving: false,
    };
    let mut end = RECT {
        left: -800,
        top: 150,
        ..Default::default()
    };
    assert!(!gesture.dropped(end));
    end.left += 12;
    assert!(!gesture.dropped(end));
    gesture.moving = true;
    assert!(gesture.dropped(end));
    end.left -= 12;
    assert!(!gesture.dropped(end));
}

thread_local! {
    static MOVE_GESTURE: Cell<Option<MoveGesture>> = const { Cell::new(None) };
    static SIZE_MOVE: Cell<HWND> = Cell::new(HWND::default());
    static MODAL_SAMPLER: Cell<Option<ModalSampler>> = const { Cell::new(None) };
    static ACTIVE: Cell<(HWND,u64)> = Cell::new((HWND::default(),0));
    static SNAPSHOT: RefCell<Option<Snapshot>> = const { RefCell::new(None) };
    static EVENTS: RefCell<VecDeque<(HWND,Event)>> = const { RefCell::new(VecDeque::new()) };
    static TRACKING: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
    static LAST_MOVE: Cell<Option<(HWND,std::time::Instant)>> = const {Cell::new(None)};
    static MOVE_WAKE: Cell<HWND> = Cell::new(HWND::default());
    static INPUT: Cell<HWND> = Cell::new(HWND::default());
    // The Full caption has one non-client button, tracked separately from the client.
    static MAX_HOVER: Cell<HWND> = Cell::new(HWND::default());
    static MAX_DOWN: Cell<HWND> = Cell::new(HWND::default());
}

pub fn publish(hwnd: HWND, dpi: u32, generation: u64, layout: &Layout) {
    SNAPSHOT.with(|s| {
        s.replace(Some(Snapshot {
            hwnd,
            dpi,
            generation,
            full: layout.full,
            ceiling: layout.ceiling_box.is_some(),
            mini_editor: layout.full
                && layout
                    .actions
                    .iter()
                    .any(|(a, _)| matches!(a, crate::view::Action::Mini(_))),
            buttons: layout
                .actions
                .iter()
                .copied()
                .filter(|v| v.0.caption())
                .collect(),
        }))
    });
    ACTIVE.set((hwnd, generation));
}

const MOVE_TIMER: usize = 11;
fn pointer(e: &Event) -> bool {
    matches!(e,Event::Mouse(WM_MOUSEMOVE,x,y) if (*x,*y)!=(-100.,-100.))
}
fn track_once(windows: &mut Vec<HWND>, h: HWND, track: impl FnOnce() -> bool) {
    if !windows.contains(&h) && track() {
        windows.push(h);
    }
}
unsafe fn forget_pointer(h: HWND) {
    TRACKING.with(|v| v.borrow_mut().retain(|w| *w != h));
    if LAST_MOVE.get().is_some_and(|(w, _)| w == h) {
        LAST_MOVE.set(None);
    }
    if MOVE_WAKE.get() == h {
        let _ = KillTimer(h, MOVE_TIMER);
        MOVE_WAKE.set(HWND::default());
    }
}
// Only delay a lone, replaceable move. Boundaries flush it before the next
// event. The timer wakes a stationary pointer, continuous input checks elapsed
// time itself since USER32 can defer timers until the queue goes idle.
pub unsafe fn next(coalesce: bool) -> Option<(HWND, Event)> {
    EVENTS.with(|queue| {
        let mut q = queue.borrow_mut();
        let (h, e) = q.front()?;
        if pointer(e) && coalesce {
            let now = std::time::Instant::now();
            if q.len() == 1
                && LAST_MOVE
                    .get()
                    .is_some_and(|(w, t)| w == *h && now.duration_since(t).as_millis() < 8)
            {
                let wake = MOVE_WAKE.get();
                if wake == *h {
                    return None;
                }
                if wake.is_invalid() && SetTimer(*h, MOVE_TIMER, 10, None) != 0 {
                    MOVE_WAKE.set(*h);
                    return None;
                }
            }
            LAST_MOVE.set(Some((*h, now)));
        } else {
            LAST_MOVE.set(None);
        }
        q.pop_front()
    })
}

// Peek only. The gesture owner still processes release, timers and capture
// changes in order. Never look into a subsequent gesture.
pub fn queued_drag_x(hwnd: HWND) -> Option<f32> {
    EVENTS.with(|queue| {
        let mut latest = None;
        for (h, event) in queue.borrow().iter() {
            if *h != hwnd {
                break;
            }
            match event {
                Event::Mouse(WM_LBUTTONUP, x, _) => return Some(*x),
                Event::Mouse(_, x, _) if pointer(event) => latest = Some(*x),
                Event::Paint | Event::Timer(_) => (),
                _ => break,
            }
        }
        latest
    })
}

#[test]
fn q56_preview_preserves_release_and_capture_boundaries() {
    let h = HWND(1usize as _);
    for (boundary, expected) in [
        (Event::Mouse(WM_LBUTTONUP, 91., 0.), 91.),
        (Event::CaptureLost, 60.),
        (Event::Switch, 60.),
        (Event::Dpi, 60.),
    ] {
        EVENTS.with(|q| {
            *q.borrow_mut() = VecDeque::from([
                (h, Event::Mouse(WM_MOUSEMOVE, 60., 0.)),
                (h, Event::Timer(6)),
                (h, boundary),
                (h, Event::Mouse(WM_MOUSEMOVE, 12., 0.)),
            ]);
        });
        assert_eq!(queued_drag_x(h), Some(expected));
        assert_eq!(queued_drag_x(HWND::default()), None);
        EVENTS.with(|q| assert_eq!(q.take().len(), 4));
    }
}

// Do not drain user actions or overtake an impending lifecycle change inside USER32.
pub fn lifecycle_pending(hwnd: HWND) -> bool {
    EVENTS.with(|queue| {
        queue.borrow().iter().any(|(h, event)| {
            *h == hwnd
                && matches!(
                    event,
                    Event::Close
                        | Event::Visibility(false)
                        | Event::LostFocus
                        | Event::Switch
                        | Event::Key(117 | 119, _)
                        | Event::Edit(117 | 119, ..)
                        | Event::Timer(IDLE)
                )
        })
    })
}

fn push(q: &mut VecDeque<(HWND, Event)>, hwnd: HWND, event: Event) -> bool {
    let notify = q.is_empty();
    if let Some((h, last)) = q.back_mut() {
        if *h == hwnd
            && (matches!(
                (&*last, &event),
                (Event::Resize, Event::Resize) | (Event::Paint, Event::Paint)
            ) || (pointer(last) && pointer(&event)))
        {
            *last = event;
            return false;
        }
    }
    q.push_back((hwnd, event));
    notify
}
pub unsafe fn enqueue(hwnd: HWND, event: Event) {
    let notify = EVENTS.with(|queue| push(&mut queue.borrow_mut(), hwnd, event));
    if notify {
        let _ = PostMessageW(hwnd, DRAIN, WPARAM(0), LPARAM(0));
    }
}

pub fn allow(hwnd: HWND) {
    let previous = INPUT.replace(hwnd);
    if previous != hwnd {
        MAX_DOWN.set(HWND::default());
        MAX_HOVER.set(HWND::default());
    }
}
pub fn blocked(hwnd: HWND) -> bool {
    let active = INPUT.get();
    !active.is_invalid() && active != hwnd
}
unsafe fn proc_hit(hwnd: HWND, lp: LPARAM, wp: WPARAM) -> LRESULT {
    if blocked(hwnd) {
        return LRESULT(HTTRANSPARENT as isize);
    }
    let mut result = LRESULT(0);
    if DwmDefWindowProc(hwnd, WM_NCHITTEST, wp, lp, &mut result).as_bool() {
        return result;
    }
    let native = DefWindowProcW(hwnd, WM_NCHITTEST, wp, lp);
    if native.0 != HTCLIENT as isize {
        return native;
    }
    let mut pt = POINT {
        x: lp.0 as i16 as i32,
        y: (lp.0 >> 16) as i16 as i32,
    };
    if !ScreenToClient(hwnd, &mut pt).as_bool() {
        return native;
    }
    let dpi = GetDpiForWindow(hwnd);
    SNAPSHOT.with(|snap| {
        let guard = snap.borrow();
        let Some(s) = guard.as_ref() else {
            return native;
        };
        if s.hwnd != hwnd || s.dpi != dpi || ACTIVE.get() != (hwnd, s.generation) {
            return native;
        }
        let scale = dpi as f32 / 96.;
        let (x, y) = (pt.x as f32 / scale, pt.y as f32 / scale);
        if s.full && y < 5. && !IsZoomed(hwnd).as_bool() {
            return LRESULT(HTTOP as isize);
        }
        if s.ceiling {
            return native;
        }
        let hit = s.buttons.iter().find(|v| v.1.contains(x, y)).map(|v| v.0);
        if s.full && hit == Some(crate::view::Action::Maximize) {
            return LRESULT(HTMAXBUTTON as isize);
        }
        if y < 32. && hit.is_none() {
            LRESULT(HTCAPTION as isize)
        } else {
            native
        }
    })
}

unsafe fn leave_frame_editor(hwnd: HWND) {
    if crate::editor::active(hwnd) {
        crate::editor::leaving(hwnd);
        enqueue(hwnd, Event::FrameLeave(crate::editor::generation()));
    }
}
unsafe fn clear_max(hwnd: HWND) {
    if MAX_DOWN.get() == hwnd {
        MAX_DOWN.set(HWND::default());
    }
    if MAX_HOVER.get() == hwnd {
        MAX_HOVER.set(HWND::default());
        enqueue(hwnd, Event::Mouse(WM_MOUSEMOVE, -100., -100.));
    }
}

unsafe fn hover_max(hwnd: HWND, lp: LPARAM) {
    let mut pt = POINT {
        x: lp.0 as i16 as i32,
        y: (lp.0 >> 16) as i16 as i32,
    };
    if !ScreenToClient(hwnd, &mut pt).as_bool() {
        clear_max(hwnd);
        return;
    }
    if MAX_HOVER.replace(hwnd) != hwnd {
        let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE | TME_NONCLIENT,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        });
    }
    let scale = 96. / GetDpiForWindow(hwnd).max(1) as f32;
    enqueue(
        hwnd,
        Event::Mouse(WM_MOUSEMOVE, pt.x as f32 * scale, pt.y as f32 * scale),
    );
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_GETOBJECT if lp.0 as i32 == UiaRootObjectId => {
            return crate::uia::get_object(hwnd, wp, lp)
        }
        crate::uia::MESSAGE => enqueue(hwnd, Event::Accessibility),
        WM_SETFOCUS | WM_KILLFOCUS => {
            enqueue(hwnd, Event::SyncAccessibility);
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_DESTROY => {
            forget_pointer(hwnd);
            crate::uia::destroy(hwnd);
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_NCCALCSIZE if GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0 => {
            // Both the initial RECT and NCCALCSIZE_PARAMS start with the proposed RECT.
            // Keep the native sizing edges but reserve no space for a second caption.
            let rect = lp.0 as *mut RECT;
            let top = (*rect).top;
            let _ = DefWindowProcW(hwnd, msg, wp, lp);
            if !IsZoomed(hwnd).as_bool() {
                (*rect).top = top + 1
            } else {
                (*rect).top = top + frame(GetDpiForWindow(hwnd));
            }
            return LRESULT(0);
        }
        WM_COMMAND
            if (wp.0 >> 16) as u32 == EN_CHANGE && lp.0 != 0 && crate::editor::active(hwnd) =>
        {
            enqueue(
                hwnd,
                Event::NumericChanged(HWND(lp.0 as _), crate::editor::generation()),
            )
        }
        WM_CTLCOLOREDIT if crate::editor::active(hwnd) => return crate::editor::color(wp),
        WM_MOUSEWHEEL => enqueue(
            hwnd,
            Event::Wheel(-((wp.0 >> 16) as i16 as f32) / 120. * 48.),
        ),
        WM_SYSCOMMAND
            if wp.0 & 0xfff0 == SC_MINIMIZE as usize
                && GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0 =>
        {
            if !blocked(hwnd) {
                enqueue(hwnd, Event::Switch)
            }
        }
        WM_SYSCOMMAND
            if wp.0 & 0xfff0 == SC_MAXIMIZE as usize
                && GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_THICKFRAME.0 == 0 =>
        {
            enqueue(hwnd, Event::Switch)
        }
        WM_NCMOUSEMOVE if wp.0 == HTMAXBUTTON as usize && !blocked(hwnd) => hover_max(hwnd, lp),
        WM_NCMOUSEMOVE => {
            clear_max(hwnd);
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_NCMOUSELEAVE => {
            clear_max(hwnd);
            let mut result = LRESULT(0);
            let _ = DwmDefWindowProc(hwnd, msg, wp, lp, &mut result);
            return result;
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if wp.0 == HTMAXBUTTON as usize => {
            if !blocked(hwnd) {
                leave_frame_editor(hwnd);
                hover_max(hwnd, lp);
                MAX_DOWN.set(hwnd);
            }
        }
        WM_NCLBUTTONUP if wp.0 == HTMAXBUTTON as usize => {
            if MAX_DOWN.get() == hwnd && !blocked(hwnd) {
                clear_max(hwnd);
                enqueue(hwnd, Event::Maximize);
            }
        }
        WM_NCLBUTTONUP if MAX_DOWN.get() == hwnd => clear_max(hwnd),
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
            if (HTLEFT as usize..=HTBOTTOMRIGHT as usize).contains(&wp.0)
                && SNAPSHOT.with(|s| {
                    s.borrow()
                        .as_ref()
                        .is_some_and(|s| s.hwnd == hwnd && s.ceiling)
                })
            {
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            // Title drag, frame sizing or title double-click also leaves the editor.
            leave_frame_editor(hwnd);
            enqueue(hwnd, Event::Dismiss);
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_MOUSELEAVE => {
            forget_pointer(hwnd);
            if MAX_HOVER.get() == hwnd {
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            enqueue(hwnd, Event::Mouse(WM_MOUSEMOVE, -100., -100.))
        }
        WM_NCHITTEST => return proc_hit(hwnd, lp, wp),
        WM_GETMINMAXINFO => {
            let m = &mut *(lp.0 as *mut MINMAXINFO);
            let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.;
            if GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0 {
                m.ptMinTrackSize = POINT {
                    x: (920. * scale).ceil() as i32,
                    y: (600. * scale).ceil() as i32,
                };
            }
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let r = *(lp.0 as *const RECT);
            let _ = SetWindowPos(
                hwnd,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            // An event can be drained after the modal loop has already ended.
            // Do not reapply the old saved position before processing the drop.
            enqueue(
                hwnd,
                if SIZE_MOVE.get() == hwnd {
                    Event::DpiDuringMove
                } else {
                    Event::Dpi
                },
            );
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            if !crate::sync_draw(hwnd, false) {
                enqueue(hwnd, Event::Paint);
            }
            let _ = EndPaint(hwnd, &ps);
        }
        WM_SHOWWINDOW => {
            if wp.0 == 0 {
                forget_pointer(hwnd);
                crate::uia::hide(hwnd);
            }
            enqueue(hwnd, Event::Visibility(wp.0 != 0));
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_SIZE => {
            if wp.0 == SIZE_MINIMIZED as usize {
                forget_pointer(hwnd);
                crate::uia::hide(hwnd);
                enqueue(hwnd, Event::Visibility(false));
            } else if !crate::sync_draw(hwnd, true) {
                enqueue(hwnd, Event::Resize);
                enqueue(hwnd, Event::SyncAccessibility);
            }
        }
        WM_ENTERSIZEMOVE => {
            SIZE_MOVE.set(hwnd);
            let mut rect = RECT::default();
            MOVE_GESTURE.set(GetWindowRect(hwnd, &mut rect).ok().map(|_| MoveGesture {
                origin: (rect.left, rect.top),
                moving: false,
            }));
        }
        WM_MOVING | WM_SIZING => {
            if msg == WM_MOVING && SIZE_MOVE.get() == hwnd {
                MOVE_GESTURE.set(
                    MOVE_GESTURE
                        .get()
                        .map(|g| MoveGesture { moving: true, ..g }),
                );
            }
            modal_pulse(
                hwnd,
                if msg == WM_MOVING {
                    ModalPulse::Moving
                } else {
                    ModalPulse::Sizing
                },
            );
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_EXITSIZEMOVE => {
            if SIZE_MOVE.get() == hwnd {
                SIZE_MOVE.set(HWND::default());
                let mut rect = RECT::default();
                if MOVE_GESTURE.take().is_some_and(|gesture| {
                    GetWindowRect(hwnd, &mut rect).is_ok() && gesture.dropped(rect)
                }) {
                    enqueue(hwnd, Event::Moved);
                }
            }
        }
        WM_NCDESTROY => {
            crate::uia::hide(hwnd);
            if SIZE_MOVE.get() == hwnd {
                SIZE_MOVE.set(HWND::default());
                MOVE_GESTURE.set(None);
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DISPLAYCHANGE => enqueue(hwnd, Event::Settings),
        WM_CLOSE => enqueue(hwnd, Event::Close),
        WM_ACTIVATEAPP if wp.0 != 0 => enqueue(hwnd, Event::Activated),
        WM_ACTIVATEAPP if wp.0 == 0 => {
            crate::editor::leaving(hwnd);
            clear_max(hwnd);
            enqueue(hwnd, Event::LostFocus)
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            clear_max(hwnd);
            enqueue(hwnd, Event::CaptureLost)
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE => {
            if msg == WM_LBUTTONDOWN {
                crate::editor::leaving(hwnd);
            }
            clear_max(hwnd);
            if msg == WM_MOUSEMOVE {
                TRACKING.with(|v| {
                    track_once(&mut v.borrow_mut(), hwnd, || {
                        TrackMouseEvent(&mut TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        })
                        .is_ok()
                    })
                });
            }
            let scale = GetDpiForWindow(hwnd) as f32 / 96.;
            enqueue(
                hwnd,
                Event::Mouse(
                    msg,
                    lp.0 as i16 as f32 / scale,
                    (lp.0 >> 16) as i16 as f32 / scale,
                ),
            );
        }
        WM_SYSKEYDOWN
            if (0x25..=0x28).contains(&wp.0)
                && lp.0 & (1 << 29) != 0
                && SNAPSHOT.with(|s| {
                    s.borrow()
                        .as_ref()
                        .is_some_and(|x| x.hwnd == hwnd && x.mini_editor)
                }) =>
        {
            enqueue(hwnd, Event::AltArrow(wp.0 as u16));
        }
        WM_KEYDOWN => {
            if lp.0 & (1 << 30) == 0 || (0x25..=0x28).contains(&wp.0) {
                enqueue(
                    hwnd,
                    Event::Key(wp.0 as u16, GetKeyState(VK_SHIFT.0 as i32) < 0),
                );
            }
        }
        WM_TIMER if wp.0 == MOVE_TIMER => {
            if MOVE_WAKE.get() == hwnd {
                let _ = KillTimer(hwnd, MOVE_TIMER);
                MOVE_WAKE.set(HWND::default());
                LAST_MOVE.set(None);
                let _ = PostMessageW(hwnd, DRAIN, WPARAM(0), LPARAM(0));
            }
        }
        WM_TIMER if modal_pulse(hwnd, ModalPulse::Timer(wp.0)) => (),
        WM_TIMER => enqueue(hwnd, Event::Timer(wp.0)),
        DRAIN => (),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

pub unsafe fn attribute(hwnd: HWND, key: DWMWINDOWATTRIBUTE, value: i32) -> bool {
    DwmSetWindowAttribute(hwnd, key, (&value as *const i32).cast(), 4).is_ok()
}

pub unsafe fn backdrop(hwnd: HWND, enable: bool) -> bool {
    use windows::Win32::UI::Controls::MARGINS;
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    let applied = enable
        && attribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW.0)
        && DwmExtendFrameIntoClientArea(hwnd, &margins).is_ok();
    if !applied {
        attribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_NONE.0);
        let _ = DwmExtendFrameIntoClientArea(hwnd, &MARGINS::default());
    }
    let _ = SetWindowPos(
        hwnd,
        None,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_FRAMECHANGED,
    );
    applied
}

pub unsafe fn settings() -> (bool, bool) {
    let mut high = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    let mut motion = BOOL(0);
    let _ = SystemParametersInfoW(
        SPI_GETHIGHCONTRAST,
        high.cbSize,
        Some((&mut high as *mut HIGHCONTRASTW).cast()),
        Default::default(),
    );
    let _ = SystemParametersInfoW(
        SPI_GETCLIENTAREAANIMATION,
        0,
        Some((&mut motion as *mut BOOL).cast()),
        Default::default(),
    );
    (high.dwFlags.contains(HCF_HIGHCONTRASTON), motion.as_bool())
}

pub unsafe fn work_area(hwnd: HWND) -> Result<RECT> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info).ok()?;
    Ok(info.rcWork)
}

pub unsafe fn dark() -> bool {
    use windows::Win32::System::Registry::*;
    let mut light = 1u32;
    let mut len = 4u32;
    let _ = RegGetValueW(
        HKEY_CURRENT_USER,
        w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
        w!("AppsUseLightTheme"),
        RRF_RT_REG_DWORD,
        None,
        Some((&mut light as *mut u32).cast()),
        Some(&mut len),
    );
    light == 0
}
unsafe fn frame(dpi: u32) -> i32 {
    GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
}
mod mini_position;
pub use mini_position::{fit_mini, mini_position};
mod placement;
pub struct Windows(pub [HWND; 2], placement::FullPlacement);
impl Windows {
    pub unsafe fn new(tag: &str) -> Result<Self> {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class_name = windows::core::HSTRING::from(format!("OpenMe.Isolated.{tag}.UI"));
        let name = PCWSTR(class_name.as_ptr());
        let class = WNDCLASSW {
            hInstance: instance,
            lpszClassName: name,
            lpfnWndProc: Some(wndproc),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: LoadIconW(instance, PCWSTR(32512usize as _))?,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(Error::from_win32());
        }
        let mut result = Self([HWND::default(); 2], Default::default());
        let dpi = GetDpiForSystem();
        for (idx, (width, height)) in [MINI, FULL].into_iter().enumerate() {
            let (style, ex) = if idx == 0 {
                (WS_POPUP | WS_CLIPCHILDREN, WS_EX_TOOLWINDOW | WS_EX_TOPMOST)
            } else {
                (WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, WS_EX_APPWINDOW)
            };
            let w = (width * dpi as f32 / 96.).round() as i32;
            let h = (height * dpi as f32 / 96.).round() as i32;
            let hwnd = CreateWindowExW(
                ex,
                name,
                w!("Open-Me"),
                style,
                0,
                0,
                w,
                h,
                None,
                None,
                instance,
                None,
            )?;
            result.0[idx] = hwnd;
            attribute(hwnd, DWMWA_CLOAK, 1);
            if idx == 0 {
                attribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0);
                mini_position::initial(hwnd)?;
            } else {
                let work = work_area(hwnd)?;
                let w = w.min(work.right - work.left);
                let h = h.min(work.bottom - work.top);
                let x = work.left + (work.right - work.left - w).max(0) / 2;
                let y = work.top + (work.bottom - work.top - h).max(0) / 2;
                SetWindowPos(
                    hwnd,
                    None,
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_FRAMECHANGED,
                )?;
            }
        }
        Ok(result)
    }
}

impl Drop for Windows {
    fn drop(&mut self) {
        unsafe {
            for h in self.0 {
                if !h.is_invalid() {
                    let _ = DestroyWindow(h);
                }
            }
        }
    }
}

#[test]
fn pointer_bursts_respect_boundaries_and_track_once() {
    let h = HWND(1usize as _);
    let other = HWND(2usize as _);
    let mut tracked = Vec::new();
    let mut calls = 0;
    let mut q = VecDeque::new();
    for i in 0..100 {
        track_once(&mut tracked, h, || {
            calls += 1;
            true
        });
        push(&mut q, h, Event::Mouse(WM_MOUSEMOVE, i as f32, 1.));
    }
    assert_eq!((q.len(), calls), (1, 1));
    tracked.clear();
    for success in [false, true, true] {
        track_once(&mut tracked, h, || {
            calls += 1;
            success
        });
    }
    assert_eq!(calls, 3);
    for e in [
        Event::Mouse(WM_LBUTTONDOWN, 99., 1.),
        Event::Mouse(WM_MOUSEMOVE, 110., 2.),
        Event::Mouse(WM_MOUSEMOVE, 111., 2.),
        Event::Mouse(WM_LBUTTONUP, 112., 2.),
        Event::Wheel(1.),
        Event::Mouse(WM_MOUSEMOVE, 0., 1.),
        Event::Mouse(WM_MOUSEMOVE, -100., -100.),
        Event::Mouse(WM_MOUSEMOVE, 3., 4.),
    ] {
        push(&mut q, h, e);
    }
    push(&mut q, other, Event::Mouse(WM_MOUSEMOVE, 4., 5.));
    assert_eq!(q.len(), 9);
    assert!(matches!(q[0].1, Event::Mouse(WM_MOUSEMOVE, 99., _)));
    assert!(matches!(q[1].1, Event::Mouse(WM_LBUTTONDOWN, ..)));
    assert!(matches!(q[2].1, Event::Mouse(WM_MOUSEMOVE, 111., _)));
    assert!(matches!(q[3].1, Event::Mouse(WM_LBUTTONUP, 112., _)));
    assert!(matches!(q[4].1, Event::Wheel(_)));
    assert!(!pointer(&q[6].1));
}

//! UI shell runs on its own message thread. Only the actor owns the simulated backend.
#[path = "tray/caps.rs"]
mod caps;
#[path = "tray/menu.rs"]
mod menu;
use super::*;
use crate::osd::Overlay;
use std::{
    cell::Cell,
    sync::mpsc::{self, Receiver, Sender},
    thread::JoinHandle,
    time::Duration,
};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::{
            LibraryLoader::GetModuleHandleW,
            Threading::{CreateEventW, ResetEvent, SetEvent},
        },
        UI::{HiDpi::*, Shell::*, WindowsAndMessaging::*},
    },
};
// The window thread never waits for the actor. A cancellation advances the
// generation so messages queued on either side of PostMessage cannot replay.
#[cfg(feature = "candidate")]
#[derive(Default, Clone)]
pub(crate) struct SessionFence(std::sync::Arc<std::sync::atomic::AtomicUsize>);
#[cfg(feature = "candidate")]
impl SessionFence {
    const QUERY: usize = 1;
    const STOP: usize = 2;
    const END: usize = 3;
    pub(crate) fn stamp(&self) -> usize {
        self.0.load(std::sync::atomic::Ordering::Acquire)
    }
    pub(crate) fn frozen(&self) -> bool {
        self.stamp() & 3 != 0
    }
    pub(crate) fn stopped(&self) -> bool {
        self.stamp() & Self::STOP != 0
    }
    pub(crate) fn ended(&self) -> bool {
        self.stamp() & 3 == Self::END
    }
    pub(crate) fn accepts(&self, stamp: usize) -> bool {
        stamp & 3 == 0 && self.stamp() == stamp
    }
    // During a query only a live supply-loss check can bypass the freeze.
    // It must carry the same generation, even on cancellation.
    pub(crate) fn admits_event(&self, stamp: usize, event: Event) -> bool {
        matches!(event, Event::Open(Activation::Stop))
            || self.accepts(stamp)
            || (stamp & 3 == Self::QUERY
                && self.stamp() == stamp
                && matches!(event, Event::Power(10, _)))
    }
    pub(crate) fn query(&self) {
        use std::sync::atomic::Ordering::*;
        let _ = self
            .0
            .try_update(AcqRel, Acquire, |v| (v & 3 == 0).then_some(v | Self::QUERY));
    }
    pub(crate) fn cancel(&self) {
        use std::sync::atomic::Ordering::*;
        let _ = self.0.try_update(AcqRel, Acquire, |v| {
            (v & 3 == Self::QUERY).then(|| v.wrapping_add(3))
        });
    }
    pub(crate) fn stop(&self, system: bool) {
        use std::sync::atomic::Ordering::*;
        let _ = self.0.try_update(AcqRel, Acquire, |v| {
            Some(if system || v & 3 == Self::END {
                v | Self::END
            } else {
                (v & !3) | Self::STOP
            })
        });
    }
}
#[cfg(feature = "candidate")]
thread_local! {static SESSION:std::cell::OnceCell<(SessionFence,usize)>=const{std::cell::OnceCell::new()};}
#[cfg(feature = "candidate")]
type Queued = (usize, Event);
#[cfg(not(feature = "candidate"))]
type Queued = Event;
pub const MODES: [&str; 4] = ["办公", "均衡", "狂暴", "自定义"];
#[derive(Clone, Copy, Debug)]
pub enum Event {
    #[cfg(feature = "candidate")]
    Hover,
    #[cfg(feature = "candidate")]
    Power(usize, u32),
    #[cfg(feature = "candidate")]
    DisplayChanged,
    Open(Activation),
    Settings,
    Run(Quick),
}
struct Update {
    #[cfg(feature = "candidate")]
    detail: Option<String>,
    state: Snapshot,
    notice: Option<osd::Message>,
    busy: bool,
    error: bool,
}
pub struct Tray {
    hwnd: HWND,
    signal: HANDLE,
    worker: Option<JoinHandle<()>>,
    updates: Sender<Option<Update>>,
    events: Receiver<Queued>,
    #[cfg(feature = "candidate")]
    pub(crate) fence: SessionFence,
}
const UPDATE: u32 = WM_APP + 42;
const NOTIFY: u32 = WM_APP + 43;
const REBUILD: u32 = WM_APP + 44;
thread_local! {static TASKBAR:Cell<u32>=const{Cell::new(0)};}
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
impl Tray {
    pub fn start(tag: &str, state: &Snapshot, caps_hook: bool) -> Result<Self> {
        let signal = unsafe { CreateEventW(None, true, false, None)? };
        let raw = signal.0 as usize;
        let (tx, events) = mpsc::channel();
        let (updates, rx) = mpsc::channel();
        let (ready, init) = mpsc::sync_channel(1);
        let tag = tag.to_string();
        let state = state.clone();
        #[cfg(feature = "candidate")]
        let fence = SessionFence::default();
        #[cfg(feature = "candidate")]
        let shared = fence.clone();
        let worker = std::thread::spawn(move || unsafe {
            #[cfg(feature = "candidate")]
            SESSION.with(|slot| assert!(slot.set((shared, raw)).is_ok()));
            let result = run(&tag, state, tx, HANDLE(raw as _), rx, &ready, caps_hook);
            if let Err(err) = result {
                let _ = ready.try_send(Err(err.to_string()));
            }
        });
        match init.recv() {
            Ok(Ok(h)) => Ok(Self {
                hwnd: HWND(h as _),
                worker: Some(worker),
                updates,
                events,
                #[cfg(feature = "candidate")]
                fence,
                signal,
            }),
            failure => {
                let _ = worker.join();
                unsafe { CloseHandle(signal)? };
                Err(format!("isolated tray failed: {failure:?}").into())
            }
        }
    }
    pub fn signal(&self) -> HANDLE {
        self.signal
    }
    pub fn drain(&self) -> Result<Vec<Event>> {
        unsafe { ResetEvent(self.signal)? };
        #[cfg(not(feature = "candidate"))]
        return Ok(self.events.try_iter().collect());
        #[cfg(feature = "candidate")]
        Ok(self
            .events
            .try_iter()
            .filter_map(|(stamp, event)| self.fence.admits_event(stamp, event).then_some(event))
            .collect())
    }
    pub fn update(
        &self,
        s: &Snapshot,
        notice: Option<osd::Message>,
        busy: bool,
        error: bool,
        #[cfg(feature = "candidate")] detail: Option<String>,
    ) {
        let _ = self.updates.send(Some(Update {
            #[cfg(feature = "candidate")]
            detail,
            state: s.clone(),
            notice,
            busy,
            error,
        }));
        unsafe {
            let _ = PostMessageW(self.hwnd, UPDATE, WPARAM(0), LPARAM(0));
        }
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        let _ = self.updates.send(None);
        unsafe {
            let _ = PostMessageW(self.hwnd, WM_CANCELMODE, WPARAM(0), LPARAM(0));
            let _ = PostMessageW(self.hwnd, UPDATE, WPARAM(0), LPARAM(0));
            if let Some(t) = self.worker.take() {
                let _ = t.join();
            }
            let _ = CloseHandle(self.signal);
        }
    }
}
unsafe extern "system" fn wnd(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    #[cfg(feature = "candidate")]
    if matches!(
        m,
        WM_QUERYENDSESSION
            | WM_ENDSESSION
            | WM_CLOSE
            | WM_DISPLAYCHANGE
            | WM_DEVICECHANGE
            | WM_POWERBROADCAST
    ) {
        SESSION.with(|slot| {
            let Some((fence, raw)) = slot.get() else {
                return;
            };
            match m {
                WM_QUERYENDSESSION => fence.query(),
                WM_ENDSESSION if w.0 == 0 => fence.cancel(),
                WM_ENDSESSION | WM_CLOSE => fence.stop(m == WM_ENDSESSION),
                _ => {
                    let stamp = fence.stamp();
                    if stamp & 3 == 0 || (m == WM_POWERBROADCAST && w.0 == 10 && !fence.stopped()) {
                        let code = if m == WM_POWERBROADCAST { 48 } else { 49 };
                        let _ = PostMessageW(h, WM_APP + code, w, LPARAM(stamp as isize));
                    }
                    return;
                }
            }
            let _ = SetEvent(HANDLE(*raw as _));
        });
        if m == WM_POWERBROADCAST {
            return LRESULT(1);
        }
        if m == WM_ENDSESSION && w.0 == 0 {
            return LRESULT(0);
        }
    }
    if m == WM_QUERYENDSESSION {
        return LRESULT(1);
    }
    if m == WM_CLOSE || (m == WM_ENDSESSION && w.0 != 0) {
        let _ = PostMessageW(h, WM_APP + 45, WPARAM(0), LPARAM(0));
        return LRESULT(0);
    }
    if m >= 0xc000 && TASKBAR.get() == m {
        let _ = PostMessageW(h, REBUILD, w, l);
        return LRESULT(0);
    }
    // Shell callbacks may be sent synchronously. Never run a nested menu in the callback.
    if m == NOTIFY {
        let _ = PostMessageW(h, WM_APP + 46, w, l);
        return LRESULT(0);
    }
    DefWindowProcW(h, m, w, l)
}
pub unsafe fn window(name: &str, ex: WINDOW_EX_STYLE, proc: WNDPROC) -> Result<HWND> {
    let class = wide(name);
    let instance = GetModuleHandleW(None)?.into();
    let wc = WNDCLASSW {
        lpfnWndProc: proc,
        lpszClassName: PCWSTR(class.as_ptr()),
        hInstance: instance,
        ..Default::default()
    };
    if RegisterClassW(&wc) == 0 {
        return Err(windows::core::Error::from_win32().into());
    }
    Ok(CreateWindowExW(
        ex,
        wc.lpszClassName,
        wc.lpszClassName,
        WS_POPUP,
        0,
        0,
        0,
        0,
        None,
        None,
        instance,
        None,
    )?)
}
fn icon_bytes() -> Option<&'static [u8]> {
    let bytes = include_bytes!("../../openme-ui-core/assets/Branding/App.ico");
    let entries = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    let entry = bytes
        .get(6..6 + 16 * entries)?
        .chunks_exact(16)
        .min_by_key(|e| if e[0] == 0 { 224 } else { e[0].abs_diff(32) })?;
    let offset = u32::from_le_bytes(entry[12..16].try_into().ok()?) as usize;
    let size = u32::from_le_bytes(entry[8..12].try_into().ok()?) as usize;
    bytes.get(offset..offset.checked_add(size)?)
}
const ICON_RETRY: usize = 2;
fn publish_icon(add: bool, mut notify: impl FnMut(NOTIFY_ICON_MESSAGE) -> bool) -> bool {
    if !add && notify(NIM_MODIFY) {
        return true;
    }
    if !notify(NIM_ADD) {
        return false;
    }
    notify(NIM_SETVERSION);
    true
}

// One shell timer only while the icon is missing. A successful modification
// also confirms that an earlier ADD reached Explorer despite a lost reply.
#[derive(Default)]
struct IconRetry(u8);
impl IconRetry {
    fn next(&mut self, present: bool) -> Option<u32> {
        if present {
            self.0 = 0;
            return None;
        }
        let delay = 250u32 << self.0;
        self.0 = (self.0 + 1).min(6);
        Some(delay)
    }
}
struct Icon {
    data: NOTIFYICONDATAW,
    retry: IconRetry,
}
impl Icon {
    unsafe fn warning(&self, text: &str) {
        let mut info = self.data;
        info.uFlags = NIF_INFO;
        info.dwInfoFlags = NIIF_WARNING;
        for (out, c) in info.szInfoTitle.iter_mut().zip(
            if cfg!(feature = "candidate") {
                "Open-Me"
            } else {
                "OpenMe（隔离）"
            }
            .encode_utf16(),
        ) {
            *out = c
        }
        for (out, c) in info.szInfo.iter_mut().take(255).zip(text.encode_utf16()) {
            *out = c
        }
        let _ = Shell_NotifyIconW(NIM_MODIFY, &info);
    }
    unsafe fn refresh(&mut self, tip: &str, add: bool) {
        self.data.szTip.fill(0);
        for (out, v) in self.data.szTip.iter_mut().take(127).zip(tip.encode_utf16()) {
            *out = v;
        }
        if add || self.retry.0 == 0 {
            self.publish(add);
        }
    }
    unsafe fn publish(&mut self, add: bool) {
        let present = publish_icon(add, |action| {
            if action == NIM_SETVERSION {
                self.data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            }
            Shell_NotifyIconW(action, &self.data).as_bool()
        });
        let armed = self.retry.0 != 0;
        if let Some(ms) = self.retry.next(present) {
            // Reset the same window timer. Tooltip updates cannot postpone it.
            if SetTimer(self.data.hWnd, ICON_RETRY, ms, None) == 0 {
                let _ = KillTimer(self.data.hWnd, ICON_RETRY);
                self.retry = IconRetry::default();
            }
        } else if armed {
            let _ = KillTimer(self.data.hWnd, ICON_RETRY);
        }
    }
    unsafe fn retry(&mut self) {
        // KillTimer does not remove already queued WM_TIMER messages.
        if self.retry.0 != 0 {
            self.publish(false);
        }
    }
}
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe {
            if self.retry.0 != 0 {
                let _ = KillTimer(self.data.hWnd, ICON_RETRY);
            }
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data);
            let _ = DestroyIcon(self.data.hIcon);
            let _ = DestroyWindow(self.data.hWnd);
        }
    }
}
fn tooltip(s: &Snapshot, tag: &str, hover: Option<u64>) -> String {
    if cfg!(feature = "candidate") {
        if !s.options.resident.live {
            return "Open-Me".into();
        }
        return format!(
            "Open-Me · {}",
            if s.declarative && !s.panel_route.is_some_and(|r| r.wmi()) {
                "基础面板"
            } else if s.mode_unknown() {
                "档位未知"
            } else if s.mode_pending {
                "档位待确认"
            } else if s.switching.status == GpuStatus::BalanceFailed {
                "模式待确认"
            } else {
                MODES[s.mode]
            }
        );
    }
    let mut t = format!(
        "OpenMe（隔离） · {} · {tag}",
        if s.switching.status == GpuStatus::BalanceFailed {
            "模式待确认"
        } else {
            MODES[s.mode]
        }
    );
    if let Some(tick) = hover.filter(|_| s.options.resident.live) {
        t.push_str(&format!(
            "\n模拟 CPU {}°C · {}%",
            43 + tick % 12,
            9 + tick % 23
        ));
        if s.tuning_access().discrete && s.switching.status.confirmed() {
            t.push_str(&format!("  GPU {}°C · {}%", 45 + tick % 8, 6 + tick % 18));
        }
    }
    t
}
fn due(last: &mut Option<Instant>, now: Instant, ms: u64) -> bool {
    if last.is_some_and(|t| now.duration_since(t) < Duration::from_millis(ms)) {
        return false;
    }
    *last = Some(now);
    true
}
unsafe fn run(
    tag: &str,
    mut state: Snapshot,
    tx: Sender<Queued>,
    signal: HANDLE,
    rx: Receiver<Option<Update>>,
    ready: &mpsc::SyncSender<std::result::Result<usize, String>>,
    caps_hook: bool,
) -> Result<()> {
    let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    let hwnd = window(
        &format!("OpenMe.Isolated.Tray.{tag}"),
        WS_EX_TOOLWINDOW,
        Some(wnd),
    )?;
    let id = RegisterWindowMessageW(w!("TaskbarCreated"));
    TASKBAR.set(id);
    if id != 0 {
        let _ = ChangeWindowMessageFilterEx(hwnd, id, MSGFLT_ALLOW, None);
    }
    let mut icon = Icon {
        retry: IconRetry::default(),
        data: NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as _,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: NOTIFY,
            hIcon: CreateIconFromResourceEx(
                icon_bytes().ok_or("icon data")?,
                true,
                0x30000,
                32,
                32,
                LR_DEFAULTCOLOR,
            )?,
            ..Default::default()
        },
    };
    let mut overlay = Overlay::new(tag)?;
    #[cfg(feature = "candidate")]
    let mut indicator = caps::Indicator::default();
    #[cfg(feature = "candidate")]
    indicator.enable(hwnd, state.toggles[5]);
    let _caps = if caps_hook && !cfg!(feature = "candidate") {
        Some(caps::Caps::install(hwnd)?)
    } else {
        None
    };
    icon.refresh(&tooltip(&state, tag, None), true);
    ready.send(Ok(hwnd.0 as usize))?;
    #[cfg(not(feature = "candidate"))]
    let start = Instant::now();
    #[cfg(feature = "candidate")]
    let mut last_tip = tooltip(&state, tag, None);
    let (mut click, mut hover, mut context) = (None, None, None);
    let (mut busy, mut error) = (false, false);
    #[cfg(feature = "candidate")]
    let fence = SESSION.with(|s| s.get().unwrap().0.clone());
    let post = |event| {
        #[cfg(feature = "candidate")]
        let event = {
            if matches!(event, Event::Open(Activation::Stop)) {
                fence.stop(false);
            }
            (fence.stamp(), event)
        };
        if tx.send(event).is_ok() {
            let _ = SetEvent(signal);
        }
    };
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
        #[cfg(feature = "candidate")]
        if (msg.message == WM_APP + 48 || msg.message == WM_APP + 49)
            && !fence.admits_event(
                msg.lParam.0 as usize,
                if msg.message == WM_APP + 48 {
                    Event::Power(msg.wParam.0, msg.time)
                } else {
                    Event::DisplayChanged
                },
            )
        {
            continue;
        }
        #[cfg(feature = "candidate")]
        if msg.message == WM_APP + 49 {
            post(Event::DisplayChanged);
            continue;
        }
        #[cfg(feature = "candidate")]
        if msg.message == WM_APP + 48 {
            post(Event::Power(msg.wParam.0, msg.time));
            continue;
        }
        #[cfg(feature = "candidate")]
        if msg.message == WM_INPUT && state.toggles[5] {
            if let Some(on) = indicator.changed() {
                let _ = overlay.show(
                    state.options.resident,
                    &osd::Message::feature("caps_lock", on),
                );
            }
        }
        if msg.message == caps::CHANGE && state.toggles[5] {
            let _ = overlay.show(
                state.options.resident,
                &osd::Message::feature("caps_lock", msg.wParam.0 == 1),
            );
            continue;
        }
        if msg.message == WM_TIMER && msg.hwnd == hwnd && msg.wParam.0 == ICON_RETRY {
            icon.retry();
            continue;
        }
        if msg.message == WM_TIMER && msg.hwnd == overlay.handle() && msg.wParam.0 == 1 {
            overlay.tick();
            continue;
        }
        if msg.message == WM_APP + 45 {
            post(Event::Open(Activation::Stop));
            continue;
        }
        if msg.message == REBUILD {
            #[cfg(feature = "candidate")]
            {
                last_tip = tooltip(&state, tag, None);
                hover = None;
            }
            icon.refresh(&tooltip(&state, tag, None), true);
            continue;
        }
        if msg.message == WM_APP + 46 {
            let now = Instant::now();
            match msg.lParam.0 as u32 & 0xffff {
                WM_LBUTTONUP | NIN_SELECT | 1025 if due(&mut click, now, 100) => {
                    post(Event::Open(Activation::Preferred))
                }
                WM_RBUTTONUP | WM_CONTEXTMENU if due(&mut context, now, 100) => {
                    let point = POINT {
                        x: msg.wParam.0 as i16 as i32,
                        y: (msg.wParam.0 >> 16) as i16 as i32,
                    };
                    #[cfg(feature = "candidate")]
                    let opened = fence.stamp();
                    if let Ok(Some(event)) = menu::show(hwnd, &state, busy, error, tag, point) {
                        #[cfg(feature = "candidate")]
                        if !fence.accepts(opened) && !matches!(event, Event::Open(Activation::Stop))
                        {
                            continue;
                        }
                        if matches!(event, Event::Run(_)) {
                            busy = true;
                        }
                        post(event);
                    }
                }
                WM_MOUSEMOVE | NIN_POPUPOPEN
                    if state.options.resident.live
                        && due(
                            &mut hover,
                            now,
                            if cfg!(feature = "candidate") {
                                5000
                            } else {
                                3000
                            },
                        ) =>
                {
                    #[cfg(feature = "candidate")]
                    post(Event::Hover);
                    #[cfg(not(feature = "candidate"))]
                    icon.refresh(
                        &tooltip(&state, tag, Some(start.elapsed().as_secs())),
                        false,
                    )
                }
                _ => (),
            }
        } else {
            let _ = DispatchMessageW(&msg);
        }
        // Also drain after a native menu's nested loop consumed a notification.
        for update in rx.try_iter() {
            let Some(v) = update else { return Ok(()) };
            #[cfg(feature = "candidate")]
            if state.toggles[5] != v.state.toggles[5] {
                indicator.enable(hwnd, v.state.toggles[5]);
            }
            state = v.state;
            busy = v.busy;
            if v.error && !error {
                icon.warning("托盘操作未完全确认，请打开面板核对状态。");
            }
            error = v.error;
            #[cfg(feature = "candidate")]
            {
                let mut tip = tooltip(&state, tag, None);
                if !state.options.resident.live {
                    hover = None;
                } else if let Some(text) = v.detail {
                    tip.push_str(&text);
                }
                if tip != last_tip {
                    icon.refresh(&tip, false);
                    last_tip = tip;
                }
            }
            #[cfg(not(feature = "candidate"))]
            icon.refresh(&tooltip(&state, tag, None), false);
            if !state.toggles[5] {
                overlay.hide()
            } else if let Some(label) = v.notice {
                if overlay.show(state.options.resident, &label).is_err() {
                    icon.warning("无法显示桌面提示。");
                }
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn r32_icon_retry_backs_off_stops_and_rearms_after_shell_restart() {
        let mut retry = IconRetry::default();
        assert_eq!(retry.next(true), None);
        for ms in [250, 500, 1000, 2000, 4000, 8000, 16000, 16000] {
            assert_eq!(retry.next(false), Some(ms));
        }
        assert_eq!(retry.next(true), None);
        assert_eq!(retry.next(false), Some(250));
    }
    #[test]
    fn r32_cold_shell_needs_another_attempt_even_with_unchanged_tip() {
        let mut calls = Vec::new();
        let present = publish_icon(true, |action| {
            calls.push(action);
            false
        });
        assert!(!present, "shell rejected first add but no retry requested");
        assert_eq!(calls, [NIM_ADD]);
        calls.clear();
        assert!(publish_icon(false, |action| {
            calls.push(action);
            action != NIM_MODIFY
        }));
        assert_eq!(calls, [NIM_MODIFY, NIM_ADD, NIM_SETVERSION]);
        calls.clear();
        assert!(publish_icon(false, |action| {
            calls.push(action);
            true
        }));
        assert_eq!(calls, [NIM_MODIFY]);
    }
    #[test]
    fn only_hover_on_enabled_active_gpu_and_click_debounce() {
        assert!(icon_bytes().is_some());
        let mut h = SimHost::sleeping_discrete(OperationLease {
            generation: SessionGeneration(1),
            serial: 9,
        })
        .unwrap()
        .current()
        .clone();
        h.options.resident.live = false;
        if cfg!(feature = "candidate") {
            assert_eq!(tooltip(&h, "abc", None), "Open-Me");
            h.mode_pending = true;
            assert_eq!(tooltip(&h, "abc", Some(1)), "Open-Me");
            h.mode_pending = false;
            let mut d = h.clone();
            d.declarative = true;
            d.native_modes = false;
            d.custom_slot = false;
            d.switching.status = GpuStatus::BalanceFailed;
            assert_eq!(tooltip(&d, "abc", None), "Open-Me");
            let mut d = h.clone();
            d.switching.status = GpuStatus::Ready;
            d.mode = openme_model::MODE_UNKNOWN;
            assert_eq!(tooltip(&d, "abc", None), "Open-Me");
        }
        assert!(!tooltip(&h, "abc", Some(1)).contains("CPU"));
        h.options.resident.live = true;
        if cfg!(feature = "candidate") {
            assert_eq!(
                tooltip(&h, "abc", None),
                format!("Open-Me · {}", MODES[h.mode])
            );
            assert!(!tooltip(&h, "abc", Some(1)).contains("模拟"));
            assert!(!tooltip(&h, "abc", Some(1)).contains("CPU"));
            return;
        }
        assert!(tooltip(&h, "abc", Some(1)).contains("CPU"));
        assert!(!tooltip(&h, "abc", Some(1)).contains("GPU"));
        h.prefs.running_gpu = 1;
        assert!(tooltip(&h, "abc", Some(1)).contains("GPU"));
        assert!(!tooltip(&h, "abc", None).contains("CPU"));
        let now = Instant::now();
        let mut last = None;
        assert!(due(&mut last, now, 100));
        assert!(!due(&mut last, now + Duration::from_millis(99), 100));
        assert!(due(&mut last, now + Duration::from_millis(100), 100));
    }
}

#[cfg(all(test, feature = "candidate"))]
#[test]
fn r34_cancel_invalidates_both_queues_and_cannot_resurrect_stop() {
    let f = SessionFence::default();
    let old = f.stamp();
    f.query();
    f.query();
    let during = f.stamp();
    assert!(f.admits_event(during, Event::Power(10, 0)));
    assert!(!f.admits_event(during, Event::Power(4, 0)));
    assert!(f.frozen());
    f.cancel();
    assert!(!f.accepts(old) && !f.accepts(during) && f.accepts(f.stamp()));
    assert!(!f.admits_event(during, Event::Power(10, 0)));
    f.query();
    f.stop(false);
    f.cancel();
    assert!(f.stopped() && !f.ended());
    f.stop(true);
    f.stop(false);
    f.cancel();
    assert!(f.ended());
}

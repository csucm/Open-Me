//! Authenticated WinUI process lifetime. The native owner survives detach;
//! dropping a panel never cancels an admitted hardware transaction.
use super::{
    panel_wire as wire,
    panel_presentation::{Phase, Presentation, Role, View},
    runtime::{Client, Command},
};
use openrevo_core::system::{
    resident_panel, resident_pipe,
    resident_pipe_io::PanelPipeIo,
    resident_request::RequestRoute,
    resident_wake::{PanelWake, CLOSING, PENDING_REOPEN},
};
use serde_json::{json, Value};
use crate::transport_contract;
use std::{
    collections::BTreeMap,
    os::windows::{
        ffi::OsStrExt,
        io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle},
    },
    sync::{Arc, Mutex, OnceLock},
    thread::{self, JoinHandle},
    time::Instant,
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM},
        System::{
            Com::CoCreateGuid,
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{
                CreateEventW, CreateWaitableTimerW, GetCurrentProcessId, SetEvent,
                SetWaitableTimer, TerminateProcess, WaitForMultipleObjects, WaitForSingleObject, INFINITE,
            },
        },
        UI::WindowsAndMessaging::{AllowSetForegroundWindow, PostMessageW, SetTimer, KillTimer, WM_CLOSE},
    },
};
pub const CLOSED: u32 = 0x8010;
pub const SHOW_MENU: u32 = 0x8011;
pub const SWITCH: u32 = 0x8012;
pub const CHANGED: u32 = 0x8013;
pub const PRESENTATION_TIMER: usize = 0x5255;
const GRACE: u32 = 5000;
#[cfg(not(feature = "visual-boundary1"))]
type SavedDraft = Option<transport_contract::PanelDraft>;
#[cfg(feature = "visual-boundary1")]
type SavedDraft = Option<Arc<transport_contract::PanelDraft>>;
#[cfg(feature = "visual-boundary1")]
#[path = "panel_visual_io.rs"]
mod visual_io;
fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis().min(u64::MAX as u128) as u64
}
fn view_json(view: View) -> Value {
    json!({"Contract":transport_contract::FRONTEND_CONTRACT,"Role":view.role as u32,"Phase":view.phase as u32,"Epoch":view.epoch,"Lease":view.lease,"Target":view.target})
}
// The absent initial draft intentionally emits Compact alone. A retained draft
// already passed Contract2 admission; serialize it only at the outgoing boundary.
fn draft_json(saved: Option<transport_contract::PanelDraft>, compact: bool) -> Value {
    match saved {
        Some(mut saved) => {
            saved.compact = compact;
            json!(saved)
        }
        None => json!({"Compact":compact}),
    }
}
fn handle(value: &OwnedHandle) -> HANDLE {
    HANDLE(value.as_raw_handle())
}
fn wait_exit(process: &OwnedHandle, ms: u32) -> bool {
    unsafe { WaitForSingleObject(handle(process), ms) == WAIT_OBJECT_0 }
}
fn signal(event: &OwnedHandle) {
    let _ = unsafe { SetEvent(handle(event)) };
}
fn event(manual_reset: bool) -> Result<OwnedHandle, String> {
    unsafe {
        CreateEventW(None, manual_reset, false, PCWSTR::null())
            .map(|h| OwnedHandle::from_raw_handle(h.0))
            .map_err(|e| e.to_string())
    }
}
fn timer(milliseconds: u32) -> Result<OwnedHandle, String> {
    unsafe {
        let timer = OwnedHandle::from_raw_handle(
            CreateWaitableTimerW(None, true, PCWSTR::null())
                .map_err(|e| e.to_string())?
                .0,
        );
        let due = -i64::from(milliseconds) * 10_000;
        SetWaitableTimer(handle(&timer), &due, 0, None, None, false).map_err(|e| e.to_string())?;
        Ok(timer)
    }
}
fn notify(window: isize, message: u32, value: u32) {
    let _ = unsafe {
        PostMessageW(
            HWND(window as *mut _),
            message,
            WPARAM(value as usize),
            LPARAM(0),
        )
    };
}
struct Child {
    id: u32,
    process: Arc<OwnedHandle>,
    stop: Arc<OwnedHandle>,
    wake: Arc<PanelWake>,
    updates: Arc<OwnedHandle>,
    notices: Arc<Mutex<Vec<String>>>,
    reader: JoinHandle<()>,
    watcher: JoinHandle<()>,
    resources: Arc<PanelResources>,
    cleaned: Arc<OwnedHandle>,
}
pub struct Controller {
    payload: super::payload::Payload,
    client: Client,
    draft: Arc<Mutex<SavedDraft>>,
    children: BTreeMap<u32, Child>,
    presentation: Arc<Mutex<Presentation>>,
    stopping: bool,
    foreground_grant: Option<(u32, i64)>,
}
impl Controller {
    fn request_state(&self,id:u32,role:Role,target:u32)->Result<(),String>{
        let mut state=self.presentation.lock().unwrap();
        #[cfg(feature = "visual-boundary1")]
        let yielding = state.active().filter(|&pid| {
            state.view(pid).is_some_and(|view| view.phase == Phase::Yielding)
        });
        let result = state.request(id, role, target, now_ms());
        #[cfg(feature = "visual-boundary1")]
        {
            if result.is_ok() {
                if let Some(saved) = state.take_restored_draft() {
                    *self.draft.lock().unwrap_or_else(|e|e.into_inner()) = Some(saved);
                }
            }
            let restored = yielding.is_some_and(|pid| {
                state.view(pid).is_some_and(|view| view.phase == Phase::Active)
            });
            drop(state);
            if restored {
                // A later launch or replacement error must not strand the source outbox.
                self.signal_snapshot();
            }
        }
        result.map_err(str::to_owned)
    }
    pub(super) fn new(payload: super::payload::Payload, client: Client) -> Self {
        Self {
            payload,
            client,
            draft: Arc::new(Mutex::new(None)),
            children: BTreeMap::new(),
            presentation: Arc::new(Mutex::new(Presentation::default())),
            stopping: false,
            foreground_grant: None,
        }
    }
    pub fn open(&mut self, window: isize, target: u32) -> Result<(), String> {
        if self.stopping {
            return Err("后台正在退出".into());
        }
        #[cfg(feature = "visual-boundary1")]
        {
            let(q,f)=visual_io::stamp()?;
            let mut state=self.presentation.lock().map_err(|_|"UI状态锁异常")?;
            state.stamp(q,f).map_err(str::to_owned)?;
            if state.is_admitting(){
                state.queue_intent(target,false).map_err(str::to_owned)?;
                drop(state);self.changed(window);return Ok(());
            }
        }
        // Exit notifications can be queued behind a new tray click. Never raise
        // a dead child, and never join a reader waiting on an admitted command.
        let closed: Vec<_> = self.children.values().filter(|c| wait_exit(&c.process, 0) && wait_exit(&c.cleaned, 0)).map(|c| c.id).collect();
        for id in closed {
            self.closed(window, id);
        }
        let compact = wire::wake_compact(&self.client, self.draft.lock().unwrap().as_ref().map(|d| d.compact));
        let role = Role::for_target(target, compact);
        let reusable = {
            let mut state = self.presentation.lock().unwrap();
            #[cfg(feature = "visual-boundary1")]
            let restored = state.expire(now_ms());
            #[cfg(not(feature = "visual-boundary1"))]
            state.expire(now_ms());
            let reusable = state.reusable(role);
            #[cfg(feature = "visual-boundary1")]
            {
                drop(state);
                if restored {
                    self.signal_snapshot();
                }
            }
            reusable
        };
        if let Some(child) = reusable.and_then(|pid| self.children.get(&pid)).filter(|c| !wait_exit(&c.process,0) && c.wake.snapshot().flags & CLOSING == 0) {
            self.client.panel_event("resident.panel.raise", json!({"pid":child.id,"target":target}));
            self.request_state(child.id,role,target)?;
            child.wake.raise(target).map_err(|_| "面板唤醒序号无效")?;
            self.changed(window);
            return Ok(());
        }
        let started = Instant::now();
        let executable = self.payload.panel(role == Role::Mini)?;
        let folder = executable.parent().ok_or("面板目录无效")?;
        let id = unsafe { CoCreateGuid() }.map_err(|e| e.to_string())?;
        let pipe_name = format!("OpenRevo.Resident.Panel.{id:?}").replace(['{', '}', '-'], "");
        let desktop = resident_panel::DesktopPanelLauncher::open()
            .map_err(|e| format!("验证当前桌面的普通权限：{e}"))?;
        let pipe = resident_pipe::create_local_server(&pipe_name, Some(desktop.token()))
            .map_err(|e| format!("建立面板连接：{e}"))?;
        let stop = Arc::new(event(true)?);
        let cancel = event(true)?;
        let wake = Arc::new(PanelWake::new(target).map_err(|_| "唤醒目标无效")?);
        // An auto-reset event coalesces notifications without periodic wakeups.
        let updates = Arc::new(event(false)?);
        let notices = Arc::new(Mutex::new(Vec::new()));
        let cleaned = Arc::new(event(true)?);
        let exe: Vec<u16> = executable
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        let directory: Vec<u16> = folder.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut session = 0;
        unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) }
            .map_err(|e| e.to_string())?;
        #[cfg(feature = "visual-boundary1")]
        let launch_desktop=visual_io::LaunchDesktop::capture()?;
        let (id, process) =
            unsafe { desktop.start(PCWSTR(exe.as_ptr()), PCWSTR(directory.as_ptr()), &pipe_name) }
                .map_err(|e| format!("启动普通权限面板进程：{e}"))?;
        let process = Arc::new(process);
        let mut guard = LaunchGuard(Some(process.clone()));
        #[cfg(feature = "visual-boundary1")]
        let launch=Arc::new(visual_io::LaunchIdentity::bind(launch_desktop,&process,id)?);
        let _ = unsafe { AllowSetForegroundWindow(id) };
        let marker = Cleanup {
            cleaned: cleaned.clone(),
            stop: stop.clone(),
        };
        #[cfg(feature = "visual-boundary1")]
        let generation={
            self.request_state(id,role,target)?;
            let state=self.presentation.lock().map_err(|_|"UI状态锁异常")?;
            state.generation(id).ok_or("新连接代未建立")?
        };
        let resources = Arc::new(PanelResources {
            client: self.client.clone(),
            released: Mutex::new(false),
            presentation: self.presentation.clone(),
            id,
            #[cfg(feature = "visual-boundary1")]
            business_wake:Arc::new(event(false)?),
            #[cfg(feature = "visual-boundary1")]
            release_request:Mutex::new(None),
            #[cfg(feature = "visual-boundary1")]
            launch,
            #[cfg(feature = "visual-boundary1")]
            generation,
            #[cfg(feature = "visual-boundary1")]
            cancellation:Arc::new(visual_io::Cancellation::default()),
        });
        #[cfg(not(feature = "visual-boundary1"))]
        self.request_state(id,role,target)?;
        self.client.panel_event("resident.panel.started", json!({"pid":id,"target":target,"launchMs":started.elapsed().as_millis()}));
        let transport = Arc::new(Transport {
            pipe,
            stop: stop.clone(),
            write: Mutex::new(None),
        });
        let reader_process = process.clone();
        let reader_wake = wake.clone();
        let draft = self.draft.clone();
        let client = self.client.clone();
        let reader_resources = resources.clone();
        let reader_updates = updates.clone();
        let reader_notices = notices.clone();
        let reader = thread::Builder::new()
            .name("OpenRevo.Panel.Reader".into())
            .spawn(move || {
                #[cfg(not(feature = "visual-boundary1"))]
                {
                let _marker = marker;
                run(
                    transport,
                    cancel,
                    reader_process,
                    reader_wake,
                    client,
                    reader_resources,
                    draft,
                    reader_updates,
                    reader_notices,
                    id,
                    session,
                    window,
                    role,
                );
                }
                #[cfg(feature = "visual-boundary1")]
                visual_io::run(
                    transport,cancel,reader_process,reader_wake,client,reader_resources,draft,
                    reader_updates,reader_notices,id,session,window,role,marker,
                );
            })
            .map_err(|e| e.to_string())?;
        let watched = process.clone();
        let watch_stop = stop.clone();
        let watch_cleaned = cleaned.clone();
        let watcher = thread::Builder::new()
            .name("OpenRevo.Panel.Exit".into())
            .spawn(move || {
                if !wait_exit(&watched, INFINITE) {
                    return;
                }
                signal(&watch_stop);
                // The reader queues teardown without waiting for its execution.
                // A previously admitted device command still settles in full.
                if !wait_exit(&watch_cleaned, INFINITE) { return; }
                notify(window, CLOSED, id);
            })
            .map_err(|e| e.to_string())?;
        self.children.insert(id, Child {
            id,
            process,
            stop,
            wake,
            updates,
            notices,
            reader,
            watcher,
            resources,
            cleaned,
        });
        guard.0.take();
        self.changed(window);
        Ok(())
    }
    pub fn show_notice(&self, message: &str) -> bool {
        let Some(child) = self.presentation.lock().unwrap().active().and_then(|pid| self.children.get(&pid)) else { return false; };
        if self.stopping || child.wake.snapshot().flags & CLOSING != 0 || wait_exit(&child.process, 0) {
            return false;
        }
        child.notices.lock().unwrap().push(message.chars().take(1024).collect());
        signal(&child.updates);
        true
    }
    pub fn signal_snapshot(&self) {
        for child in self.children.values() {
            signal(&child.updates);
            #[cfg(feature = "visual-boundary1")]
            signal(&child.resources.business_wake);
        }
    }
    pub fn changed(&mut self, window: isize) {
        let mut state = self.presentation.lock().unwrap();
        #[cfg(feature = "visual-boundary1")]
        if let Ok((q,f))=visual_io::stamp(){let _=state.stamp(q,f);}
        state.expire(now_ms());
        if let Some((pid, view)) = state.active().and_then(|pid| state.view(pid).map(|view| (pid, view))) {
            let grant = (pid, view.epoch);
            if self.foreground_grant != Some(grant) {
                let _ = unsafe { AllowSetForegroundWindow(pid) };
                self.foreground_grant = Some(grant);
            }
        }
        unsafe {
            let hwnd = HWND(window as *mut _);
            let _ = KillTimer(hwnd, PRESENTATION_TIMER);
            if let Some(deadline) = state.next_deadline() {
                SetTimer(hwnd, PRESENTATION_TIMER, deadline.saturating_sub(now_ms()).clamp(1, u32::MAX as u64) as u32, None);
            }
        }
        drop(state);
        self.signal_snapshot();
    }
    pub fn closed(&mut self, window: isize, id: u32) {
        if self
            .children
            .get(&id)
            .is_none_or(|c| c.id != id || !wait_exit(&c.process, 0) || !wait_exit(&c.cleaned, 0))
        {
            return;
        }
        let child = self.children.remove(&id).unwrap();
        let _ = child.resources.release(None);
        let snapshot = child.wake.snapshot();
        self.client.panel_event("resident.panel.exited", json!({"pid":id}));
        // Cleanup is complete; the workers own their handles until they return.
        // Never join them on the tray/UI thread.
        drop(child);
        self.changed(window);
        if !self.stopping && snapshot.flags & PENDING_REOPEN != 0 {
            let _ = self.open(window, snapshot.target);
        }
    }
    pub fn begin_stop(&mut self) {
        self.stopping = true;
        self.presentation.lock().unwrap().stop();
        for child in self.children.values() {
            #[cfg(feature = "visual-boundary1")]
            child.resources.cancellation.close();
            child.wake.stop();
            signal(&child.stop);
        }
    }
    pub fn finish(&mut self) -> Result<(), String> {
        self.begin_stop();
        let graceful = self.client.graceful_update_exit();
        let mut all_exited = true;
        for (_, child) in std::mem::take(&mut self.children) {
            if !wait_exit(&child.process, GRACE) {
                if !graceful {
                    let _ = unsafe { TerminateProcess(handle(&child.process), 1) };
                }
            }
            if !wait_exit(&child.process, GRACE) || graceful && !wait_exit(&child.cleaned, GRACE) {
                all_exited = false;
                continue;
            }
            #[cfg(not(feature = "visual-boundary1"))]
            {
                let _ = child.reader.join();
                let _ = child.watcher.join();
            }
            // The candidate's fixed business worker may still be settling an
            // already admitted transaction. Never join its cleanup observer on
            // this tray/controller path; owned worker handles remain alive.
            #[cfg(feature = "visual-boundary1")]
            drop(child);
        }
        if all_exited { Ok(()) } else { Err("未确认本后台启动的面板已退出并完成清理".into()) }
    }
}
struct LaunchGuard(Option<Arc<OwnedHandle>>);
impl Drop for LaunchGuard {
    fn drop(&mut self) {
        if let Some(process) = self.0.take() {
            let _ = unsafe { TerminateProcess(handle(&process), 1) };
            let _ = wait_exit(&process, GRACE);
        }
    }
}
struct Cleanup {
    cleaned: Arc<OwnedHandle>,
    stop: Arc<OwnedHandle>,
}
impl Drop for Cleanup {
    fn drop(&mut self) {
        signal(&self.stop);
        signal(&self.cleaned);
    }
}
struct PanelResources {
    client: Client,
    released: Mutex<bool>,
    presentation: Arc<Mutex<Presentation>>,
    id: u32,
    #[cfg(feature = "visual-boundary1")]
    business_wake:Arc<OwnedHandle>,
    #[cfg(feature = "visual-boundary1")]
    release_request:Mutex<Option<Option<bool>>>,
    #[cfg(feature = "visual-boundary1")]
    launch:Arc<visual_io::LaunchIdentity>,
    #[cfg(feature = "visual-boundary1")]
    generation:i64,
    #[cfg(feature = "visual-boundary1")]
    cancellation:Arc<visual_io::Cancellation>,
}
impl Drop for PanelResources {
    fn drop(&mut self) { let _ = self.release(None); }
}
impl PanelResources {
    #[cfg(feature = "visual-boundary1")]
    fn release(&self,compact:Option<bool>)->Result<(),String>{visual_io::request_release(self,compact)}
    #[cfg(not(feature = "visual-boundary1"))]
    fn release(&self, compact: Option<bool>) -> Result<(), String> {
        let mut released = self.released.lock().unwrap_or_else(|e| e.into_inner());
        if *released { return Ok(()); }
        // Every exit path shares this latch: an old reader completing later
        // must never clear the new panel's demand or revoke its plugin views.
        *released = true;
        let mut state = self.presentation.lock().unwrap_or_else(|e| e.into_inner());
        let result = if state.active() == Some(self.id) { release_active(&self.client, compact) } else { Ok(()) };
        if compact.is_some() { state.stop(); }
        state.remove(self.id, now_ms());
        result
    }
}
fn release_active(client: &Client, compact: Option<bool>) -> Result<(), String> {
        client.stop_panel_sampling();
        client.plugins.close_views();
        match client.submit(Command::FinishPanelDetach(compact), true) {
            Ok(_pending) => {
                // This is a handoff acknowledgement. Completion (including
                // LastMini persistence failures) is recorded by the actor.
                client.panel_event("resident.panel-detach.queued", json!({"compact":compact}));
                Ok(())
            }
            Err(receipt) => {
                client.panel_event("resident.panel-detach.failed", json!(receipt));
                Err("后台未受理面板资源交接".into())
            }
        }
}
// Pure preparation shares the actual serializer and generated frame structure.
// Prepared bytes are written unchanged; no second projection or recursive send.
struct PreparedFrame {
    bytes: Vec<u8>,
    snapshot_revision: Option<u64>,
}
const BUSINESS_FRAME_LIMIT: usize = 32 * 1024;

fn serialize_frame(frame: &Value) -> Result<PreparedFrame, String> {
    let bytes = serde_json::to_vec(frame).map_err(|e| e.to_string())?;
    if !super::protocol::bounded_depth(&bytes, 12) {
        return Err("面板帧深度无效".into());
    }
    Ok(PreparedFrame { bytes, snapshot_revision: frame["Snapshot"]["Revision"].as_u64() })
}

fn business_frame(prepared: &PreparedFrame) -> Result<transport_contract::PanelFrame, String> {
    let typed: transport_contract::PanelFrame = serde_json::from_slice(&prepared.bytes)
        .map_err(|e| format!("面板帧结构无效：{e}"))?;
    if !typed.valid() { return Err("面板帧契约无效".into()); }
    Ok(typed)
}

// The generated business codec keeps this limit inside decode_frame. The
// sender needs it before decoding only to decide if a combined Result splits.
fn business_frame_limit(typed: &transport_contract::PanelFrame) -> usize {
    if typed.kind.0 == 4 && typed.maintenance.as_ref()
        .and_then(|value| value.report.as_ref()).is_some_and(|text| !text.is_empty()) {
        8 * 1024 * 1024
    } else if typed.kind.0 == 4 && (typed.desktop.is_some() || typed.plugins.is_some() || typed.tuning.is_some()) {
        1024 * 1024
    } else {
        BUSINESS_FRAME_LIMIT
    }
}

#[cfg(not(feature = "visual-boundary1"))]
fn legacy_frame_limit(prepared: &PreparedFrame) -> Result<usize, String> {
    let typed = business_frame(prepared)?;
    if matches!(typed.kind.0, 1 | 7) && typed.draft.as_ref()
        .and_then(|value| value.tuning.as_ref()).is_some_and(|value| value.valid()) {
        Ok(1024 * 1024)
    } else {
        Ok(business_frame_limit(&typed))
    }
}

#[cfg(feature = "visual-boundary1")]
fn validate_visual_frame(prepared: &PreparedFrame) -> Result<(), String> {
    crate::visual_contract::decode_frame(&prepared.bytes)
        .map(|_| ())
        .map_err(|_| "候选输出帧不符合C1严格契约".into())
}

fn prepare_frame(frame: &Value) -> Result<PreparedFrame, String> {
    let prepared = serialize_frame(frame)?;
    #[cfg(feature = "visual-boundary1")]
    validate_visual_frame(&prepared)?;
    #[cfg(not(feature = "visual-boundary1"))]
    if prepared.bytes.len() > legacy_frame_limit(&prepared)? {
        return Err("面板帧超过所属长度上限".into());
    }
    Ok(prepared)
}

fn prepare_state_frames(last_snapshot: Option<u64>, snapshot: Value, receipt: Option<Value>) -> Result<Vec<PreparedFrame>, String> {
    let captured_revision = snapshot["Revision"].as_u64().ok_or("快照Revision无效")?;
    let current = last_snapshot.is_some_and(|sent| sent >= captured_revision);
    if current && receipt.is_none() { return Ok(Vec::new()); }
    let mut frame = receipt.unwrap_or_else(|| json!({"Version":15,"Kind":2}));
    if !current {
        frame.as_object_mut().ok_or("面板回执无效")?.insert("Snapshot".into(), snapshot);
    }
    let combined = serialize_frame(&frame)?;
    let can_split = !current && frame["Kind"].as_i64() == Some(4);
    #[cfg(feature = "visual-boundary1")]
    let oversized = can_split && combined.bytes.len() > BUSINESS_FRAME_LIMIT
        && combined.bytes.len() > business_frame_limit(&business_frame(&combined)?);
    #[cfg(not(feature = "visual-boundary1"))]
    let oversized = combined.bytes.len() > legacy_frame_limit(&combined)?;
    if !oversized {
        #[cfg(feature = "visual-boundary1")]
        validate_visual_frame(&combined)?;
        return Ok(vec![combined]);
    }
    if !can_split {
        return Err("独立面板帧超过所属长度上限".into());
    }
    // The generated business model already checked the combined structure.
    // The strict codec still validates both actual wire frames before any write.
    let snapshot = frame.as_object_mut().and_then(|value| value.remove("Snapshot"))
        .ok_or("缺少待发送快照")?;
    let state = prepare_frame(&json!({"Version":15,"Kind":2,"Snapshot":snapshot}))?;
    let compact = prepare_frame(&frame)?;
    Ok(vec![state, compact])
}
// This is the actual ordered delivery loop. The IO boundary is supplied by
// Transport below; bounded offline fixtures can fail that boundary without OS IO.
fn write_prepared_frames(frames: &[PreparedFrame], last_snapshot: &mut Option<u64>,
    mut write: impl FnMut(&[u8]) -> Result<(), String>) -> Result<(), String> {
    for frame in frames {
        write(&frame.bytes)?;
        if let Some(revision) = frame.snapshot_revision {
            *last_snapshot = Some(last_snapshot.map_or(revision, |sent| sent.max(revision)));
        }
    }
    Ok(())
}
struct Transport {
    pipe: OwnedHandle,
    stop: Arc<OwnedHandle>,
    write: Mutex<Option<u64>>,
}
impl Transport {
    fn io<'a>(&'a self, cancel: &'a OwnedHandle) -> PanelPipeIo<'a> {
        PanelPipeIo::new(
            self.pipe.as_handle(),
            self.stop.as_handle(),
            cancel.as_handle(),
        )
    }
    fn send(&self, frame: &Value) -> Result<(), String> {
        let mut last_snapshot = self.write.lock().map_err(|_| "面板发送锁异常")?;
        let result = (|| self.write_prepared(&[prepare_frame(frame)?], &mut last_snapshot))();
        if result.is_err() { signal(&self.stop); }
        result
    }
    fn send_state(&self, client: &Client, receipt: Option<Value>) -> Result<(), String> {
        // Transport owns connection-local delivery, not UI rendering or focus.
        // A compact Result relies only on state this connection already received.
        let mut last_snapshot = self.write.lock().map_err(|_| "面板发送锁异常")?;
        // Preserve the existing no-result/no-new-state early return. Results
        // always use the Revision inside this single captured Snapshot value.
        if receipt.is_none() && last_snapshot.is_some_and(|sent| sent >= client.snapshot_revision()) {
            return Ok(());
        }
        let result = (|| {
            let captured = wire::snapshot(client);
            let frames = prepare_state_frames(*last_snapshot, captured, receipt)?;
            self.write_prepared(&frames, &mut last_snapshot)
        })();
        // Fail closed before unlocking so another Writer cannot send after a
        // failed/partial frame. Core state and admitted transactions are not replayed.
        if result.is_err() { signal(&self.stop); }
        result
    }
    fn write_prepared(&self, frames: &[PreparedFrame], last_snapshot: &mut Option<u64>) -> Result<(), String> {
        write_prepared_frames(frames, last_snapshot, |bytes| {
            let cancel = timer(5000)?;
            self.io(&cancel).write_frame(bytes).map_err(|e| e.to_string())
        })
    }
}
#[allow(clippy::too_many_arguments)]
#[cfg(not(feature = "visual-boundary1"))]
fn run(
    transport: Arc<Transport>,
    cancel: OwnedHandle,
    process: Arc<OwnedHandle>,
    wake: Arc<PanelWake>,
    client: Client,
    resources: Arc<PanelResources>,
    draft: Arc<Mutex<Option<transport_contract::PanelDraft>>>,
    updates: Arc<OwnedHandle>,
    notices: Arc<Mutex<Vec<String>>>,
    id: u32,
    session: u32,
    window: isize,
    role: Role,
) {
    let started = Instant::now();
    let mut publisher = None;
    let result = (|| -> Result<bool, String> {
        let connect_timeout = timer(15000)?;
        transport
            .io(&connect_timeout)
            .connect()
            .map_err(|e| e.to_string())?;
        if wait_exit(&process, 0)
            || !resident_pipe::is_client(transport.pipe.as_handle(), id, session)
        {
            return Err("面板进程或会话身份不匹配".into());
        }
        client.panel_event("resident.panel.connected", json!({"pid":id,"elapsedMs":started.elapsed().as_millis()}));
        let initial = wake.snapshot();
        let initial_draft = draft
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let initial_draft = draft_json(initial_draft, role == Role::Mini);
        let presentation = resources.presentation.lock().unwrap().view(id).ok_or("UI交接身份已过期")?;
        transport.send(&json!({"Version":15,"Kind":1,"Snapshot":wire::snapshot(&client),"Draft":initial_draft,"Wake":initial.sequence,"WakeTarget":initial.target,"Presentation":view_json(presentation)}))?;
        wake.mark_delivered(initial.sequence)
            .map_err(|_| "初始唤醒序号无效")?;
        let outbound = transport.clone();
        let wake_out = wake.clone();
        let client_out = client.clone();
        let ownership = resources.presentation.clone();
        let publisher_draft = draft.clone();
        signal(&updates);
        publisher = Some(
            thread::Builder::new()
                .name("OpenRevo.Panel.Writer".into())
                .spawn(move || publish(outbound, wake_out, client_out, updates, notices, ownership, publisher_draft, id, presentation))
                .map_err(|e| e.to_string())?,
        );
        let mut previous = 0;
        loop {
            let bytes = transport
                .io(&cancel)
                .read_request_frame()
                .map_err(|e| e.to_string())?;
            let request =
                wire::Request::decode(&bytes, previous).ok_or("面板请求格式或序号无效")?;
            previous = request.admission.id;
            let frontend = request.frontend.as_ref().ok_or("缺少已验证的原面板请求")?;
            if request.admission.operation == 37 {
                let command = frontend.frontend.as_ref().ok_or("缺少UI交接命令")?;
                let epoch = command.epoch;
                let result = (|| -> Result<(), String> {
                    let mut state = resources.presentation.lock().unwrap();
                    // No owner mutation, resource release, or lease grant may
                    // occur before the authenticated Ready generation/role/epoch gate.
                    if command.action.0 == 1 {
                        if command.contract != Some(transport_contract::FRONTEND_CONTRACT)
                            || !state.view(id).is_some_and(|view| view.role == role && view.epoch == epoch) {
                            return Err("UI准备代际或身份不匹配".into());
                        }
                    }
                    match command.action.0 {
                        1 | 2 => {
                            let mut next = state.clone();
                            let old = if command.action.0 == 1 { next.ready(id,epoch,now_ms()) } else { next.yielded(id,epoch,now_ms()) }.map_err(str::to_owned)?;
                            if old.is_some() {
                                let compact = next.active().and_then(|pid| next.view(pid)).is_some_and(|v| v.role == Role::Mini);
                                release_active(&client,Some(compact))?;
                            }
                            if command.action.0 == 2 {
                                let mut saved = frontend.draft.as_ref().ok_or("缺少UI交接草稿")?.clone();
                                saved.compact = next.active().and_then(|pid| next.view(pid)).is_some_and(|v| v.role == Role::Mini);
                                *draft.lock().unwrap() = Some(saved);
                            }
                            *state = next;
                        }
                        3 => {
                            let lease = frontend.frontend_lease.ok_or("缺少活动UI租约")?;
                            if !state.accepts(id,lease) || state.view(id).is_none_or(|v|v.epoch != epoch) { return Err("非活动UI不能请求交接".into()); }
                            let target = command.target.ok_or("缺少UI目标")?.0 as u32;
                            let sent = unsafe { PostMessageW(HWND(window as *mut _),SWITCH,WPARAM(target as usize),LPARAM(0)) };
                            sent.map_err(|e|e.to_string())?;
                        }
                        _ => return Err("未知UI交接动作".into()),
                    }
                    Ok(())
                })();
                transport.send(&json!({"Version":15,"Kind":4,"RequestId":previous,"Outcome":if result.is_ok(){1}else{4},"Message":result.err()}))?;
                notify(window,CHANGED,0);
                continue;
            }
            let lease = frontend.frontend_lease.ok_or("缺少活动UI租约")?;
            if !resources.presentation.lock().unwrap().accepts(id,lease) {
                transport.send(&wire::denied(&request, wire::FrontendDenial::StaleLease)?)?;
                if request.upload != 0 { return Err("失效UI不能上传文件".into()); }
                continue;
            }
            match request.admission.route {
                RequestRoute::Detach => {
                    let observed = frontend.observed_wake.ok_or("缺少面板唤醒序号")?;
                    wake.begin_detach(observed)
                        .map_err(|_| "面板关闭序号无效")?;
                    let next = frontend.draft.as_ref().ok_or("缺少面板草稿")?.clone();
                    let compact = next.compact;
                    // This is retained as editor data, never submitted as a device command.
                    *draft.lock().unwrap_or_else(|e| e.into_inner()) = Some(next);
                    resources.release(Some(compact))?;
                    notify(window,CHANGED,0);
                    transport.send(&wire::result(previous, 7))?;
                    return Ok(true);
                }
                RequestRoute::Exit => {
                    let reply = transport.send(&wire::result(previous, 1));
                    notify(window, WM_CLOSE, 0);
                    reply?;
                    return Ok(false);
                }
                RequestRoute::Dispatch => {}
            }
            let payload = if request.upload == 0 {
                None
            } else {
                let mut bytes = vec![0; request.upload];
                let deadline = timer(10000)?;
                transport
                    .io(&deadline)
                    .read_upload(&mut bytes)
                    .map_err(|e| e.to_string())?;
                Some(bytes)
            };
            let reply = if request.admission.operation == 36
                && frontend.application.as_ref().is_some_and(|application| application.action.0 == 7)
            {
                let sent = unsafe {
                    PostMessageW(HWND(window as *mut _), SHOW_MENU, WPARAM(0), LPARAM(0))
                };
                wire::result(previous, if sent.is_ok() { 3 } else { 6 })
            } else {
                wire::dispatch(&client, &request, payload.as_deref())?
            };
            transport.send_state(&client, Some(reply))?;
        }
    })();
    let detached = matches!(result, Ok(true));
    if let Err(error) = &result {
        client.panel_event("resident.panel.connection-failed", json!({"pid":id,"error":error}));
    }
    if !detached {
        let _ = resources.release(None);
        notify(window,CHANGED,0);
    }
    // Keep a successful detach acknowledgement readable until the child exits.
    if detached {
        let _ = wait_exit(&process, GRACE);
    }
    wake.stop();
    signal(&transport.stop);
    if let Some(publisher) = publisher {
        let _ = publisher.join();
    }
    drop(transport);
    if !wait_exit(&process, if detached { 0 } else { GRACE }) && !client.graceful_update_exit() {
        let _ = unsafe { TerminateProcess(handle(&process), 1) };
        let _ = wait_exit(&process, GRACE);
    }
}
pub(super) fn plugin_navigate_frame(destination: u32) -> Value {
    json!({"Version":15,"Kind":5,"Destination":destination})
}

#[cfg(not(feature = "visual-boundary1"))]
fn publish(transport: Arc<Transport>, wake: Arc<PanelWake>, client: Client, updates: Arc<OwnedHandle>, notices: Arc<Mutex<Vec<String>>>, ownership: Arc<Mutex<Presentation>>, draft: Arc<Mutex<Option<transport_contract::PanelDraft>>>, id: u32, initial_presentation: View) {
    let mut delivered_presentation = Some(initial_presentation);
    loop {
        let ready = unsafe {
            WaitForMultipleObjects(&[handle(&transport.stop), handle(&updates)], false, INFINITE)
        };
        if ready.0 != WAIT_OBJECT_0.0 + 1 {
            // Stop has priority when both events are signalled. A wait failure
            // also closes the connection instead of leaving a stranded reader.
            signal(&transport.stop);
            break;
        }
        let view = ownership.lock().unwrap().view(id);
        if view != delivered_presentation {
            if let Some(view) = view {
                let saved = draft.lock().unwrap().clone();
                let saved = draft_json(saved, view.role == Role::Mini);
                let mut frame = json!({"Version":15,"Kind":7,"Presentation":view_json(view)});
                if matches!(view.phase,Phase::Preparing | Phase::Active) {
                    frame["Snapshot"] = wire::snapshot(&client); frame["Draft"] = saved;
                }
                if transport.send(&frame).is_err() { signal(&transport.stop); break; }
                delivered_presentation = Some(view);
            }
        }
        if !view.is_some_and(|v| v.phase == Phase::Active) { continue; }
        if let Some(page) = client.plugins.navigation() {
            if transport
                .send(&plugin_navigate_frame(page))
                .is_err()
            {
                signal(&transport.stop);
                break;
            }
        }
        let state = wake.snapshot();
        if state.flags & CLOSING != 0 {
            continue;
        }
        if state.sequence != state.delivered {
            if transport
                .send(
                    &json!({"Version":15,"Kind":3,"Wake":state.sequence,"WakeTarget":state.target}),
                )
                .is_err()
            {
                signal(&transport.stop);
                break;
            }
            let _ = wake.mark_delivered(state.sequence);
        }
        if transport.send_state(&client, None).is_err() {
            signal(&transport.stop);
            break;
        }
        let pending = std::mem::take(&mut *notices.lock().unwrap());
        for message in pending {
            if transport.send(&json!({"Version":15,"Kind":6,"Message":message})).is_err() {
                signal(&transport.stop);
                return;
            }
        }
    }
}

#[cfg(test)]
mod connection_tests {
    use super::*;

    #[test]
    fn update_notifications_coalesce_and_stop_has_priority() {
        let stop = event(true).unwrap();
        let update = event(false).unwrap();
        signal(&update);
        signal(&update);
        assert!(wait_exit(&update, 0));
        assert!(!wait_exit(&update, 0));
        signal(&update);
        signal(&stop);
        let ready = unsafe { WaitForMultipleObjects(&[handle(&stop), handle(&update)], false, 0) };
        assert_eq!(ready, WAIT_OBJECT_0);
    }

    #[test]
    fn cleanup_releases_stop_and_all_cleanup_observers() {
        let stop = Arc::new(event(true).unwrap());
        let cleaned = Arc::new(event(true).unwrap());
        let marker = Cleanup { cleaned: cleaned.clone(), stop: stop.clone() };
        assert!(!wait_exit(&cleaned, 0));
        drop(marker);
        assert!(wait_exit(&stop, 0));
        // Manual-reset cleanup remains observable by both controller and watcher.
        assert!(wait_exit(&cleaned, 0));
        assert!(wait_exit(&cleaned, 0));
    }

    #[test]
    fn idle_wait_is_released_by_update_without_a_poll_deadline() {
        use std::{sync::mpsc, time::Duration};
        let stop = Arc::new(event(true).unwrap());
        let update = Arc::new(event(false).unwrap());
        let (sender, receiver) = mpsc::channel();
        let waited_stop = stop.clone();
        let waited_update = update.clone();
        let worker = thread::spawn(move || {
            let ready = unsafe {
                WaitForMultipleObjects(&[handle(&waited_stop), handle(&waited_update)], false, INFINITE)
            };
            sender.send(ready.0).unwrap();
        });
        let idle = receiver.recv_timeout(Duration::from_millis(50));
        // Always release the worker before asserting, including the failure path.
        signal(&update);
        let ready = receiver.recv_timeout(Duration::from_secs(2));
        worker.join().unwrap();
        assert!(idle.is_err());
        assert_eq!(ready.unwrap(), WAIT_OBJECT_0.0 + 1);
    }
}

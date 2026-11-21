//! Authenticated WinUI process lifetime. The native owner survives detach;
//! dropping a panel never cancels an admitted hardware transaction.
use super::{
    panel_wire as wire,
    runtime::{Client, Command},
};
use openrevo_core::system::{
    resident_panel, resident_pipe,
    resident_pipe_io::PanelPipeIo,
    resident_request::RequestRoute,
    resident_wake::{PanelWake, CLOSING, PENDING_REOPEN},
};
use serde_json::{json, Value};
use std::{
    os::windows::{
        ffi::OsStrExt,
        fs::MetadataExt,
        io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::PathBuf,
    sync::{Arc, Mutex},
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
        UI::WindowsAndMessaging::{AllowSetForegroundWindow, PostMessageW, WM_CLOSE},
    },
};
pub const CLOSED: u32 = 0x8010;
pub const SHOW_MENU: u32 = 0x8011;
const GRACE: u32 = 5000;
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
    reader: JoinHandle<()>,
    watcher: JoinHandle<()>,
    resources: Arc<PanelResources>,
    cleaned: Arc<OwnedHandle>,
}
pub struct Controller {
    base: PathBuf,
    client: Client,
    draft: Arc<Mutex<Option<Value>>>,
    child: Option<Child>,
    stopping: bool,
}
impl Controller {
    pub fn new(base: PathBuf, client: Client) -> Self {
        Self {
            base,
            client,
            draft: Arc::new(Mutex::new(None)),
            child: None,
            stopping: false,
        }
    }
    pub fn open(&mut self, window: isize, target: u32) -> Result<(), String> {
        if self.stopping {
            return Err("后台正在退出".into());
        }
        // Exit notifications can be queued behind a new tray click. Never raise
        // a dead child, and never join a reader waiting on an admitted command.
        if let Some(id) = self.child.as_ref().filter(|c| wait_exit(&c.process, 0) && wait_exit(&c.cleaned, 0)).map(|c| c.id) {
            self.closed(window, id);
        }
        if let Some(child) = &self.child {
            self.client.panel_event("resident.panel.raise", json!({"pid":child.id,"target":target}));
            child.wake.raise(target).map_err(|_| "面板唤醒序号无效")?;
            signal(&child.updates);
            return Ok(());
        }
        let started = Instant::now();
        let folder = self.base.join("panel-native");
        super::platform::validate_directory(&folder)?;
        let executable = folder.join("Open Revo.exe");
        let metadata =
            std::fs::symlink_metadata(&executable).map_err(|_| "缺少配对的 WinUI 面板")?;
        if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 {
            return Err("面板路径不是普通文件".into());
        }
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
        let (id, process) =
            unsafe { desktop.start(PCWSTR(exe.as_ptr()), PCWSTR(directory.as_ptr()), &pipe_name) }
                .map_err(|e| format!("启动普通权限面板进程：{e}"))?;
        let process = Arc::new(process);
        let mut guard = LaunchGuard(Some(process.clone()));
        let _ = unsafe { AllowSetForegroundWindow(id) };
        let marker = Cleanup {
            cleaned: cleaned.clone(),
            stop: stop.clone(),
        };
        let resources = Arc::new(PanelResources {
            client: self.client.clone(),
            released: Mutex::new(false),
        });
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
        let reader = thread::Builder::new()
            .name("OpenRevo.Panel.Reader".into())
            .spawn(move || {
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
                    id,
                    session,
                    window,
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
        self.child = Some(Child {
            id,
            process,
            stop,
            wake,
            updates,
            reader,
            watcher,
            resources,
            cleaned,
        });
        guard.0.take();
        Ok(())
    }
    pub fn signal_snapshot(&self) {
        if let Some(child) = &self.child {
            signal(&child.updates);
        }
    }
    pub fn closed(&mut self, window: isize, id: u32) {
        if self
            .child
            .as_ref()
            .is_none_or(|c| c.id != id || !wait_exit(&c.process, 0) || !wait_exit(&c.cleaned, 0))
        {
            return;
        }
        let child = self.child.take().unwrap();
        let _ = child.resources.release(None);
        let snapshot = child.wake.snapshot();
        self.client.panel_event("resident.panel.exited", json!({"pid":id}));
        // Cleanup is complete; the workers own their handles until they return.
        // Never join them on the tray/UI thread.
        drop(child);
        if !self.stopping && snapshot.flags & PENDING_REOPEN != 0 {
            let _ = self.open(window, snapshot.target);
        }
    }
    pub fn begin_stop(&mut self) {
        self.stopping = true;
        if let Some(child) = &self.child {
            child.wake.stop();
            signal(&child.stop);
        }
    }
    pub fn finish(&mut self) -> Result<(), String> {
        self.begin_stop();
        if let Some(child) = self.child.take() {
            if !wait_exit(&child.process, GRACE) {
                let _ = unsafe { TerminateProcess(handle(&child.process), 1) };
            }
            if !wait_exit(&child.process, GRACE) {
                return Err("未确认本后台启动的面板已经退出".into());
            }
            let _ = child.reader.join();
            let _ = child.watcher.join();
        }
        Ok(())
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
}
impl PanelResources {
    fn release(&self, compact: Option<bool>) -> Result<(), String> {
        let mut released = self.released.lock().unwrap_or_else(|e| e.into_inner());
        if *released { return Ok(()); }
        // Every exit path shares this latch: an old reader completing later
        // must never clear the new panel's demand or revoke its plugin views.
        *released = true;
        self.client.stop_panel_sampling();
        self.client.plugins.close_views();
        match self.client.submit(Command::FinishPanelDetach(compact), true) {
            Ok(_pending) => {
                // This is a handoff acknowledgement. Completion (including
                // LastMini persistence failures) is recorded by the actor.
                self.client.panel_event("resident.panel-detach.queued", json!({"compact":compact}));
                Ok(())
            }
            Err(receipt) => {
                self.client.panel_event("resident.panel-detach.failed", json!(receipt));
                Err("后台未受理面板资源交接".into())
            }
        }
    }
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
        self.write_frame(frame, &mut last_snapshot)
    }
    fn send_state(&self, client: &Client, receipt: Option<Value>) -> Result<(), String> {
        let mut last_snapshot = self.write.lock().map_err(|_| "面板发送锁异常")?;
        let current = last_snapshot.is_some_and(|sent| sent >= client.snapshot_revision());
        if current && receipt.is_none() { return Ok(()); }
        let mut frame = receipt.unwrap_or_else(|| json!({"Version":15,"Kind":2}));
        // Only omit state already sent successfully on this connection. The
        // paired reader retains it independently of UI Dispatcher progress.
        if !current {
            frame["Snapshot"] = wire::snapshot(client);
        }
        self.write_frame(&frame, &mut last_snapshot)
    }
    fn write_frame(&self, frame: &Value, last_snapshot: &mut Option<u64>) -> Result<(), String> {
        let bytes = serde_json::to_vec(frame).map_err(|e| e.to_string())?;
        let cancel = timer(5000)?;
        self.io(&cancel)
            .write_frame(&bytes)
            .map_err(|e| e.to_string())?;
        if let Some(revision) = frame["Snapshot"]["Revision"].as_u64() {
            *last_snapshot = Some(last_snapshot.map_or(revision, |sent| sent.max(revision)));
        }
        Ok(())
    }
}
#[allow(clippy::too_many_arguments)]
fn run(
    transport: Arc<Transport>,
    cancel: OwnedHandle,
    process: Arc<OwnedHandle>,
    wake: Arc<PanelWake>,
    client: Client,
    resources: Arc<PanelResources>,
    draft: Arc<Mutex<Option<Value>>>,
    updates: Arc<OwnedHandle>,
    id: u32,
    session: u32,
    window: isize,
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
        let mut initial_draft = draft
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_else(|| json!({}));
        let remembered = initial_draft["Compact"].as_bool();
        initial_draft["Compact"] = json!(wire::wake_compact(&client, remembered));
        transport.send(&json!({"Version":15,"Kind":1,"Snapshot":wire::snapshot(&client),"Draft":initial_draft,"Wake":initial.sequence,"WakeTarget":initial.target}))?;
        wake.mark_delivered(initial.sequence)
            .map_err(|_| "初始唤醒序号无效")?;
        let outbound = transport.clone();
        let wake_out = wake.clone();
        let client_out = client.clone();
        signal(&updates);
        publisher = Some(
            thread::Builder::new()
                .name("OpenRevo.Panel.Writer".into())
                .spawn(move || publish(outbound, wake_out, client_out, updates))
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
            match request.admission.route {
                RequestRoute::Detach => {
                    let observed = request.document["ObservedWake"]
                        .as_i64()
                        .ok_or("缺少面板唤醒序号")?;
                    wake.begin_detach(observed)
                        .map_err(|_| "面板关闭序号无效")?;
                    let next = request.document["Draft"].clone();
                    let compact = next["Compact"].as_bool().unwrap_or(false);
                    // This is retained as editor data, never submitted as a device command.
                    *draft.lock().unwrap_or_else(|e| e.into_inner()) = Some(next);
                    resources.release(Some(compact))?;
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
                && request.document["Application"]["Action"] == 7
            {
                let sent = unsafe {
                    PostMessageW(HWND(window as *mut _), SHOW_MENU, WPARAM(0), LPARAM(0))
                };
                wire::result(previous, if sent.is_ok() { 3 } else { 6 })
            } else {
                wire::dispatch(&client, &request, payload.as_deref())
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
    if !wait_exit(&process, if detached { 0 } else { GRACE }) {
        let _ = unsafe { TerminateProcess(handle(&process), 1) };
        let _ = wait_exit(&process, GRACE);
    }
}
fn publish(transport: Arc<Transport>, wake: Arc<PanelWake>, client: Client, updates: Arc<OwnedHandle>) {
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
        if let Some(page) = client.plugins.navigation() {
            if transport
                .send(&json!({"Version":15,"Kind":5,"Destination":page}))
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

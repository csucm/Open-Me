//! Candidate-only authenticated connection adapter. Reuses the original pipe,
//! owned-child cleanup and sole actor; no process/window operation runs at build.
use super::super::panel_presentation::{
    prepare_atomic_delivery, AdmissionGuard, EofGuard, Outbound,
};
use super::*;
use crate::visual_contract as vc;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BusinessState { Idle, InFlight(i64), Closed }

struct BusinessAdmission {
    state: Mutex<BusinessState>,
    closed: AtomicBool,
}
impl Default for BusinessAdmission {
    fn default() -> Self {
        Self { state: Mutex::new(BusinessState::Idle), closed: AtomicBool::new(false) }
    }
}
struct Publishing<'a> {
    state: std::sync::MutexGuard<'a, BusinessState>,
    admission: &'a BusinessAdmission,
    complete: bool,
}
impl Drop for Publishing<'_> {
    fn drop(&mut self) {
        if !self.complete {
            self.admission.closed.store(true, Ordering::Release);
            *self.state = BusinessState::Closed;
        }
    }
}
impl BusinessAdmission {
    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = BusinessState::Closed;
    }
    fn admit(&self, id: i64, closing: impl FnOnce() -> Result<bool, String>) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|_| {
            self.closed.store(true, Ordering::Release);
            "业务准入锁异常".to_owned()
        })?;
        let stopped = closing();
        if self.closed.load(Ordering::Acquire) || !matches!(&stopped, Ok(false)) {
            self.closed.store(true, Ordering::Release);
            *state = BusinessState::Closed;
            return Err(stopped.err().unwrap_or_else(|| "业务连接已关闭".into()));
        }
        if *state != BusinessState::Idle {
            return Err("旧Result未完成前不允许第二业务根".into());
        }
        *state = BusinessState::InFlight(id);
        Ok(())
    }
    fn publish(
        &self, id: i64, terminal: bool,
        closing: impl Fn() -> Result<bool, String>,
        send: impl FnOnce() -> Result<(), String>,
        commit: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let state = self.state.lock().map_err(|_| {
            self.closed.store(true, Ordering::Release);
            "业务发布锁异常".to_owned()
        })?;
        let mut held = Publishing { state, admission: self, complete: false };
        if self.closed.load(Ordering::Acquire) || closing()? || *held.state != BusinessState::InFlight(id) {
            return Err("Result不属于当前可写业务根".into());
        }
        if terminal {
            // Seal business admission, but keep transport alive for its final Result.
            self.closed.store(true, Ordering::Release);
            *held.state = BusinessState::Closed;
        }
        send()?;
        if !terminal {
            if self.closed.load(Ordering::Acquire) || closing()? {
                return Err("Result提交前连接已关闭".into());
            }
            commit()?;
            *held.state = BusinessState::Idle;
        }
        held.complete = true;
        Ok(())
    }
}

struct ConnectionExit {
    transport: Arc<Transport>,
    resources: Arc<PanelResources>,
    admission: Arc<BusinessAdmission>,
}
impl Drop for ConnectionExit {
    fn drop(&mut self) {
        // Break a blocked send BEFORE waiting for its admission guard.
        self.resources.cancellation.close();
        signal(&self.transport.stop);
        self.admission.close();
        signal(&self.resources.business_wake);
    }
}
fn business_closing(resources: &PanelResources, transport: &Transport) -> Result<bool, String> {
    if resources.cancellation.closed.load(Ordering::Acquire) || wait_exit(&transport.stop, 0) {
        return Ok(true);
    }
    Ok(resources.presentation.lock().map_err(|_| "UI状态锁异常")?.closing(resources.id))
}

#[cfg(test)]
#[path = "panel_visual_io_pre_t1_checks.rs"]
mod pre_t1_checks;

#[derive(Default)]
pub(super) struct Cancellation {
    closed: AtomicBool,
    pending: Mutex<Option<Arc<AtomicBool>>>,
}
impl Cancellation {
    pub(super) fn close(&self) {
        self.closed.store(true, Ordering::Release);
        if let Some(flag) = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            flag.store(true, Ordering::Release);
        }
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct FileTime {
    low: u32,
    high: u32,
}
impl FileTime {
    fn ticks(self) -> u64 {
        (u64::from(self.high) << 32) | u64::from(self.low)
    }
}
#[link(name = "kernel32")]
extern "system" {
    fn QueryPerformanceCounter(value: *mut i64) -> i32;
    fn QueryPerformanceFrequency(value: *mut i64) -> i32;
    fn GetProcessTimes(
        process: isize,
        creation: *mut FileTime,
        exit: *mut FileTime,
        kernel: *mut FileTime,
        user: *mut FileTime,
    ) -> i32;
    fn OpenThread(access: u32, inherit: i32, id: u32) -> isize;
    fn GetProcessIdOfThread(thread: isize) -> u32;
    fn GetCurrentThreadId() -> u32;
}
#[link(name = "user32")]
extern "system" {
    fn GetThreadDesktop(thread: u32) -> isize;
    fn GetProcessWindowStation() -> isize;
    fn GetUserObjectInformationW(
        object: isize,
        index: i32,
        data: *mut u16,
        bytes: u32,
        needed: *mut u32,
    ) -> i32;
    fn OpenDesktopW(name: *const u16, flags: u32, inherit: i32, access: u32) -> isize;
    fn CloseDesktop(desktop: isize) -> i32;
    fn EnumDesktopWindows(
        desktop: isize,
        callback: unsafe extern "system" fn(isize, isize) -> i32,
        context: isize,
    ) -> i32;
    fn IsWindow(window: isize) -> i32;
    fn IsWindowVisible(window: isize) -> i32;
    fn GetWindowThreadProcessId(window: isize, pid: *mut u32) -> u32;
    fn GetAncestor(window: isize, flags: u32) -> isize;
    fn GetWindow(window: isize, command: u32) -> isize;
}
pub(super) fn stamp() -> Result<(i64, i64), String> {
    let (mut q, mut f) = (0, 0);
    if unsafe { QueryPerformanceCounter(&mut q) } == 0
        || unsafe { QueryPerformanceFrequency(&mut f) } == 0
        || q < 0
        || f <= 0
    {
        return Err("读取机器QPC失败".into());
    }
    Ok((q, f))
}
fn object_name(object: isize) -> Result<Vec<u16>, String> {
    let mut name = [0u16; 256];
    let mut needed = 0;
    if object == 0
        || unsafe { GetUserObjectInformationW(object, 2, name.as_mut_ptr(), 512, &mut needed) } == 0
        || needed == 0
        || needed > 512
    {
        return Err("桌面对象名称无法完整核验".into());
    }
    let end = name
        .iter()
        .position(|c| *c == 0)
        .ok_or("桌面名称无终止符")?;
    if end == 0 {
        return Err("桌面对象名称为空".into());
    }
    Ok(name[..=end].to_vec())
}
pub(super) struct LaunchDesktop {
    desktop: isize,
    station_name: Vec<u16>,
}
// This read-only USER desktop handle is owned by this connection and is only
// queried on workers; no SetThreadDesktop/SetProcessWindowStation is performed.
unsafe impl Send for LaunchDesktop {}
unsafe impl Sync for LaunchDesktop {}
impl Drop for LaunchDesktop {
    fn drop(&mut self) {
        unsafe {
            CloseDesktop(self.desktop);
        }
    }
}
impl LaunchDesktop {
    pub(super) fn capture() -> Result<Self, String> {
        let station_name = object_name(unsafe { GetProcessWindowStation() })?;
        let name = object_name(unsafe { GetThreadDesktop(GetCurrentThreadId()) })?;
        let desktop = unsafe { OpenDesktopW(name.as_ptr(), 0, 0, 1) };
        if desktop == 0 {
            return Err("无法保留启动桌面的只读句柄".into());
        }
        Ok(Self {
            desktop,
            station_name,
        })
    }
}
pub(super) struct LaunchIdentity {
    desktop: LaunchDesktop,
    pid: u32,
    creation: u64,
    registered_thread: Mutex<Option<OwnedHandle>>,
    registered_body: Mutex<Option<Arc<vc::RegisterWindowBody>>>,
}
impl LaunchIdentity {
    pub(super) fn bind(
        desktop: LaunchDesktop,
        process: &OwnedHandle,
        pid: u32,
    ) -> Result<Self, String> {
        let (mut creation, mut exit, mut kernel, mut user) = (
            FileTime::default(),
            FileTime::default(),
            FileTime::default(),
            FileTime::default(),
        );
        if unsafe {
            GetProcessTimes(
                process.as_raw_handle() as isize,
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user,
            )
        } == 0
        {
            return Err("读取持有进程创建时间失败".into());
        }
        Ok(Self {
            desktop,
            pid,
            creation: creation.ticks(),
            registered_thread: Mutex::new(None),
            registered_body: Mutex::new(None),
        })
    }
    fn register(&self, process: &OwnedHandle, body: &vc::RegisterWindowBody) -> Result<(), String> {
        if wait_exit(process, 0)
            || body.process_creation_file_time != self.creation
            || body.adapter_generation != 1
        {
            return Err("注册创建进程身份失效".into());
        }
        let window = isize::try_from(body.window_bits).map_err(|_| "窗口句柄宽度溢出")?;
        let mut pid = 0;
        let thread = unsafe { GetWindowThreadProcessId(window, &mut pid) };
        if unsafe { IsWindow(window) } == 0
            || pid != self.pid
            || thread != body.thread_id
            || unsafe { GetAncestor(window, 2) } != window
        {
            return Err("注册不是所持进程的根窗口".into());
        }
        let owner = unsafe { GetWindow(window, 4) };
        if owner != 0 {
            let mut owner_pid = 0;
            unsafe {
                GetWindowThreadProcessId(owner, &mut owner_pid);
            }
            if owner_pid != self.pid {
                return Err("注册根存在跨进程owner".into());
            }
        }
        let raw = unsafe { OpenThread(0x0010_0800, 0, thread) };
        if raw == 0 {
            return Err("无法持有注册thread".into());
        }
        let thread_handle = unsafe { OwnedHandle::from_raw_handle(raw as *mut _) };
        if unsafe { GetProcessIdOfThread(raw) } != self.pid || wait_exit(&thread_handle, 0) {
            return Err("注册thread身份不符或已退出".into());
        }
        // A name comparison alone does NOT establish the window station.
        // Membership of this exact root in our retained launch desktop does.
        struct Search {
            window: isize,
            found: bool,
        }
        unsafe extern "system" fn find(window: isize, context: isize) -> i32 {
            let search = &mut *(context as *mut Search);
            if window == search.window {
                search.found = true;
                0
            } else {
                1
            }
        }
        let mut search = Search {
            window,
            found: false,
        };
        let completed = unsafe {
            EnumDesktopWindows(
                self.desktop.desktop,
                find,
                &mut search as *mut Search as isize,
            )
        };
        if !search.found {
            return Err(if completed == 0 {
                "启动desktop成员查验失败"
            } else {
                "注册根不属于所持启动desktop"
            }
            .into());
        }
        let _reported_desktop = object_name(unsafe { GetThreadDesktop(thread) })?;
        if self.desktop.station_name.is_empty() {
            return Err("启动windowstation身份缺失".into());
        }
        // Recheck after USER queries; HWND ABA within an honest same-process
        // adapter remains the explicit B1 limitation, not a claimed OS guarantee.
        let mut current_pid = 0;
        if unsafe { GetWindowThreadProcessId(window, &mut current_pid) } != thread
            || current_pid != self.pid
            || wait_exit(process, 0)
            || wait_exit(&thread_handle, 0)
        {
            return Err("注册查询期间窗口或thread已失效".into());
        }
        let mut held = self
            .registered_thread
            .lock()
            .map_err(|_| "注册thread锁异常")?;
        if held.as_ref().is_some_and(|old| wait_exit(old, 0)) {
            return Err("原注册thread已结束，不允许同连接换代".into());
        }
        if held.is_none() {
            *held = Some(thread_handle);
        }
        let mut root = self.registered_body.lock().map_err(|_| "注册根锁异常")?;
        if root.is_none() {
            *root = Some(Arc::new(body.clone()));
        }
        Ok(())
    }
    fn hidden_registered(&self, process: &OwnedHandle) -> bool {
        if wait_exit(process, 0) {
            return true;
        }
        self.registered_body
            .lock()
            .ok()
            .and_then(|body| body.clone())
            .is_some_and(|body| self.hidden(process, &body))
    }
    fn hidden(&self, process: &OwnedHandle, body: &vc::RegisterWindowBody) -> bool {
        if wait_exit(process, 0) {
            return true;
        }
        let Ok(window) = isize::try_from(body.window_bits) else {
            return false;
        };
        if unsafe { IsWindow(window) } == 0 {
            return true;
        }
        let mut pid = 0;
        let thread = unsafe { GetWindowThreadProcessId(window, &mut pid) };
        if pid != self.pid || thread != body.thread_id {
            return true;
        }
        unsafe { IsWindowVisible(window) == 0 }
    }
}

struct Job {
    request: wire::Request,
    upload: Option<Vec<u8>>,
}
fn stamped(resources: &PanelResources) -> Result<(), String> {
    let (q, f) = stamp()?;
    resources
        .presentation
        .lock()
        .map_err(|_| "UI状态锁异常")?
        .stamp(q, f)
        .map_err(str::to_owned)
}
fn changed(resources: &PanelResources, updates: &OwnedHandle, window: isize) {
    signal(updates);
    signal(&resources.business_wake);
    notify(window, CHANGED, 0);
}
fn send_serialized<T: serde::Serialize>(
    transport: &Transport,
    value: &T,
    revision: Option<u64>,
) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    vc::decode_frame(&bytes).map_err(|_| "候选输出不符合已冻结C1契约")?;
    let mut water = transport.write.lock().map_err(|_| "面板发送锁异常")?;
    let result = transport.write_prepared(
        &[PreparedFrame {
            bytes,
            snapshot_revision: revision,
        }],
        &mut water,
    );
    if result.is_err() {
        signal(&transport.stop);
    }
    result
}
fn snapshot_frame(transport: &Transport, snapshot: &Value) -> Result<(), String> {
    #[derive(serde::Serialize)]
    struct Frame<'a> {
        #[serde(rename = "Version")]
        version: i32,
        #[serde(rename = "Kind")]
        kind: i32,
        #[serde(rename = "Snapshot")]
        snapshot: &'a Value,
    }
    send_serialized(
        transport,
        &Frame {
            version: 15,
            kind: 2,
            snapshot,
        },
        snapshot["Revision"].as_u64(),
    )
}
fn context_frame(
    transport: &Transport,
    context: &super::super::panel_presentation::Context,
    generation: i64,
) -> Result<(), String> {
    #[derive(serde::Serialize)]
    struct Frame<'a> {
        #[serde(rename = "Version")]
        version: i32,
        #[serde(rename = "Kind")]
        kind: i32,
        #[serde(rename = "ConnectionGeneration")]
        generation: i64,
        #[serde(rename = "Epoch")]
        epoch: i64,
        #[serde(rename = "ContextSeq")]
        seq: i64,
        #[serde(rename = "Snapshot")]
        snapshot: &'a Value,
        #[serde(rename = "Draft")]
        draft: &'a transport_contract::PanelDraft,
    }
    send_serialized(
        transport,
        &Frame {
            version: 15,
            kind: 8,
            generation,
            epoch: context.epoch,
            seq: context.seq,
            snapshot: &context.snapshot,
            draft: &context.draft,
        },
        context.snapshot["Revision"].as_u64(),
    )
}
fn selected_draft(
    saved: Option<Arc<transport_contract::PanelDraft>>,
    role: Role,
) -> Result<Arc<transport_contract::PanelDraft>, String> {
    let compact = role == Role::Mini;
    match saved {
        Some(draft) if draft.compact == compact => Ok(draft),
        Some(draft) => {
            let mut draft = (*draft).clone();
            draft.compact = compact;
            Ok(Arc::new(draft))
        }
        None => serde_json::from_value(json!({"Compact":compact}))
            .map(Arc::new)
            .map_err(|e| e.to_string()),
    }
}

// All native release work runs on an existing fixed per-connection worker,
// outside both presentation and transport locks. The guard settles every exit.
fn admit(
    resources: &Arc<PanelResources>,
    draft: &Arc<Mutex<SavedDraft>>,
    updates: &OwnedHandle,
    window: isize,
) -> Result<(), String> {
    stamped(resources)?;
    let snapshot = Arc::new(wire::snapshot(&resources.client));
    let reserved = resources
        .presentation
        .lock()
        .map_err(|_| "UI状态锁异常")?
        .reserve_admission(snapshot)
        .map_err(str::to_owned)?;
    let Some((key, argument, release_required)) = reserved else {
        return Ok(());
    };
    let mut guard = AdmissionGuard::new(resources.presentation.clone(), key);
    let accepted = if release_required && key.source.is_some() {
        release_active(&resources.client, argument).is_ok()
    } else {
        true
    };
    let snapshot = Arc::new(wire::snapshot(&resources.client));
    let (q, f) = stamp()?;
    let result = {
        let mut state = resources.presentation.lock().map_err(|_| "UI状态锁异常")?;
        state.stamp(q, f).map_err(str::to_owned)?;
        state
            .finish_admission(key, accepted, snapshot, now_ms())
            .map_err(str::to_owned)?
    };
    guard.disarm();
    if let Some(saved) = result {
        *draft.lock().map_err(|_| "草稿锁异常")? = Some(saved);
    }
    changed(resources, updates, window);
    Ok(())
}
pub(super) fn request_release(
    resources: &PanelResources,
    compact: Option<bool>,
) -> Result<(), String> {
    let mut requested = resources
        .release_request
        .lock()
        .map_err(|_| "清理请求锁异常")?;
    if requested.is_none() {
        *requested = Some(compact);
    }
    drop(requested);
    signal(&resources.business_wake);
    Ok(())
}
fn release_once(resources: &PanelResources, compact: Option<bool>) -> Result<(), String> {
    let generation = resources.generation;
    let mut released = resources.released.lock().map_err(|_| "清理一次锁异常")?;
    if *released {
        return Ok(());
    }
    *released = true;
    drop(released);
    let claim = resources
        .presentation
        .lock()
        .map_err(|_| "UI状态锁异常")?
        .claim_eof_release(resources.id, generation, compact);
    if claim {
        let mut guard = EofGuard::new(resources.presentation.clone(), resources.id, generation);
        let accepted = release_active(&resources.client, compact).is_ok();
        resources
            .presentation
            .lock()
            .map_err(|_| "UI状态锁异常")?
            .eof_release_finished(resources.id, generation, accepted);
        guard.disarm();
        if !accepted {
            return Err("原面板资源交接未受理".into());
        }
    }
    Ok(())
}

fn worker(
    transport: Arc<Transport>,
    cancel: Arc<OwnedHandle>,
    resources: Arc<PanelResources>,
    draft: Arc<Mutex<SavedDraft>>,
    updates: Arc<OwnedHandle>,
    wake: Arc<PanelWake>,
    jobs: mpsc::Receiver<Job>,
    busy: Arc<BusinessAdmission>,
    detached: Arc<AtomicBool>,
    window: isize,
    _cleanup: Cleanup,
) {
    let _exit = ConnectionExit { transport: transport.clone(), resources: resources.clone(), admission: busy.clone() };
    let client = &resources.client;
    loop {
        let item = jobs.try_recv();
        let empty = matches!(&item, Err(mpsc::TryRecvError::Empty));
        let disconnected = matches!(&item, Err(mpsc::TryRecvError::Disconnected));
        if let Ok(mut job) = item {
            let id = job.request.admission.id;
            let result = (|| -> Result<bool, String> {
                let frontend = job.request.frontend.as_ref().ok_or("缺少原业务请求")?;
                if job.request.admission.operation == 37 {
                    let command = frontend.frontend.as_ref().ok_or("缺少UI交接动作")?;
                    let epoch = command.epoch;
                    let action = command.action.0;
                    let target = command.target.map(|v| v.0 as u32);
                    // Ready and visual Switch must never be replayed as business
                    // shortcuts in the new profile. Ordinary Switch remains.
                    stamped(&resources)?;
                    let mut state = resources.presentation.lock().map_err(|_| "UI状态锁异常")?;
                    let old_len = state.outbox_len(resources.id);
                    let operation = match action {
                        1 => Err("新profile只由ContentPrepared执行Ready".into()),
                        2 => {
                            let mut saved = job
                                .request
                                .frontend
                                .as_mut()
                                .and_then(|r| r.draft.take())
                                .ok_or("缺少Yielded草稿")?;
                            let compact = state.transfer_target_compact().ok_or("没有目的角色")?;
                            saved.compact = compact;
                            state
                                .yielded(
                                    resources.id,
                                    epoch,
                                    id,
                                    Arc::new(saved),
                                    Arc::new(wire::snapshot(client)),
                                )
                                .map_err(str::to_owned)
                        }
                        3 => {
                            let lease = frontend.frontend_lease.ok_or("缺少活动租约")?;
                            if !state.accepts(resources.id, lease)
                                || state.view(resources.id).is_none_or(|v| v.epoch != epoch)
                            {
                                Err("非当前UI不能请求交接".into())
                            } else {
                                let target = target.ok_or("缺少原完整Target")?;
                                match state.queue_intent(target, true) {
                                    Ok(()) => {
                                        state.bind_intent_result(resources.id, id);
                                        Ok(())
                                    }
                                    Err(error) => Err(error.to_owned()),
                                }
                            }
                        }
                        _ => Err("未知UI交接动作".into()),
                    };
                    let reply = json!({"Version":15,"Kind":4,"RequestId":id,"Outcome":if operation.is_ok(){1}else{4},"Message":operation.err()});
                    state
                        .result_before_new(resources.id, old_len, Arc::new(reply))
                        .map_err(str::to_owned)?;
                    drop(state);
                    changed(&resources, &updates, window);
                    return Ok(false);
                }
                match job.request.admission.route {
                    RequestRoute::Detach => {
                        let observed = frontend.observed_wake.ok_or("缺少唤醒序号")?;
                        wake.begin_detach(observed)
                            .map_err(|_| "面板关闭序号无效")?;
                        let saved = job
                            .request
                            .frontend
                            .as_mut()
                            .and_then(|r| r.draft.take())
                            .ok_or("缺少关闭草稿")?;
                        let compact = saved.compact;
                        *draft.lock().map_err(|_| "草稿锁异常")? = Some(Arc::new(saved));
                        resources
                            .presentation
                            .lock()
                            .map_err(|_| "UI状态锁异常")?
                            .begin_detach();
                        release_once(&resources, Some(compact))?;
                        let reply = busy.publish(id, true, || business_closing(&resources, &transport),
                            || transport.send(&wire::result(id, 7)), || Ok(()));
                        let intent = {
                            let mut state =
                                resources.presentation.lock().map_err(|_| "UI状态锁异常")?;
                            state.detach_all();
                            state.take_intent()
                        };
                        if let Some(intent) = intent {
                            notify(window, SWITCH, intent.target);
                        }
                        detached.store(reply.is_ok(), Ordering::Release);
                        signal(&cancel);
                        notify(window, CHANGED, 0);
                        reply?;
                        return Ok(true);
                    }
                    RequestRoute::Exit => {
                        let reply = busy.publish(id, true, || business_closing(&resources, &transport),
                            || transport.send(&wire::result(id, 1)), || Ok(()));
                        notify(window, WM_CLOSE, 0);
                        signal(&cancel);
                        reply?;
                        return Ok(true);
                    }
                    RequestRoute::Dispatch => {}
                }
                let reply = if job.request.admission.operation == 36
                    && frontend
                        .application
                        .as_ref()
                        .is_some_and(|a| a.action.0 == 7)
                {
                    let sent = unsafe {
                        PostMessageW(HWND(window as *mut _), SHOW_MENU, WPARAM(0), LPARAM(0))
                    };
                    wire::result(id, if sent.is_ok() { 3 } else { 6 })
                } else {
                    wire::dispatch_candidate(
                        client,
                        &job.request,
                        job.upload.as_deref(),
                        &resources.cancellation.closed,
                        &resources.cancellation.pending,
                    )?
                };
                resources
                    .presentation
                    .lock()
                    .map_err(|_| "UI状态锁异常")?
                    .push(resources.id, Outbound::Result(Arc::new(reply)))
                    .map_err(str::to_owned)?;
                changed(&resources, &updates, window);
                Ok(false)
            })();
            match result {
                Ok(true) => break,
                Ok(false) => {}
                Err(error) => {
                    client.panel_event(
                        "resident.panel.candidate-business-failed",
                        json!({"pid":resources.id,"requestId":id,"error":error}),
                    );
                    signal(&transport.stop);
                    resources.cancellation.close();
                    busy.close();
                    break;
                }
            }
        } else if disconnected {
            break;
        }
        if let Err(error) = admit(&resources, &draft, &updates, window) {
            client.panel_event(
                "resident.panel.candidate-admission-failed",
                json!({"pid":resources.id,"error":error}),
            );
            signal(&transport.stop);
            break;
        }
        let intent = {
            let mut state = resources
                .presentation
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(saved) = state.take_restored_draft() {
                *draft.lock().unwrap_or_else(|e| e.into_inner()) = Some(saved);
            }
            state.take_intent()
        };
        if let Some(intent) = intent {
            if unsafe {
                PostMessageW(
                    HWND(window as *mut _),
                    SWITCH,
                    WPARAM(intent.target as usize),
                    LPARAM(0),
                )
            }
            .is_err()
            {
                signal(&transport.stop);
                break;
            }
        }
        if wait_exit(&transport.stop, 0) {
            break;
        }
        if empty {
            let handles = [handle(&transport.stop), handle(&resources.business_wake)];
            let _ = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
        }
    }
    // This fixed worker reaches here only after the original Pending wait or
    // close_views returned. EOF never cancels/replays an admitted transaction.
    let compact = resources
        .release_request
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .flatten();
    let _ = release_once(&resources, compact);
    resources
        .presentation
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(resources.id, now_ms());
    notify(window, CHANGED, 0);
}

fn writer(
    transport: Arc<Transport>,
    resources: Arc<PanelResources>,
    draft: Arc<Mutex<SavedDraft>>,
    updates: Arc<OwnedHandle>,
    wake: Arc<PanelWake>,
    notices: Arc<Mutex<Vec<String>>>,
    process: Arc<OwnedHandle>,
    busy: Arc<BusinessAdmission>,
    generation: i64,
    window: isize,
) {
    let _exit = ConnectionExit { transport: transport.clone(), resources: resources.clone(), admission: busy.clone() };
    let outcome = (|| -> Result<(), String> {
        loop {
            let handles = [handle(&transport.stop), handle(&updates)];
            let ready = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
            if ready.0 != WAIT_OBJECT_0.0 + 1 {
                break;
            }
            stamped(&resources)?;
            let (restored, ready) = {
                let saved = draft.lock().map_err(|_| "草稿锁异常")?.clone();
                let mut state = resources.presentation.lock().map_err(|_| "UI状态锁异常")?;
                if state.closing(resources.id) {
                    break;
                }
                let restored = state.expire(now_ms());
                let ready = (|| -> Result<bool, String> {
                    if state.closing(resources.id) {
                        return Ok(false);
                    }
                    state
                        .observe_snapshot(&wire::snapshot(&resources.client))
                        .map_err(str::to_owned)?;
                    if let Some(view) = state
                        .view(resources.id)
                        .filter(|v| v.phase == Phase::Preparing)
                    {
                        let saved = selected_draft(saved, view.role)?;
                        state
                            .context_for_epoch(
                                resources.id,
                                Arc::new(wire::snapshot(&resources.client)),
                                saved,
                            )
                            .map_err(str::to_owned)?;
                    }
                    Ok(true)
                })();
                (restored, ready)
            };
            if restored {
                // The other writer may only be waiting on its own updates event.
                notify(window, CHANGED, 0);
            }
            if !ready? {
                break;
            }
            let mut close_after = false;
            loop {
                let next = resources
                    .presentation
                    .lock()
                    .map_err(|_| "UI状态锁异常")?
                    .pop(resources.id);
                let Some(next) = next else {
                    break;
                };
                match next {
                    Outbound::Atomic(frame) | Outbound::PreparationEcho(frame) => {
                        let mut frame =
                            Arc::try_unwrap(frame).map_err(|_| "原子帧存在意外共享写者")?;
                        let (q, _) = stamp()?;
                        let endpoint = resources
                            .presentation
                            .lock()
                            .map_err(|_| "UI状态锁异常")?
                            .endpoint();
                        let (prepared, closes) = prepare_atomic_delivery(frame, q, endpoint);
                        frame = prepared;
                        close_after |= closes;
                        transport.send(&frame)?;
                    }
                    Outbound::Context(context) => context_frame(&transport, &context, generation)?,
                    Outbound::Snapshot(snapshot) => snapshot_frame(&transport, &snapshot)?,
                    Outbound::Result(reply) => {
                        let reply = Arc::try_unwrap(reply).map_err(|_| "Result存在意外共享写者")?;
                        let id = reply["RequestId"].as_i64().ok_or("Result缺少Id")?;
                        busy.publish(id, false, || business_closing(&resources, &transport),
                            || transport.send_state(&resources.client, Some(reply)), || {
                                let mut state = resources.presentation.lock().map_err(|_| "UI状态锁异常")?;
                                if state.closing(resources.id) || resources.cancellation.closed.load(Ordering::Acquire)
                                    || wait_exit(&transport.stop, 0) { return Err("Result提交时连接已关闭".into()); }
                                state.result_committed(resources.id, id);
                                Ok(())
                            })?;
                        signal(&resources.business_wake);
                        notify(window, CHANGED, 0);
                    }
                    Outbound::Other(frame) => transport.send(&frame)?,
                }
            }
            let (q, _) = stamp()?;
            let drain = resources
                .presentation
                .lock()
                .map_err(|_| "UI状态锁异常")?
                .draining()
                .filter(|d| d.pid == resources.id && d.generation == generation);
            if let Some(drain) = drain {
                let body = resources
                    .presentation
                    .lock()
                    .map_err(|_| "UI状态锁异常")?
                    .registration_body(resources.id);
                if let Some(body) = body.filter(|_| {
                    drain.terminal_reported || q >= drain.deadline || wait_exit(&process, 0)
                }) {
                    if resources.launch.hidden(&process, &body) {
                        resources
                            .presentation
                            .lock()
                            .map_err(|_| "UI状态锁异常")?
                            .confirm_hidden(resources.id, generation, true);
                        close_after = true;
                        notify(window, CHANGED, 0);
                    }
                }
                if q >= drain.deadline {
                    close_after = true;
                }
            }
            if close_after {
                signal(&transport.stop);
                break;
            }
            let active = resources
                .presentation
                .lock()
                .map_err(|_| "UI状态锁异常")?
                .view(resources.id)
                .is_some_and(|v| v.phase == Phase::Active);
            if active {
                let observed = wake.snapshot();
                if observed.flags & CLOSING == 0 {
                    if observed.sequence != observed.delivered {
                        transport.send(&json!({"Version":15,"Kind":3,"Wake":observed.sequence,"WakeTarget":observed.target}))?;
                        wake.mark_delivered(observed.sequence)
                            .map_err(|_| "唤醒序号失效")?;
                    }
                    if let Some(page) = resources.client.plugins.navigation() {
                        transport.send(&plugin_navigate_frame(page))?;
                    }
                    transport.send_state(&resources.client, None)?;
                    for message in std::mem::take(&mut *notices.lock().map_err(|_| "通知锁异常")?)
                    {
                        transport.send(&json!({"Version":15,"Kind":6,"Message":message}))?;
                    }
                }
            }
            // No wait/close_views here; another fixed business worker can claim
            // the one global admission key after the source Result was written.
            signal(&resources.business_wake);
        }
        Ok(())
    })();
    if let Err(error) = outcome {
        resources.client.panel_event(
            "resident.panel.candidate-write-failed",
            json!({"pid":resources.id,"error":error}),
        );
    }
    resources.cancellation.close();
    signal(&transport.stop);
    signal(&resources.business_wake);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    transport: Arc<Transport>,
    cancel: OwnedHandle,
    process: Arc<OwnedHandle>,
    wake: Arc<PanelWake>,
    client: Client,
    resources: Arc<PanelResources>,
    draft: Arc<Mutex<SavedDraft>>,
    updates: Arc<OwnedHandle>,
    notices: Arc<Mutex<Vec<String>>>,
    id: u32,
    session: u32,
    window: isize,
    role: Role,
    cleanup: Cleanup,
) {
    let cancel = Arc::new(cancel);
    let busy = Arc::new(BusinessAdmission::default());
    let _exit = ConnectionExit { transport: transport.clone(), resources: resources.clone(), admission: busy.clone() };
    let detached = Arc::new(AtomicBool::new(false));
    let mut jobs = None;
    let mut cleanup = Some(cleanup);
    let generation = resources.generation;
    let result = (|| -> Result<(), String> {
        let deadline = timer(15_000)?;
        transport
            .io(&deadline)
            .connect()
            .map_err(|e| e.to_string())?;
        if wait_exit(&process, 0)
            || !resident_pipe::is_client(transport.pipe.as_handle(), id, session)
        {
            return Err("面板进程或会话身份不匹配".into());
        }
        stamped(&resources)?;
        let initial = wake.snapshot();
        let saved = selected_draft(draft.lock().map_err(|_| "草稿锁异常")?.clone(), role)?;
        let snapshot = Arc::new(wire::snapshot(&client));
        let view = {
            let mut state = resources.presentation.lock().map_err(|_| "UI状态锁异常")?;
            state
                .attach(id, snapshot.clone(), saved.clone())
                .map_err(str::to_owned)?;
            state.view(id).ok_or("UI代已过期")?
        };
        let (_, frequency) = stamp()?;
        transport.send(&json!({"Version":15,"Kind":1,"Snapshot":&*snapshot,"Draft":&*saved,
            "Wake":initial.sequence,"WakeTarget":initial.target,"Presentation":view_json(view),
            "Profile":"V15VisualBoundary1","VisualContract":1,"ConnectionGeneration":generation,
            "ProcessCreationFileTime":resources.launch.creation,"ContextSeq":1,"QpcFrequency":frequency,
            "Visual":{"Mode":3,"RenderSequence":1,"Endpoint":if role==Role::Mini{1}else{0},"Reason":1}}))?;
        wake.mark_delivered(initial.sequence)
            .map_err(|_| "初始唤醒序号无效")?;
        let (tx, rx) = mpsc::sync_channel(1);
        let worker_args = (
            transport.clone(),
            cancel.clone(),
            resources.clone(),
            draft.clone(),
            updates.clone(),
            wake.clone(),
            busy.clone(),
            detached.clone(),
        );
        let marker = cleanup.take().ok_or("清理owner缺失")?;
        thread::Builder::new()
            .name("OpenRevo.Panel.Business".into())
            .spawn(move || {
                worker(
                    worker_args.0,
                    worker_args.1,
                    worker_args.2,
                    worker_args.3,
                    worker_args.4,
                    worker_args.5,
                    rx,
                    worker_args.6,
                    worker_args.7,
                    window,
                    marker,
                )
            })
            .map_err(|e| e.to_string())?;
        jobs = Some(tx);
        let args = (
            transport.clone(),
            resources.clone(),
            draft.clone(),
            updates.clone(),
            wake.clone(),
            notices,
            process.clone(),
            busy.clone(),
        );
        thread::Builder::new()
            .name("OpenRevo.Panel.Writer".into())
            .spawn(move || {
                writer(
                    args.0, args.1, args.2, args.3, args.4, args.5, args.6, args.7, generation,
                    window,
                )
            })
            .map_err(|e| e.to_string())?;
        signal(&updates);
        let mut previous = 0;
        loop {
            let bytes = transport
                .io(&cancel)
                .read_request_frame()
                .map_err(|e| e.to_string())?;
            match vc::decode_ingress(&bytes).map_err(|_| "入站不是已冻结的C1业务/视觉联合根")?
            {
                vc::Ingress::Visual(control) => {
                    stamped(&resources)?;
                    let needs_validation = resources
                        .presentation
                        .lock()
                        .map_err(|_| "UI状态锁异常")?
                        .register_window_needs_validation(id, &control, &bytes)
                        .map_err(str::to_owned)?;
                    // Release policy lock before Win32 queries. control() then
                    // rechecks the current tuple before committing registration.
                    if needs_validation {
                        if let vc::VisualControl::RegisterWindowControl(c) = &control {
                            resources.launch.register(&process, &c.body)?;
                        }
                    }
                    let root_valid = true;
                    resources
                        .presentation
                        .lock()
                        .map_err(|_| "UI状态锁异常")?
                        .control(id, control, bytes.into(), root_valid, now_ms())
                        .map_err(str::to_owned)?;
                    changed(&resources, &updates, window);
                }
                vc::Ingress::Business(business) => {
                    let request = wire::Request::from_visual_business(business, previous)
                        .ok_or("业务请求序号无效")?;
                    previous = request.admission.id;
                    busy.admit(request.admission.id, || business_closing(&resources, &transport))?;
                    let frontend = request.frontend.as_ref().ok_or("业务根缺失")?;
                    if request.admission.operation != 37 {
                        let lease = frontend.frontend_lease.ok_or("活动租约缺失")?;
                        if !resources
                            .presentation
                            .lock()
                            .map_err(|_| "UI状态锁异常")?
                            .accepts(id, lease)
                        {
                            let denied = wire::denied(&request, wire::FrontendDenial::StaleLease)?;
                            resources
                                .presentation
                                .lock()
                                .map_err(|_| "UI状态锁异常")?
                                .push(id, Outbound::Result(Arc::new(denied)))
                                .map_err(str::to_owned)?;
                            signal(&updates);
                            if request.upload != 0 {
                                return Err("失效UI不能上传文件".into());
                            }
                            continue;
                        }
                    }
                    let upload = wire::receive_upload(&request, |data| {
                        let deadline = timer(10_000)?;
                        transport
                            .io(&deadline)
                            .read_upload(data)
                            .map_err(|e| e.to_string())
                    })?;
                    jobs.as_ref()
                        .ok_or("业务worker已关闭")?
                        .try_send(Job { request, upload })
                        .map_err(|_| "业务单槽已满或关闭")?;
                    signal(&resources.business_wake);
                }
            }
        }
    })();
    if let Err(error) = result {
        if !detached.load(Ordering::Acquire) {
            client.panel_event(
                "resident.panel.candidate-connection-failed",
                json!({"pid":id,"error":error}),
            );
        }
    }
    resources.cancellation.close();
    signal(&transport.stop);
    busy.close();
    if !detached.load(Ordering::Acquire) {
        let _ = resources
            .presentation
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .eof(id, generation);
        let _ = request_release(&resources, None);
        notify(window, CHANGED, 0);
        if resources.launch.hidden_registered(&process) {
            resources
                .presentation
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .confirm_hidden(id, generation, true);
            notify(window, CHANGED, 0);
        }
    } else {
        let _ = wait_exit(&process, GRACE);
    }
    drop(jobs);
    wake.stop();
    signal(&transport.stop);
    signal(&resources.business_wake);
    // Workers are detached here, never joined by tray/reader. Cleanup's real
    // signal is owned by the fixed worker until any admitted actor wait settles.
    if !wait_exit(
        &process,
        if detached.load(Ordering::Acquire) {
            0
        } else {
            GRACE
        },
    ) && !client.graceful_update_exit() {
        let _ = unsafe { TerminateProcess(handle(&process), 1) };
        let _ = wait_exit(&process, GRACE);
    }
    if wait_exit(&process, 0) {
        resources
            .presentation
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .confirm_hidden(id, generation, true);
        notify(window, CHANGED, 0);
    }
    drop(cleanup);
}

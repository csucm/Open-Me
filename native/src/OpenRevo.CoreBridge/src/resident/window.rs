//! Native resident entry. Installed starts use the existing protected installation validator.
//! This Win32 owner holds the session lease, tray and runtime OSD resources.
//! Menu/key producers use Client commands; window teardown must settle the actor
//! before releasing hardware. Panel connection is not a visible/interactive frame.
use super::{
    hardware::{Outcome, Receipt},
    platform,
    runtime::{Client, Command, Runtime},
};
use openrevo_core::system::{
    resident_entry::{ResidentEntry, ResidentKind},
    resident_window::{self, TrayMessages},
};
use std::{
    cell::RefCell,
    time::{Duration, Instant},
    sync::{
        atomic::{AtomicIsize, AtomicU32, Ordering},
        Mutex, OnceLock,
    },
};
use windows::{
    core::{GUID, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::{RemoteDesktop::ProcessIdToSessionId, Threading::GetCurrentProcessId},
        UI::{
            Shell::{
                IsUserAnAdmin, Shell_NotifyIconW, NIF_INFO, NIIF_INFO, NIM_MODIFY, NOTIFYICONDATAW,
            },
            WindowsAndMessaging::*,
        },
    },
};
static CLIENT: OnceLock<Client> = OnceLock::new();
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static WAKE: AtomicU32 = AtomicU32::new(0);
const TRAY: u32 = 0x8001;
const REFRESH: u32 = 0x8002;
const STATE_CHANGED: u32 = 0x8003;
const CAPS_CHANGED: u32 = 0x8004;
const SCREEN_OFF_REQUEST: u32 = 0x8005;
const TRAY_RESULT: u32 = 0x8006;
thread_local! {static TRAY_WORKER: RefCell<Option<std::thread::JoinHandle<()>>> = RefCell::new(None);}
thread_local! {static LAST_LEFT_UP: RefCell<Option<Instant>> = const { RefCell::new(None) };}
fn tray_selected(event:u32,last:&mut Option<Instant>,now:Instant)->bool {
    match event {
        WM_LBUTTONUP=>{*last=Some(now);true},
        0x400=>!last.take().is_some_and(|at|now.saturating_duration_since(at)<=Duration::from_millis(100)),
        0x401=>true,
        _=>false,
    }
}
static TRAY_COMPLETION: Mutex<Option<(String, Receipt)>> = Mutex::new(None);
pub(super) fn request_exit() -> Result<(), String> {
    let window = WINDOW.load(Ordering::Acquire);
    if window == 0 {
        return Err("后台窗口不可用，更新未交接".into());
    }
    unsafe { PostMessageW(HWND(window as *mut _), WM_CLOSE, WPARAM(0), LPARAM(0)) }
        .map_err(|error| format!("无法启动更新停机：{error}"))
}
pub(super) fn request_screen_off() -> Result<(), String> {
    let window = WINDOW.load(Ordering::Acquire);
    if window == 0 {
        return Err("后台窗口尚未就绪".into());
    }
    unsafe {
        PostMessageW(
            HWND(window as *mut _),
            SCREEN_OFF_REQUEST,
            WPARAM(0),
            LPARAM(0),
        )
    }
    .map_err(|e| e.to_string())
}
// Windows SDK 26100 winnt.h: do not treat AC/DC-source value 0 as a closed lid.
const LID: GUID = GUID::from_u128(0xba3e0f4d_b817_4094_a2d1_d56379e6a0f3);
const AC_DC: GUID = GUID::from_u128(0x5d3e9a59_e9d5_4b00_a6bd_ff34ff516548);
const BATTERY_PERCENT: GUID = GUID::from_u128(0xa7ad8041_b45a_4cae_87a3_eecbb468a9e1);
#[link(name = "user32")]
extern "system" {
    fn RegisterPowerSettingNotification(window: isize, setting: *const GUID, flags: u32) -> isize;
    fn UnregisterPowerSettingNotification(handle: isize) -> i32;
}
struct LidRegistration(isize);
impl Drop for LidRegistration {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                UnregisterPowerSettingNotification(self.0);
            }
        }
    }
}
pub fn run() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let installed =
        matches!(args.as_slice(),[arg]if arg=="--installed-open"||arg=="--installed-logon");
    let paired = if installed || args == ["--isolated-candidate", "--native-panel"] {
        true
    } else if args == ["--isolated-candidate", "--native-runtime-development"] {
        false
    } else {
        return 2;
    };
    let mut session = 0;
    if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) }.is_err() || session == 0
    {
        return 2;
    }
    if !unsafe { IsUserAnAdmin() }.as_bool() {
        return 3;
    }
    match start(
        paired,
        installed,
        !installed || args[0] == "--installed-open",
    ) {
        Ok(()) => 0,
        Err(error) => {
            let text: Vec<u16> = error.encode_utf16().chain(Some(0)).collect();
            unsafe {
                MessageBoxW(
                    None,
                    PCWSTR(text.as_ptr()),
                    windows::core::w!("Open-Revo"),
                    MB_OK | MB_ICONERROR,
                )
            };
            1
        }
    }
}
fn start(paired: bool, installed: bool, open: bool) -> Result<(), String> {
    let kind = if installed {
        ResidentKind::Installed
    } else {
        ResidentKind::Candidate
    };
    let lease = match kind.enter(open).map_err(|e| e.to_string())? {
        ResidentEntry::Acquired(lease) => lease,
        ResidentEntry::AlreadyRunning => return Ok(()),
        ResidentEntry::Blocked => return Err("另一后台或控制台已拥有硬件".into()),
    };
    let base = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .parent()
        .ok_or("可执行目录无效")?
        .to_path_buf();
    // AlreadyRunning returned before this point; validate before Tools/data/hardware.
    let payload = if paired { Some(super::payload::Payload::load(&base)?) } else { None };
    let data = if installed {
        let context = super::tools::context()?;
        std::path::PathBuf::from(context["DataDirectory"].as_str().ok_or("缺少数据目录")?)
    } else {
        platform::candidate_data(&base)?
    };
    let runtime = RefCell::new(Runtime::start(data.clone(), installed, || {
        let value = WINDOW.load(Ordering::Acquire);
        if value != 0 {
            let _ = unsafe { PostMessageW(HWND(value as *mut _), REFRESH, WPARAM(0), LPARAM(0)) };
            let _ =
                unsafe { PostMessageW(HWND(value as *mut _), STATE_CHANGED, WPARAM(0), LPARAM(0)) };
        }
    })?);
    CLIENT
        .set(runtime.borrow().client.clone())
        .map_err(|_| "原生宿主不能在同一进程重复创建")?;
    if let Some(payload) = payload {
        PANEL.with(|p| {
            *p.borrow_mut() = Some(super::panel::Controller::new(
                payload,
                runtime.borrow().client.clone(),
            ));
        });
    }
    let icon: Vec<u16> = base
        .join("App.ico")
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let registration = RefCell::new(Vec::<LidRegistration>::new());
    let stopped = RefCell::new(Ok(None));
    let result = unsafe {
        resident_window::run(
            kind,
            PCWSTR(icon.as_ptr()),
            TrayMessages {
                callback: TRAY,
                refresh: REFRESH,
            },
            Some(procedure),
            |buffer| {
                buffer.fill(0);
                let snapshot = CLIENT.get().map(Client::raw_read).unwrap_or_default();
                let mode = match snapshot.mode.as_u64() {
                    Some(1) => "办公",
                    Some(2) => "均衡",
                    Some(3) => "狂暴",
                    Some(4) => "自定义",
                    _ => "待读取",
                };
                let state = if snapshot.active {
                    "已接管"
                } else {
                    "未接管"
                };
                let mut label = format!("Open-Revo · {state} · {mode}");
                if snapshot.preferences.tray_telemetry == true {
                    let sample = snapshot.telemetry.tray.as_ref();
                    let temp = |gpu: bool| {
                        sample.and_then(|s|if gpu{s.gpu}else{s.cpu})
                            .map(|v|format!("{v}°C")).unwrap_or_else(||"—".into())
                    };
                    let percent = |gpu: bool| {
                        sample.and_then(|s|if gpu{s.gpu_percent.map(f64::from)}else{s.cpu_percent})
                            .map(|v|format!("{v:.0}%")).unwrap_or_else(||"—".into())
                    };
                    label.push_str(&format!(
                        "\nCPU {} · {}",
                        temp(false),
                        percent(false)
                    ));
                    if sample.is_some_and(|s|s.gpu_read) {
                        label.push_str(&format!(
                            "\nGPU {} · {}",
                            temp(true),
                            percent(true)
                        ));
                    }
                }
                let text: Vec<u16> = label.encode_utf16().collect();
                let length = text.len().min(buffer.len().saturating_sub(1));
                buffer[..length].copy_from_slice(&text[..length]);
            },
            |window, wake| {
                WAKE.store(wake, Ordering::Release);
                WINDOW.store(window.0 as isize, Ordering::Release);
                for setting in [LID, AC_DC, BATTERY_PERCENT] {
                    let handle = RegisterPowerSettingNotification(window.0 as isize, &setting, 0);
                    if handle != 0 {
                        registration.borrow_mut().push(LidRegistration(handle));
                    }
                }
                PRESENTATION.with(|p| p.borrow_mut().observe());
                if paired && open {
                    open_panel(window, 0);
                }
                true
            },
            || {
                PANEL.with(|p| {
                    if let Some(controller) = p.borrow_mut().as_mut() {
                        controller.begin_stop();
                    }
                });
                PRESENTATION.with(|p| {
                    let mut presentation = p.borrow_mut();
                    presentation.osd.take();
                    presentation.caps.take();
                });
                registration.borrow_mut().clear();
                let owner = runtime.borrow_mut().finish();
                join_tray_worker();
                let panel = PANEL.with(|p| {
                    p.borrow_mut()
                        .take()
                        .map(|mut controller| controller.finish())
                        .unwrap_or(Ok(()))
                });
                *stopped.borrow_mut() = match (owner, panel) {
                    (Ok(update), Ok(())) => Ok(update),
                    (Ok(Some(update)), Err(error)) => {
                        let cleanup = update.finish(false);
                        Err(match cleanup {
                            Ok(()) => error,
                            Err(cleanup) => format!("{error}；清理更新缓存失败：{cleanup}"),
                        })
                    }
                    (Err(error), _) | (Ok(None), Err(error)) => Err(error),
                };
                WINDOW.store(0, Ordering::Release);
            },
        )
    };
    let result = result.map_err(|error| format!("后台托盘窗口运行失败：{error}"));
    let closing = match stopped.into_inner() {
        Ok(Some(update)) => {
            // Panels and the actor have settled. The detached helper still waits
            // for this exact process to exit and release the resident lease.
            update.finish(result.is_ok()).and(result)
        }
        stopped => result.and(stopped.map(|_| ())),
    };
    if CLIENT.get().is_some_and(Client::graceful_update_exit) {
        let (operation, state) = match &closing {
            Ok(()) => ("update.install.handoff", serde_json::json!({})),
            Err(error) => ("update.install.handoff.failed", serde_json::json!({"error":error})),
        };
        let _ = super::hardware::HardwareSession::audit_at(&data, operation, state);
    }
    drop(lease);
    closing
}
unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Never unwind across a Win32 callback.
    std::panic::catch_unwind(|| on_message(window, message, wparam, lparam)).unwrap_or(LRESULT(0))
}
fn post(command: Command) {
    if let Some(client) = CLIENT.get() {
        let _ = client.submit(command, true);
    }
}
unsafe fn on_message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message != 0 && message == WAKE.load(Ordering::Acquire) {
        open_panel(window, 0);
        return LRESULT(0);
    }
    match message {
        TRAY_RESULT => {
            let completion = TRAY_COMPLETION.lock().unwrap().take();
            if let Some((label, receipt)) = completion {
                join_tray_worker();
                finish_tray_action(window, &label, receipt);
            }
            LRESULT(0)
        }
        super::panel::CLOSED => {
            PANEL.with(|p| {
                if let Some(controller) = p.borrow_mut().as_mut() {
                    controller.closed(window.0 as isize, wparam.0 as u32);
                }
            });
            LRESULT(0)
        }
        super::panel::SHOW_MENU => {
            show_menu(window);
            LRESULT(0)
        }
        super::panel::SWITCH => {
            open_panel(window, wparam.0 as u32);
            LRESULT(0)
        }
        super::panel::CHANGED => {
            PANEL.with(|p| { if let Some(controller) = p.borrow_mut().as_mut() { controller.changed(window.0 as isize); } });
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == super::panel::PRESENTATION_TIMER => {
            PANEL.with(|p| { if let Some(controller) = p.borrow_mut().as_mut() { controller.changed(window.0 as isize); } });
            LRESULT(0)
        }
        SCREEN_OFF_REQUEST => DefWindowProcW(
            window,
            WM_SYSCOMMAND,
            WPARAM(SC_MONITORPOWER as usize),
            LPARAM(2),
        ),
        CAPS_CHANGED => {
            PRESENTATION.with(|p| {
                p.borrow_mut()
                    .show_external(super::osd::Message::feature("caps_lock", wparam.0 != 0))
            });
            LRESULT(0)
        }
        STATE_CHANGED => {
            PRESENTATION.with(|p| p.borrow_mut().observe());
            PANEL.with(|p| {
                if let Some(controller) = p.borrow().as_ref() {
                    controller.signal_snapshot();
                }
            });
            LRESULT(0)
        }
        TRAY => {
            let event = lparam.0 as u32 & 0xffff;
            if matches!(event, 0x200 | 0x406) {
                if let Some(client) = CLIENT.get() {
                    client.request_tray_sample();
                }
            }
            let selected=LAST_LEFT_UP.with(|last|tray_selected(event,&mut last.borrow_mut(),Instant::now()));
            if selected && PANEL.with(|p| p.borrow().is_some())
            {
                open_panel(window, 0);
            } else if selected || matches!(event,WM_CONTEXTMENU | WM_RBUTTONUP) {
                show_menu(window);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            if let Some(client) = CLIENT.get() {
                command(window, (wparam.0 & 0xffff) as u32, &client.raw_read());
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            PANEL.with(|p| {
                if let Some(controller) = p.borrow_mut().as_mut() {
                    controller.begin_stop();
                }
            });
            if let Some(client) = CLIENT.get() {
                client.stop_accepting();
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION if wparam.0 != 0 => {
            PANEL.with(|p| {
                if let Some(controller) = p.borrow_mut().as_mut() {
                    controller.begin_stop();
                }
            });
            if let Some(client) = CLIENT.get() {
                client.stop_accepting();
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            post(Command::DisplayTopologyChanged);
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            let sleeping = match wparam.0 {
                4 => Some(true),
                7 | 18 => Some(false),
                10 => {
                    post(Command::PowerStatusChanged);
                    None
                }
                0x8013 if lparam.0 != 0 => {
                    let data = lparam.0 as *const u8;
                    let guid = std::ptr::read_unaligned(data.cast::<GUID>());
                    let length = std::ptr::read_unaligned(data.add(16).cast::<u32>());
                    if (guid == AC_DC || guid == BATTERY_PERCENT) && length == 4 {
                        post(Command::PowerStatusChanged);
                        None
                    } else if guid == LID && length == 4 {
                        Some(std::ptr::read_unaligned(data.add(20).cast::<u32>()) == 0)
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some(sleeping) = sleeping {
                post(Command::Suspension(sleeping));
            }
            LRESULT(1)
        }
        _ => DefWindowProcW(window, message, wparam, lparam),
    }
}
// Only in-flight tray presentation is retained; device state belongs to Core.
thread_local! {static TRAY_PENDING: RefCell<Option<String>> = RefCell::new(None);}
unsafe fn menu_item(menu: HMENU, id: usize, text: &str, enabled: bool, checked: bool) {
    let text: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let flags = MF_STRING
        | if enabled { MF_ENABLED } else { MF_GRAYED }
        | if checked { MF_CHECKED } else { MF_UNCHECKED };
    let _ = AppendMenuW(menu, flags, id, PCWSTR(text.as_ptr()));
}
unsafe fn submenu(menu: HMENU, title: &str, build: impl FnOnce(HMENU)) {
    if let Ok(child) = CreatePopupMenu() {
        build(child);
        let title: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
        let _ = AppendMenuW(menu, MF_POPUP, child.0 as usize, PCWSTR(title.as_ptr()));
    }
}
fn mode_name(mode: &serde_json::Value) -> &'static str {
    match mode.as_u64() {
        Some(1) => "办公",
        Some(2) => "均衡",
        Some(3) => "狂暴",
        Some(4) => "自定义",
        _ => "待读取",
    }
}
fn gpu_name(mode: i64) -> &'static str {
    match Some(mode) {
        Some(1) => "核显模式",
        Some(2) => "混合输出",
        Some(3) => "独显直连",
        _ => "未知",
    }
}
fn visible_feature(snapshot: &super::state_snapshot::PublishedCoreState, feature: &str) -> bool {
    !(snapshot.device.as_ref().is_some_and(|d|d.declared)
        && snapshot.capabilities.ready
        && snapshot.capabilities.feature(feature) == Some(false))
}
unsafe fn show_menu(window: HWND) {
    let Some(client) = CLIENT.get() else {
        return;
    };
    // A menu never requests device reads; the captured firmware value is the write expectation.
    let snapshot = client.raw_read();
    let Ok(menu) = CreatePopupMenu() else {
        return;
    };
    let paired = PANEL.with(|p| p.borrow().is_some());
    let active = snapshot.active;
    let idle = TRAY_PENDING.with(|p| p.borrow().is_none());
    for group in snapshot.preferences.tray_contents
        .as_str()
        .unwrap_or("performance,gpu,battery,panel")
        .split(',')
    {
        match group {
            "performance" if visible_feature(&snapshot, "performance") => {
                submenu(
                    menu,
                    &format!(
                        "性能模式：{}",
                        if active {
                            mode_name(&snapshot.mode)
                        } else {
                            "未接管"
                        }
                    ),
                    |child| {
                        let enabled = active
                            && idle
                            && snapshot.capabilities.performance == Some(true);
                        if !enabled {
                            menu_item(
                                child,
                                0,
                                if !active {
                                    "未接管硬件"
                                } else if !idle {
                                    "操作进行中"
                                } else {
                                    "当前能力暂不可用"
                                },
                                false,
                                false,
                            );
                        }
                        for (id, label) in [(11, "办公"), (12, "均衡"), (13, "狂暴")] {
                            menu_item(
                                child,
                                id,
                                label,
                                enabled,
                                active && snapshot.mode == id - 10,
                            );
                        }
                    },
                );
            }
            "gpu"
                if !snapshot.device.as_ref().is_some_and(|d|d.integrated_only)
                    && (!snapshot.gpu.fresh
                        || snapshot.gpu.hybrid
                        || snapshot.gpu.discrete
                        || snapshot.gpu.integrated
                            && !snapshot.gpu.declared) =>
            {
                let gpu = &snapshot.gpu;
                submenu(
                    menu,
                    &format!(
                        "显卡模式：{}{}",
                        if gpu.fresh {
                            gpu_name(gpu.firmware_mode)
                        } else {
                            "待读取"
                        },
                        if gpu.fresh && gpu.restart_pending {
                            " · 待重启"
                        } else {
                            ""
                        }
                    ),
                    |child| {
                        for target in [1, 2, 3] {
                            if gpu.supports(target) && !(target == 1 && gpu.declared) {
                                menu_item(
                                    child,
                                    (40 + target) as usize,
                                    gpu_name(i64::from(target)),
                                    active && idle && gpu.fresh,
                                    gpu.fresh && gpu.firmware_mode == i64::from(target),
                                );
                            }
                        }
                        if !active || !gpu.fresh || !idle {
                            menu_item(
                                child,
                                0,
                                if !active {
                                    "未接管硬件"
                                } else if !idle {
                                    "操作进行中"
                                } else {
                                    "状态不新鲜，读取后可切换"
                                },
                                false,
                                false,
                            );
                        }
                        menu_item(child, 40, "读取显卡状态", idle, false);
                    },
                );
            }
            "battery" if visible_feature(&snapshot, "battery") => {
                let upper = if active {
                    snapshot.battery_limit.as_u64()
                } else {
                    None
                };
                let title = upper
                    .map(|v| format!("充电上限：{v}%"))
                    .unwrap_or_else(|| "充电上限：待读取".into());
                submenu(menu, &title, |child| {
                    let enabled = active && idle && snapshot.battery_writable;
                    if !enabled {
                        menu_item(
                            child,
                            0,
                            if !active {
                                "未接管硬件"
                            } else if !idle {
                                "操作进行中"
                            } else {
                                "限充暂不可用，请重新读取并接管"
                            },
                            false,
                            false,
                        );
                    }
                    for (id, percent) in [(21, 60), (22, 80), (23, 100)] {
                        menu_item(
                            child,
                            id,
                            &format!("{percent}%"),
                            enabled,
                            upper == Some(percent),
                        );
                    }
                });
            }
            "panel" if paired => submenu(menu, "面板", |child| {
                menu_item(child, 101, "小面板", true, false);
                menu_item(child, 102, "完整面板", true, false);
            }),
            "boost" if visible_feature(&snapshot, "fan_boost") => {
                let value = snapshot.fan_boost
                    .or_else(|| snapshot.requested_fan_boost.as_bool());
                menu_item(
                    menu,
                    31,
                    &format!(
                        "强冷：{}",
                        if !active {
                            "未接管"
                        } else {
                            match value {
                                Some(true) => "已开启",
                                Some(false) => "已关闭",
                                None => "未知",
                            }
                        }
                    ),
                    active && idle && snapshot.capabilities.fan_boost == Some(true),
                    active && value == Some(true),
                );
            }
            "awake" => menu_item(
                menu,
                32,
                if snapshot.keep_awake == Some(true) {
                    "防休眠：已开启"
                } else {
                    "防休眠：已关闭"
                },
                idle,
                snapshot.keep_awake == Some(true),
            ),
            _ => {}
        }
    }
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    submenu(
        menu,
        if active {
            "硬件：已接管"
        } else {
            "硬件：未接管"
        },
        |child| {
            menu_item(child, 1, "重新读取并接管", idle, false);
            if active {
                menu_item(child, 2, "释放接管", idle, false);
            }
        },
    );
    TRAY_PENDING.with(|p| {
        if let Some(label) = p.borrow().as_ref() {
            menu_item(menu, 0, &format!("正在处理：{label}"), false, false);
        }
    });
    if paired {
        menu_item(menu, 103, "设置", true, false);
    }
    menu_item(menu, 99, "退出 Open-Revo", true, false);
    let mut point = POINT::default();
    let _ = GetCursorPos(&mut point);
    let _ = SetForegroundWindow(window);
    let selected = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_NONOTIFY,
        point.x,
        point.y,
        0,
        window,
        None,
    )
    .0 as u32;
    let _ = DestroyMenu(menu);
    command(window, selected, &snapshot);
}
unsafe fn tray_message(window: HWND, text: &str) {
    let shown = PANEL.with(|p| {
        p.borrow()
            .as_ref()
            .is_some_and(|controller| controller.show_notice(text))
    });
    if !shown {
        tray_balloon(window, text);
    }
}
unsafe fn command(window: HWND, id: u32, snapshot: &super::state_snapshot::PublishedCoreState) {
    let (label, action) = match id {
        101..=103 => {
            open_panel(window, id - 100);
            return;
        }
        1 => ("读取并接管".into(), Command::Takeover),
        2 => ("释放接管".into(), Command::Release),
        11..=13 => (
            format!("性能模式 · {}", mode_name(&serde_json::json!(id - 10))),
            Command::Factory {
                mode: (id - 10) as u8,
                dc_confirmed: true,
            },
        ),
        21..=23 => {
            let percent = match id {
                21 => 60,
                22 => 80,
                _ => 100,
            };
            (format!("充电上限 · {percent}%"), Command::Battery(percent))
        }
        31 => ("切换强冷".into(), Command::ToggleBoost),
        32 => ("切换防休眠".into(), Command::ToggleAwake),
        40 => ("读取显卡状态".into(), Command::ReadGpu),
        41..=43 => {
            let gpu = &snapshot.gpu;
            if !gpu.fresh {
                tray_message(window, "请先读取显卡状态。");
                return;
            }
            let target = id as i32 - 40;
            // The existing executor checks this captured firmware expectation again before writing.
            (
                format!("显卡模式 · {}", gpu_name(i64::from(target))),
                Command::SelectGpu {
                    target,
                    expected: gpu.firmware_mode as i32,
                },
            )
        }
        99 => {
            let _ = PostMessageW(window, WM_CLOSE, WPARAM(0), LPARAM(0));
            return;
        }
        _ => return,
    };
    begin_tray_action(window, label, action);
}
unsafe fn begin_tray_action(window: HWND, label: String, action: Command) {
    let Some(client) = CLIENT.get() else {
        return;
    };
    if TRAY_PENDING.with(|p| p.borrow().is_some()) {
        tray_message(window, "托盘操作正在处理，请等待回执。");
        return;
    }
    match client.submit(action, false) {
        Ok(pending) => {
            TRAY_PENDING.with(|p| *p.borrow_mut() = Some(label.clone()));
            let owner = window.0 as isize;
            let worker = std::thread::spawn(move || {
                let receipt = pending.wait();
                *TRAY_COMPLETION.lock().unwrap() = Some((label, receipt));
                let _ = PostMessageW(HWND(owner as *mut _), TRAY_RESULT, WPARAM(0), LPARAM(0));
            });
            TRAY_WORKER.with(|slot| *slot.borrow_mut() = Some(worker));
        }
        Err(receipt) => finish_tray_action(window, &label, receipt),
    }
}
fn join_tray_worker() {
    TRAY_WORKER.with(|slot| {
        if let Some(worker) = slot.borrow_mut().take() {
            let _ = worker.join();
        }
    });
}
unsafe fn finish_tray_action(window: HWND, label: &str, receipt: Receipt) {
    let confirmed = matches!(
        receipt.outcome,
        Outcome::Applied
            | Outcome::Skipped
            | Outcome::ReadbackConfirmed
            | Outcome::ConfigurationSaved
    );
    let has_warning = receipt.warning.is_some();
    let outcome = match receipt.outcome {
        Outcome::Applied => "已完成",
        Outcome::Skipped => "无需更改",
        Outcome::Busy => "忙，请稍后再试",
        Outcome::Closing => "后台正在退出",
        Outcome::Cancelled => "已取消",
        Outcome::Rejected => "已拒绝",
        Outcome::ReadbackConfirmed => "已回读确认",
        Outcome::CommandSent => "仅已发送，尚未回读确认",
        Outcome::ConfigurationSaved => "配置已保存",
        Outcome::ConfigurationSaveFailed => "配置保存失败",
        Outcome::Unknown => "结果未知，请显式读取状态",
    };
    let mut details = format!(
        "{label} · {outcome}{}",
        if receipt.warning.is_some() {
            " · 保存或记录有提示"
        } else {
            ""
        }
    );
    for message in [receipt.message, receipt.warning].into_iter().flatten() {
        details.push_str(&format!("\n{message}"));
    }
    TRAY_PENDING.with(|p| p.borrow_mut().take());
    if !confirmed || has_warning {
        // Success is represented by the current mode; notices keep their original outcome.
        tray_message(window, &details);
    }
}
unsafe fn tray_balloon(window: HWND, text: &str) {
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO,
        ..Default::default()
    };
    for (dst, src) in data
        .szInfoTitle
        .iter_mut()
        .zip("Open-Revo 托盘操作".encode_utf16())
    {
        *dst = src;
    }
    for (dst, src) in data.szInfo[..255].iter_mut().zip(text.encode_utf16()) {
        *dst = src;
    }
    let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
}

thread_local! {static PRESENTATION:RefCell<Presentation>=RefCell::new(Presentation::default());}
#[derive(Default)]
struct Presentation {
    osd: Option<super::osd::Osd>,
    caps: Option<CapsHook>,
    mode: Option<u8>,
    boost: Option<bool>,
    awake: Option<bool>,
    trial: Option<String>,
    last_error: Option<String>,
    notice_sequence: u64,
}
impl Presentation {
    fn show_external(&mut self, message: super::osd::Message) {
        let Some(client) = CLIENT.get() else {
            return;
        };
        let snapshot = client.raw_read();
        let settings = &snapshot.osd;
        if settings.enabled != true {
            return;
        }
        let result = (|| -> Result<(), String> {
            if self.osd.is_none() {
                self.osd = Some(super::osd::Osd::new()?);
            }
            self.osd.as_mut().unwrap().show(message, settings)
        })();
        if let Err(error) = result {
            if let Some(osd) = &mut self.osd {
                osd.hide();
            }
            self.last_error = Some(error);
        }
    }
    fn observe(&mut self) {
        let Some(client) = CLIENT.get() else {
            return;
        };
        let snapshot = client.raw_read();
        let settings = &snapshot.osd;
        let mode = if snapshot.active {
            snapshot.mode
                .as_u64()
                .and_then(|m| u8::try_from(m).ok())
                .filter(|m| (1..=4).contains(m))
        } else {
            None
        };
        let boost = if snapshot.active {
            snapshot.fan_boost
        } else {
            None
        };
        let awake = snapshot.keep_awake;
        let trial = snapshot.display.last_trial.as_ref().map(|t|t.id.clone());
        let mut message = None;
        if self.mode.is_some() && mode.is_some() && self.mode != mode {
            message = mode.map(super::osd::Message::mode);
        } else if self.boost.is_some() && boost.is_some() && self.boost != boost {
            message = boost.map(|on| super::osd::Message::feature("fan_boost", on));
        } else if self.awake.is_some() && awake.is_some() && self.awake != awake {
            message = awake.map(|on| super::osd::Message::feature("keep_awake", on));
        } else if trial.is_some() && self.trial != trial {
            if let Some(hertz) = snapshot.display.last_trial.as_ref().and_then(|t|t.confirmed_hertz) {
                let kept = snapshot.display.last_trial.as_ref().is_some_and(|t|t.kept);
                message = Some(super::osd::Message {
                    text: format!(
                        "{} · {hertz} Hz",
                        if kept {
                            "屏幕刷新率"
                        } else {
                            "已恢复刷新率"
                        }
                    ),
                    icon: super::osd::DISPLAY_ICON,
                    accent: 0xFFB992,
                    dot: None,
                    steps: None,
                });
            }
        }
        if let Some(notice) = &snapshot.osd_notice {
            let sequence = notice.sequence;
            if sequence != self.notice_sequence {
                self.notice_sequence = sequence;
                { let feature = notice.feature.as_str();
                    if feature == "performance_mode" {
                        if let Some(mode) = mode.filter(|&m| notice.value == m) {
                            message = Some(super::osd::Message::mode(mode));
                        }
                    } else if feature == "brightness" {
                        if let Some(level) = notice.value.as_u64() {
                            message = Some(super::osd::Message {
                                text: format!("屏幕亮度 · {level}%"),
                                icon: super::osd::DISPLAY_ICON,
                                accent: 0xFFB992,
                                dot: None,
                                steps: None,
                            });
                        }
                    } else if let Some(enabled) = notice.value.as_bool() {
                        message = Some(super::osd::Message::feature(feature, enabled));
                    }
                }
            }
        }
        self.mode = mode;
        self.boost = boost;
        self.awake = awake;
        self.trial = trial;
        if settings.enabled != true {
            self.osd.take();
            self.caps.take();
            return;
        }
        if self.caps.is_none() {
            let (caps, error) = CapsHook::new();
            self.caps = Some(caps);
            if error.is_some() {
                self.last_error = error;
            }
        }
        if let Some(message) = message {
            let result = (|| -> Result<(), String> {
                if self.osd.is_none() {
                    self.osd = Some(super::osd::Osd::new()?);
                }
                self.osd.as_mut().unwrap().show(message, settings)
            })();
            if let Err(error) = result {
                if let Some(osd) = &mut self.osd {
                    osd.hide();
                }
                self.last_error = Some(error);
            }
        }
    }
}

struct CapsHook {
    handle: HHOOK,
}
impl CapsHook {
    fn new() -> (Self, Option<String>) {
        unsafe {
            let result = windows::Win32::System::LibraryLoader::GetModuleHandleW(PCWSTR::null())
                .and_then(|module| {
                    SetWindowsHookExW(
                        WH_KEYBOARD_LL,
                        Some(caps_procedure),
                        windows::Win32::Foundation::HINSTANCE(module.0),
                        0,
                    )
                });
            match result {
                Ok(handle) => (Self { handle }, None),
                Err(error) => (
                    Self {
                        handle: HHOOK::default(),
                    },
                    Some(error.to_string()),
                ),
            }
        }
    }
}
impl Drop for CapsHook {
    fn drop(&mut self) {
        if !self.handle.0.is_null() {
            let _ = unsafe { UnhookWindowsHookEx(self.handle) };
        }
    }
}
unsafe extern "system" fn caps_procedure(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wparam.0 as u32, WM_KEYUP | WM_SYSKEYUP) && lparam.0 != 0 {
        let key = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        if key.vkCode == 0x14 {
            let window = WINDOW.load(Ordering::Acquire);
            if window != 0 {
                let locked =
                    windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x14) & 1 != 0;
                let _ = PostMessageW(
                    HWND(window as *mut _),
                    CAPS_CHANGED,
                    WPARAM(usize::from(locked)),
                    LPARAM(0),
                );
            }
        }
    }
    CallNextHookEx(HHOOK::default(), code, wparam, lparam)
}

thread_local! {static PANEL:RefCell<Option<super::panel::Controller>>=RefCell::new(None);}
fn open_panel(window: HWND, target: u32) {
    PANEL.with(|p| {
        if let Some(controller) = p.borrow_mut().as_mut() {
            if let Err(error) = controller.open(window.0 as isize, target) {
                let text: Vec<u16> = format!("无法打开配对面板：{error}")
                    .encode_utf16()
                    .chain(Some(0))
                    .collect();
                unsafe {
                    MessageBoxW(
                        window,
                        PCWSTR(text.as_ptr()),
                        windows::core::w!("OpenRevo Core 测试"),
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
        }
    });
}

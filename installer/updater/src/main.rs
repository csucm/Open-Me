#![cfg_attr(not(test), windows_subsystem = "windows")]
mod cache;
mod catalog;
mod http;
mod identity;
#[cfg(test)]
mod tests;
mod wire;
use catalog::{Release, PROJECT};
use identity::{Installation, Resident};
use std::{
    io,
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};
use windows::{
    core::{w, HSTRING},
    Win32::{
        Security::Cryptography::*,
        UI::{Controls::*, Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
};
use wire::{Control, Event, Failure, Failure::*};
type Result<T> = std::result::Result<T, Failure>;
fn nonce() -> Result<u64> {
    let mut b = [0; 8];
    unsafe {
        BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG)
            .ok()
            .map_err(|_| Protocol)?;
    }
    Ok(u64::from_le_bytes(b).max(1))
}
fn emit(event: Event) -> Result<()> {
    wire::send(&mut io::stdout().lock(), &event).map_err(|_| Cancelled)
}
type Input = Receiver<Result<Option<Control>>>;
fn input() -> Result<Input> {
    let (tx, rx) = mpsc::sync_channel(3);
    std::thread::Builder::new()
        .spawn(move || {
            let mut r = io::stdin().lock();
            loop {
                let v = wire::receive(&mut r).map_err(|_| Protocol);
                let end = !matches!(v, Ok(Some(_)));
                if tx.send(v).is_err() || end {
                    break;
                }
            }
        })
        .map_err(|_| Protocol)?;
    Ok(rx)
}
fn live(rx: &Input, end: Instant) -> Result<()> {
    if Instant::now() >= end {
        return Err(Timeout);
    }
    match rx.try_recv() {
        Err(TryRecvError::Empty) => Ok(()),
        Ok(Ok(None)) => Err(Cancelled),
        _ => Err(Protocol),
    }
}
fn expect(rx: &Input, end: Instant, msg: Option<Control>) -> Result<()> {
    let time = end.checked_duration_since(Instant::now()).ok_or(Timeout)?;
    if rx.recv_timeout(time).map_err(|_| Timeout)?? != msg {
        return Err(Protocol);
    }
    Ok(())
}
fn exchange(
    rx: &Input,
    mut notify: impl FnMut(Event) -> Result<()>,
    stage: impl Fn(&str) -> Result<()>,
) -> Result<()> {
    let end = Instant::now() + Duration::from_secs(120);
    live(rx, end)?;
    let first = nonce()?;
    notify(Event::Verified(first))?;
    expect(rx, end, Some(Control::Prepare(first)))?;
    live(rx, end)?;
    let second = nonce()?;
    stage("ready")?;
    notify(Event::Ready(second))?;
    expect(rx, end, Some(Control::Commit(second)))?;
    expect(rx, end, None)?;
    let _ = stage("commit");
    Ok(())
}
fn browse(releases: bool) -> Result<()> {
    let url = if releases {
        format!("{PROJECT}/releases")
    } else {
        PROJECT.into()
    };
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(url),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize <= 32 {
        return Err(Launch);
    }
    Ok(())
}
fn retry(error: Failure) -> bool {
    let buttons = [
        TASKDIALOG_BUTTON {
            nButtonID: 101,
            pszButtonText: w!("重试安装"),
        },
        TASKDIALOG_BUTTON {
            nButtonID: 102,
            pszButtonText: w!("打开发布页"),
        },
        TASKDIALOG_BUTTON {
            nButtonID: 103,
            pszButtonText: w!("关闭"),
        },
    ];
    let text = match error {
        Timeout | Exit => w!("主程序未正常退出。请确认已安全退出后重试。"),
        Integrity | Storage => w!("无法重新验证安装包。请打开发布页下载。"),
        Identity => w!("安装目录或账户已变化，无法安全继续。"),
        _ => w!("已保留下载的安装包。请检查系统权限后重试，或从发布页手动安装。"),
    };
    let dialog = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION,
        pszWindowTitle: w!("Open-Me 更新"),
        pszMainInstruction: w!("未能打开安装向导"),
        pszContent: text,
        cButtons: 3,
        pButtons: buttons.as_ptr(),
        nDefaultButton: 103,
        ..Default::default()
    };
    let mut id = 0;
    unsafe {
        if TaskDialogIndirect(&dialog, Some(&mut id), None, None).is_err() {
            return false;
        }
    }
    if id == 102 {
        let _ = browse(true);
    }
    id == 101
}
fn record(app: &Installation, step: &str, code: u32) -> Result<()> {
    cache::atomic(
        &app.cache.join(cache::STAGE),
        &serde_json::json!({"stage":step,"code":code}).to_string(),
    )
}
fn stage(app: &Installation, step: &str, code: u32) {
    // After committing, a logging failure must not strand the user without a wizard or prompt.
    let _ = record(app, step, code);
}
fn launch(app: &Installation, core: &Resident, cache: &cache::Cache, r: &Release) -> Result<()> {
    let exit = core.wait(30000)?;
    stage(app, "exit", exit);
    if exit != 0 {
        return Err(Exit);
    }
    let current = Installation::open()?;
    if current.root != app.root {
        return Err(Identity);
    }
    let _pin = cache.verified(r)?;
    stage(app, "rechecked", 0);
    // Use an absolute application path, separate arguments and no inherited IPC.
    let mut child = Command::new(&cache.image)
        .current_dir(&app.root)
        .args(["/NORESTART", "/NOCLOSEAPPLICATIONS"])
        .arg(format!("/DIR={}", app.root.display()))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            stage(app, "launch_error", e.raw_os_error().unwrap_or(0) as u32);
            Launch
        })?;
    stage(app, "started", 0);
    // Report an immediate bootstrap error. Never spawn another wizard while this one runs.
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(100));
        if let Ok(Some(status)) = child.try_wait() {
            if !status.success() {
                stage(app, "launch_error", status.code().unwrap_or(0) as u32);
                return Err(Launch);
            }
            break;
        }
    }
    Ok(())
}
fn download(app: &Installation, key: &str, size: u64, pid: &str) -> Result<()> {
    let core = Resident::attach(
        pid.parse().map_err(|_| Identity)?,
        &app.root.join("Runtime").join("OpenMe.Core.exe"),
    )?;
    let rx = input()?;
    let end = Instant::now() + Duration::from_secs(1200);
    let active = || live(&rx, end);
    let r = http::check(&http::Http, &active)?
        .filter(|r| r.key() == key && r.size == size)
        .ok_or(Changed)?;
    let cache = cache::Cache::acquire(&app.cache, &r)?;
    let mut last = None;
    cache.download(&http::Http, &r, &active, |n| {
        active()?;
        let pct = n * 100 / r.size;
        if last != Some(pct) {
            emit(Event::Progress(n))?;
            last = Some(pct)
        }
        Ok(())
    })?;
    active()?;
    let _verified = cache.verified(&r)?;
    exchange(&rx, emit, |s| record(app, s, 0))?;
    install_with_retry(
        || launch(app, &core, &cache, &r),
        |e| {
            if e != Launch && e != Exit {
                stage(app, "handoff_error", e as u32)
            }
            retry(e)
        },
    )
}
fn install_with_retry(
    mut attempt: impl FnMut() -> Result<()>,
    mut again: impl FnMut(Failure) -> bool,
) -> Result<()> {
    loop {
        match attempt() {
            Ok(()) => return Ok(()),
            Err(e) => {
                if !again(e) {
                    return Err(e);
                }
            }
        }
    }
}
fn check(app: &Installation, auto: bool) -> Result<()> {
    let root = &app.cache;
    if auto {
        let p = root.join(cache::STAGE);
        if let Some(s) = cache::small(&p)? {
            let stage: serde_json::Value = serde_json::from_str(&s).map_err(|_| Storage)?;
            if matches!(
                stage["stage"].as_str(),
                Some("launch_error" | "handoff_error" | "commit" | "exit" | "rechecked")
            ) {
                emit(Event::Failed(Launch))?;
                cache::atomic(&p, r#"{"stage":"reported","code":0}"#)?;
                return Ok(());
            }
        }
        if cache::recent(root)? {
            return emit(Event::Skipped);
        }
    }
    let rx = input()?;
    let end = Instant::now() + Duration::from_secs(45);
    let result = http::check(&http::Http, &|| live(&rx, end))?;
    live(&rx, end)?;
    cache::atomic(&root.join(cache::STAMP), catalog::CURRENT)?;
    let Some(r) = result else {
        return emit(Event::Latest);
    };
    let skipped = skipped_version(root, &r.v)?;
    emit(Event::Available {
        key: r.key(),
        size: r.size,
        notes: r.notes,
        truncated: r.truncated,
        skipped,
    })
}
fn skipped_version(root: &std::path::Path, version: &str) -> Result<bool> {
    let v = wire::version(version).ok_or(Catalog)?;
    Ok(cache::small(&root.join(cache::PREFS))?
        .and_then(|s| serde_json::from_str::<String>(&s).ok())
        .and_then(|s| wire::version(&s))
        .is_some_and(|n| n >= v))
}
fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let app = Installation::open()?;
    match args.as_slice() {
        [a] if a == "--repository" || a == "--releases" => browse(a == "--releases"),
        [a] if a == "--auto" || a == "--check" => check(&app, a == "--auto"),
        [a, v] if a == "--skip" && wire::version(v) > wire::version(catalog::CURRENT) => {
            cache::atomic(
                &app.cache.join(cache::PREFS),
                &serde_json::to_string(v).map_err(|_| Protocol)?,
            )?;
            emit(Event::Saved)
        }
        [a, key, size, pid] if a == "--download" => {
            download(&app, key, size.parse().map_err(|_| Protocol)?, pid)
        }
        _ => Err(Protocol),
    }
}
fn main() {
    if let Err(e) = run() {
        let _ = emit(Event::Failed(e));
        std::process::exit(1)
    }
}

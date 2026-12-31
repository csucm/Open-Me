//! The installed launcher alone owns the current account's scheduled tasks.
use super::*;
use std::{io::Read, os::windows::process::CommandExt, time::Duration};

use hardware_adapter::board::LoginTask;
type TaskResult = std::result::Result<bool, Stage>;

pub(super) fn validate(build: &str, open: bool, stage: &mut Stage) -> Result<LoginTask> {
    let root = openme_ipc::installation()?;
    let mut owner = local_files::pin_read(&root.join("launch-owner.txt"))?;
    let mut marker = String::new();
    (&mut owner).take(512).read_to_string(&mut marker)?;
    if marker != format!("{}\n{}", openme_ipc::interactive_sid()?, build) {
        return Err("installed launch not authorized".into());
    }
    if open {
        return Ok(Box::new(task));
    }
    *stage = Stage::LoginProof;
    let id = std::env::var("OPENME_LAUNCH_ID")?;
    let mut pipe = Pipe::connect(&Namespace::login(&id)?, false)?;
    // The environment is only an address. The pipe peer must be the installed
    // launcher in this logon session, and must have identified this child.
    let peer = pipe.peer()?;
    scheduled_task(
        build,
        std::process::id(),
        || openme_ipc::authenticate_launcher(peer),
        || pipe.read(),
        task,
    )
}

fn scheduled_task(
    build: &str,
    pid: u32,
    authenticate: impl FnOnce() -> Result<()>,
    receive: impl FnOnce() -> Result<Vec<u8>>,
    helper: impl Fn(Option<bool>) -> Option<bool> + 'static,
) -> Result<LoginTask> {
    authenticate()?;
    if receive()? != format!("logon-v1/{build}/{pid}").as_bytes() {
        return Err("wrong logon confirmation".into());
    }
    // Only assembly's first observation may consume the verified result.
    // A mutation also invalidates it. Later settings reads stay authoritative.
    let initial = std::cell::Cell::new(true);
    Ok(Box::new(move |target| {
        if initial.replace(false) && target.is_none() {
            Some(true)
        } else {
            helper(target)
        }
    }))
}

#[test]
fn r32_login_timeout_replay() {
    let nested = std::rc::Rc::new(std::cell::Cell::new(0));
    let calls = nested.clone();
    let source = scheduled_task(
        "build",
        123,
        || Ok(()),
        || Ok(b"logon-v1/build/123".to_vec()),
        move |_| {
            calls.set(calls.get() + 1);
            None // A cold nested helper would time out.
        },
    )
    .unwrap();
    assert_eq!((source(None), nested.get()), (Some(true), 0));
    assert_eq!((source(None), nested.get()), (None, 1));
}

#[test]
fn r32_rejects_untrusted_logon_or_crossed_receipts() {
    assert!(scheduled_task(
        "b",
        7,
        || Err("wrong server".into()),
        || panic!(),
        |_| panic!()
    )
    .is_err());
    for frame in [
        "",
        "11",
        "logon-v1/b/8",
        "logon-v1/a/7",
        "logon-v2/b/7",
        "logon-v1/b/7/",
    ] {
        assert!(scheduled_task(
            "b",
            7,
            || Ok(()),
            || Ok(frame.as_bytes().to_vec()),
            |_| panic!()
        )
        .is_err());
    }
    assert!(scheduled_task(
        "b",
        7,
        || Ok(()),
        || Err("pipe closed".into()),
        |_| panic!()
    )
    .is_err());
}

#[test]
fn r32_writes_never_use_or_preserve_logon_receipt() {
    let source = scheduled_task(
        "b",
        7,
        || Ok(()),
        || Ok(b"logon-v1/b/7".to_vec()),
        |target| target,
    )
    .unwrap();
    assert_eq!(source(Some(false)), Some(false));
    assert_eq!(source(None), None);
    assert_eq!(source(Some(true)), Some(true));
    assert_eq!(
        [
            Stage::LoginDisabled as u8,
            Stage::LoginTimeout as u8,
            Stage::LoginHelper as u8,
            Stage::LoginQuery as u8,
            Stage::LoginProof as u8
        ],
        [63, 64, 65, 66, 67]
    );
}

pub(super) fn wake(build: &str) -> Result<bool> {
    let Some(mut pipe) = Pipe::existing_control(&Namespace::paired(build)?)? else {
        return Ok(false);
    };
    Image::sibling(CORE)?.authenticate(pipe.peer()?, None)?;
    pipe.write(&Activation::Preferred.encode())?;
    wait(&[pipe.arm()?], 23000)?;
    if pipe.read()? != b"accepted" {
        return Err("wake not accepted".into());
    }
    pipe.write(b"received")?;
    Ok(true)
}

// The UI cannot specify an executable, path or argument. Never replay a write.
pub(super) fn task(target: Option<bool>) -> Option<bool> {
    run_task(target, STARTUP_TASK_LIMIT).ok()
}

fn run_task(target: Option<bool>, limit: Duration) -> TaskResult {
    let root = openme_ipc::installation().map_err(|_| Stage::Login)?;
    let path = root.join("OpenMe.exe");
    let _pin = local_files::pin_read(&path).map_err(|_| Stage::LoginHelper)?;
    let arg = match target {
        None => "--query",
        Some(true) => "--enable",
        Some(false) => "--disable",
    };
    let mut child = std::process::Command::new(path)
        .current_dir(root)
        .arg(arg)
        .creation_flags(0x08000000)
        .spawn()
        .map_err(|_| Stage::LoginHelper)?;
    let end = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return confirmation(target, status.code()).ok_or(Stage::LoginQuery)
            }
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            pending => {
                // Reap only the helper we started. Do not overlap a retry
                // with an unconfirmed child or replay a settings mutation.
                if child.kill().is_err() && !matches!(child.try_wait(), Ok(Some(_))) {
                    return Err(Stage::Login);
                }
                child.wait().map_err(|_| Stage::Login)?;
                return Err(if pending.is_ok() {
                    Stage::LoginTimeout
                } else {
                    Stage::LoginHelper
                });
            }
        }
    }
}
fn confirmation(target: Option<bool>, code: Option<i32>) -> Option<bool> {
    let observed = match code? {
        10 => false,
        11 => true,
        _ => return None,
    };
    target.is_none_or(|v| v == observed).then_some(observed)
}
#[test]
fn q44_startup_requires_confirmed_task_state() {
    assert_eq!(confirmation(None, Some(10)), Some(false));
    assert_eq!(confirmation(None, Some(11)), Some(true));
    for request in [Some(false), Some(true)] {
        for exit in [None, Some(0), Some(1), Some(12)] {
            assert_eq!(confirmation(request, exit), None);
        }
        assert_eq!(confirmation(request, Some(11)), request.filter(|v| *v));
        assert_eq!(confirmation(request, Some(10)), request.filter(|v| !*v));
    }
}

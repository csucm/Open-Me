//! The installed launcher alone owns the current account's scheduled tasks.
use super::*;
use std::{io::Read, os::windows::process::CommandExt, time::Duration};

pub(super) fn validate(build: &str, open: bool) -> Result<()> {
    let root = openme_ipc::installation()?;
    let mut marker = String::new();
    local_files::pin_read(&root.join("launch-owner.txt"))?
        .take(512)
        .read_to_string(&mut marker)?;
    if marker != format!("{}\n{}", openme_ipc::interactive_sid()?, build)
        || (!open && task(None) != Some(true))
    {
        return Err("installed launch not authorized".into());
    }
    Ok(())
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
    let root = openme_ipc::installation().ok()?;
    let path = root.join("OpenMe.exe");
    let _pin = local_files::pin_read(&path).ok()?;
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
        .ok()?;
    let end = Instant::now() + STARTUP_TASK_LIMIT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return confirmation(target, status.code()),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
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

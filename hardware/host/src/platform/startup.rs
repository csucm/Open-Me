//! Process boundary shared with installer/Launcher.cs. Do not classify errors by
//! their localized text. Only the stage and an explicit acknowledgement cross it.
use openrevo_core::system::resident_entry::ResidentEntry;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Stage {
    Conflict = 40,
    // 41 reserved for older launchers. An unknown mode is now a session state.
    Store = 42,
    Token = 43,
    Images = 44,
    Login = 45,
    Wake = 46,
    Ownership = 47,
    Hal = 48,
    Identity = 49,
    Gpu = 50,
    Display = 51,
    Projection = 52,
    Control = 53,
    Tray = 54,
    Listener = 55,
    Panel = 56,
    Runtime = 57,
    Unsupported = 58,
    Binding = 59,
    Entry = 60,
    // 61 and 62 are reserved by Launcher.WaitStartup. Scheduled login
    // has no dialog, so retain the cause in Task Scheduler's result.
    LoginDisabled = 63,
    LoginTimeout = 64,
    LoginHelper = 65,
    LoginQuery = 66,
    LoginProof = 67,
}
impl Stage {
    pub(super) fn owner(entry: &Result<ResidentEntry, i32>) -> Self {
        match entry {
            Ok(ResidentEntry::AlreadyRunning | ResidentEntry::Blocked) => Self::Conflict,
            _ => Self::Ownership,
        }
    }
}
// Notification only. No launch argument, name or signal can authorize access
// to the device, a panel or an existing resident. Never redirect driver output.
fn event_name(id: &str, panel_missing: bool) -> Option<String> {
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let result = if panel_missing {
        "PanelFailed"
    } else {
        "Ready"
    };
    Some(format!(r"Local\OpenMe.Launch.{id}.{result}"))
}
pub(super) fn notify(panel_missing: bool) {
    use windows::{
        core::HSTRING,
        Win32::System::Threading::{CreateEventW, SetEvent},
    };
    let Some(name) = std::env::var("OPENME_LAUNCH_ID")
        .ok()
        .and_then(|id| event_name(&id, panel_missing))
    else {
        return;
    };
    // The launcher holds the event. A timeout or a lost observer must never
    // terminate the resident. No handle lives beyond this one notification.
    if let Ok(event) = unsafe { CreateEventW(None, true, false, &HSTRING::from(name)) } {
        let owned = openme_ipc::Handle(event);
        let _ = unsafe { SetEvent(owned.0) };
    }
}
#[test]
fn q54_startup_signals_are_per_launch_and_fixed() {
    let id = "0123456789abcdef0123456789abcdef";
    assert_eq!(
        event_name(id, false).unwrap(),
        r"Local\OpenMe.Launch.0123456789abcdef0123456789abcdef.Ready"
    );
    assert_ne!(event_name(id, true), event_name(id, false));
    for bad in [
        "",
        "ab",
        r"Global\OpenMe",
        "0123456789abcdef0123456789abcdef0",
        "g123456789abcdef0123456789abcdef",
    ] {
        assert!(event_name(bad, true).is_none());
    }
}
#[test]
fn q54_distinct_boundaries_do_not_collapse_to_one() {
    use Stage::*;
    assert_eq!(Stage::owner(&Err(5)), Ownership);
    assert_eq!(Stage::owner(&Ok(ResidentEntry::AlreadyRunning)), Conflict);
    assert_eq!(Stage::owner(&Ok(ResidentEntry::Blocked)), Conflict);
    for (i, stage) in [
        Conflict,
        Store,
        Token,
        Images,
        Login,
        Wake,
        Ownership,
        Hal,
        Identity,
        Gpu,
        Display,
        Projection,
        Control,
        Tray,
        Listener,
        Panel,
        Runtime,
        Unsupported,
        Binding,
        Entry,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(stage as usize, if i == 0 { 40 } else { 41 + i });
    }
    assert_eq!(super::execute(&["--invalid"]).unwrap_err().0, Entry);
}

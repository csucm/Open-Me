//! Resident-only Windows controls. No device identifiers leave this module.
use hardware_adapter::board::Switches;
use openme_protocol::{PolicyKey, PowerPlan, PowerSnapshot};
use openrevo_core::system::{
    session_power::SessionPower,
    switches::{audio, touchpad},
    win_key_hook,
};
use std::{
    cell::RefCell,
    os::windows::process::CommandExt,
    rc::Rc,
    time::{Duration, Instant},
};
use windows::{
    core::{GUID, PCWSTR},
    Win32::{
        Devices::DeviceAndDriverInstallation::*,
        Foundation::*,
        System::{Power::*, Registry::HKEY},
        UI::{
            Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
            WindowsAndMessaging::*,
        },
    },
};

fn active() -> Option<GUID> {
    unsafe {
        let mut ptr = std::ptr::null_mut();
        PowerGetActiveScheme(HKEY::default(), &mut ptr).ok().ok()?;
        if ptr.is_null() {
            return None;
        }
        let guid = *ptr;
        let _ = LocalFree(HLOCAL(ptr.cast()));
        Some(guid)
    }
}
fn key(g: GUID) -> String {
    format!("{g:?}").to_ascii_lowercase()
}
pub(super) fn schemes(link: bool) -> Option<PowerSnapshot> {
    let initial = active()?;
    let mut plans = Vec::<PowerPlan>::new();
    unsafe {
        let root = HKEY::default();
        for index in 0..=64 {
            let mut g = GUID::default();
            let mut size = size_of::<GUID>() as u32;
            let status = PowerEnumerate(
                root,
                None,
                None,
                ACCESS_SCHEME,
                index,
                Some((&mut g as *mut GUID).cast()),
                &mut size,
            );
            if status == ERROR_NO_MORE_ITEMS {
                if active()? != initial {
                    return None;
                }
                let id = key(initial);
                return plans
                    .iter()
                    .any(|v| v.id == id)
                    .then(|| PowerSnapshot::system(plans, id, link));
            }
            if status != ERROR_SUCCESS || size != 16 || index == 64 {
                return None;
            }
            let id = key(g);
            if plans.iter().any(|p| p.id == id) {
                continue;
            }
            let mut buf = [0u16; 2048];
            let mut bytes = size_of_val(&buf) as u32;
            PowerReadFriendlyName(
                root,
                Some(&g),
                None,
                None,
                Some(buf.as_mut_ptr().cast()),
                &mut bytes,
            )
            .ok()
            .ok()?;
            if bytes % 2 != 0 {
                return None;
            }
            let wide = buf.get(..bytes as usize / 2)?;
            let wide = wide.strip_suffix(&[0]).unwrap_or(wide);
            let name: String = String::from_utf16(wide)
                .ok()?
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(160)
                .collect();
            if name.is_empty() {
                return None;
            }
            plans.push(PowerPlan { id, name });
        }
    }
    None
}
fn camera_status() -> Option<(String, bool)> {
    const CAMERA: GUID = GUID::from_u128(0xca3e7ab9_b4c3_4ae6_8251_579ef933890f);
    struct Devices(HDEVINFO);
    impl Drop for Devices {
        fn drop(&mut self) {
            unsafe {
                let _ = SetupDiDestroyDeviceInfoList(self.0);
            }
        }
    }
    unsafe {
        let list = Devices(
            SetupDiGetClassDevsW(
                Some(&CAMERA),
                PCWSTR::null(),
                HWND::default(),
                DIGCF_PRESENT,
            )
            .ok()?,
        );
        let mut device = SP_DEVINFO_DATA {
            cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        SetupDiEnumDeviceInfo(list.0, 0, &mut device).ok()?;
        let mut second = SP_DEVINFO_DATA {
            cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        let end = SetupDiEnumDeviceInfo(list.0, 1, &mut second).err()?;
        if end.code() != ERROR_NO_MORE_ITEMS.to_hresult() {
            return None;
        }
        let mut buf = [0u16; 512];
        SetupDiGetDeviceInstanceIdW(list.0, &device, Some(&mut buf), None).ok()?;
        let id = String::from_utf16(&buf[..buf.iter().position(|c| *c == 0)?]).ok()?;
        let mut status = CM_DEVNODE_STATUS_FLAGS::default();
        let mut problem = CM_PROB::default();
        if CM_Get_DevNode_Status(&mut status, &mut problem, device.DevInst, 0) != CR_SUCCESS {
            return None;
        }
        exact_camera(id, problem.0)
    }
}
fn exact_camera(id: String, problem: u32) -> Option<(String, bool)> {
    if !id.contains('\\')
        || id.starts_with(['/', '-'])
        || id.contains(['*', '?', '"'])
        || id.chars().any(char::is_control)
        || !matches!(problem, 0 | 22)
    {
        return None;
    }
    Some((id, problem == 0))
}
fn enable(id: &str) -> bool {
    if !matches!(camera_status(),Some((ref v,false)) if v==id) {
        return false;
    }
    let Some(root) = std::env::var_os("SystemRoot") else {
        return false;
    };
    let exe = std::path::PathBuf::from(root).join("System32/pnputil.exe");
    if !exe.is_absolute() {
        return false;
    }
    let end = Instant::now() + Duration::from_millis(2600);
    let Ok(mut child) = std::process::Command::new(exe)
        .creation_flags(0x08000000)
        .args(["/enable-device", id])
        .spawn()
    else {
        return false;
    };
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => break,
            Ok(Some(_)) => return false,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
    loop {
        match camera_status() {
            Some((v, on)) if v == id => {
                if on {
                    return true;
                }
            }
            _ => return false,
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50))
    }
}

fn last_input() -> Option<u32> {
    let mut input = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetLastInputInfo(&mut input) }
        .as_bool()
        .then_some(input.dwTime)
}
#[derive(Default, Clone)]
pub(super) struct DesktopControls(Rc<RefCell<Screen>>);
trait Session {
    fn begin(&mut self) -> u32;
    fn display_off(&mut self) -> Option<u32>;
    fn input(&mut self) -> Option<u32>;
    fn resume(&mut self);
    fn cancel(&mut self);
    fn close(&mut self);
}
impl Session for SessionPower {
    fn begin(&mut self) -> u32 {
        self.begin_screen_off()
    }
    fn display_off(&mut self) -> Option<u32> {
        self.prepare_screen_off().ok()?;
        let sent = unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SYSCOMMAND,
                WPARAM(SC_MONITORPOWER as usize),
                LPARAM(2),
                SMTO_ABORTIFHUNG,
                150,
                None,
            )
        };
        if sent.0 == 0 {
            return None;
        }
        self.capture_screen_off_input().ok()?;
        self.finish_screen_off();
        last_input()
    }
    fn input(&mut self) -> Option<u32> {
        last_input()
    }
    fn resume(&mut self) {
        if self.restore_on_input().is_err() {
            self.cancel()
        }
    }
    fn cancel(&mut self) {
        let _ = self.cancel_screen_off();
    }
    fn close(&mut self) {
        if win_key_hook::set_locked(false).is_err() {
            eprintln!("Win lock shutdown failed")
        }
        if self.shutdown().is_err() {
            eprintln!("Power request cleanup failed")
        }
    }
}
#[derive(Default)]
struct Screen<P: Session = SessionPower> {
    power: P,
    due: Option<Instant>,
    input: Option<u32>,
    camera_id: Option<String>,
    closed: bool,
}
impl<P: Session> Drop for Screen<P> {
    fn drop(&mut self) {
        self.stop()
    }
}
impl<P: Session> Screen<P> {
    fn stop(&mut self) {
        if !self.closed {
            self.due = None;
            self.input = None;
            self.closed = true;
            self.power.close()
        }
    }
    fn schedule(&mut self, now: Instant) -> bool {
        if self.closed || self.input.is_some() || self.due.is_some() {
            return false;
        }
        let delay = self.power.begin();
        if delay == 0 {
            return false;
        }
        self.due = Some(now + Duration::from_millis(delay.into()));
        true
    }
    fn poll(&mut self, now: Instant) -> u32 {
        if let Some(end) = self.due {
            let left = end.saturating_duration_since(now);
            if !left.is_zero() {
                return (left.as_millis() as u32).max(1);
            }
            self.due = None;
            self.input = self.power.display_off();
            if self.input.is_none() {
                self.power.cancel();
                eprintln!("息屏未确认")
            }
        }
        if let Some(previous) = self.input {
            match self.power.input() {
                Some(now) if now == previous => return 200,
                Some(_) => self.power.resume(),
                None => self.power.cancel(),
            }
            self.input = None;
        }
        u32::MAX
    }
}
impl DesktopControls {
    pub(super) fn pending(&self) -> bool {
        let screen = self.0.borrow();
        screen.due.is_some() || screen.input.is_some()
    }
    pub(super) fn poll(&self) -> u32 {
        self.0.borrow_mut().poll(Instant::now())
    }
    pub(super) fn stop(&self) {
        self.0.borrow_mut().stop()
    }
}
fn setting(k: PolicyKey, ac: bool) -> Option<(GUID, GUID)> {
    const SLEEP: GUID = GUID::from_u128(0x238c9fa8_0aad_41ed_83f4_97be242c8f20);
    use PolicyKey::*;
    Some(match k {
        DisconnectNet => (
            GUID::from_u128(0xfea3413e_7e05_4911_9a71_700331f1c294),
            GUID::from_u128(0xf15576e8_98b7_4186_b944_eafa664402d9),
        ),
        BlockAway => (
            SLEEP,
            GUID::from_u128(0x25dfa149_5dd1_4736_b5ab_e8a37b5b8187),
        ),
        IgnoreSysreq => (
            SLEEP,
            GUID::from_u128(0xa4b195f5_8225_47d8_8012_9d41369786e2),
        ),
        DisableWakeTimers => (
            SLEEP,
            GUID::from_u128(0xbd3b718a_0680_4d9d_8ab2_e1d2b4ac806d),
        ),
        DeepSleep => (
            GUID::from_u128(0x2e601130_5351_4d9d_8e04_252966bad054),
            GUID::from_u128(0xd502f7ee_1dc7_4efd_a55d_f04b6f5c0545),
        ),
        Hibernate30m if !ac => (
            SLEEP,
            GUID::from_u128(0x9d7815a6_7ee4_497e_8888_515a05f02364),
        ),
        _ => return None,
    })
}
#[test]
fn only_six_policy_indices_with_dc_only_hibernation() {
    for k in PolicyKey::SUPPLY.into_iter().chain([PolicyKey::Master]) {
        assert!(setting(k, false).is_none() && setting(k, true).is_none());
    }
    for (i, k) in PolicyKey::SLEEP.into_iter().enumerate() {
        let dc = setting(k, false).unwrap();
        assert_eq!(setting(k, true), (i != 5).then_some(dc));
        assert!(PolicyKey::SLEEP[..i]
            .iter()
            .all(|prior| setting(*prior, false) != Some(dc)));
    }
    assert_eq!(
        key(setting(PolicyKey::Hibernate30m, false).unwrap().1),
        "9d7815a6-7ee4-497e-8888-515a05f02364"
    );
}

impl Switches for DesktopControls {
    fn active_is(&self, id: &str) -> bool {
        active().is_some_and(|g| key(g) == id)
    }
    fn index(&self, id: &str, k: PolicyKey, ac: bool) -> Option<u32> {
        let (sub, setting) = setting(k, ac)?;
        let g = active().filter(|g| key(*g) == id)?;
        let mut v = 0;
        // The GUIDs and output live through these synchronous calls.
        let ok = unsafe {
            if ac {
                PowerReadACValueIndex(
                    HKEY::default(),
                    Some(&g),
                    Some(&sub),
                    Some(&setting),
                    &mut v,
                ) == ERROR_SUCCESS
            } else {
                PowerReadDCValueIndex(
                    HKEY::default(),
                    Some(&g),
                    Some(&sub),
                    Some(&setting),
                    &mut v,
                ) == 0
            }
        };
        ok.then_some(v)
    }
    fn write_index(&self, id: &str, k: PolicyKey, ac: bool, v: u32) -> bool {
        let Some((sub, setting)) = setting(k, ac) else {
            return false;
        };
        if k == PolicyKey::Hibernate30m && !matches!(v, 0 | 1800)
            || k != PolicyKey::Hibernate30m && v > 1
        {
            return false;
        }
        let Some(g) = active().filter(|g| key(*g) == id) else {
            return false;
        };
        // No GUID is supplied by the caller to the native API.
        unsafe {
            if ac {
                PowerWriteACValueIndex(HKEY::default(), &g, Some(&sub), Some(&setting), v)
                    == ERROR_SUCCESS
            } else {
                PowerWriteDCValueIndex(HKEY::default(), &g, Some(&sub), Some(&setting), v) == 0
            }
        }
    }
    fn power(&self, link: bool) -> Option<PowerSnapshot> {
        schemes(link)
    }
    fn activate(&self, id: &str, expected: &str) -> bool {
        let Ok(value) = u128::from_str_radix(&id.replace('-', ""), 16) else {
            return false;
        };
        let g = GUID::from_u128(value);
        key(g) == id
            && active().is_some_and(|v| key(v) == expected)
            && unsafe { PowerSetActiveScheme(HKEY::default(), Some(&g)) } == ERROR_SUCCESS
            && active() == Some(g)
    }
    fn camera(&self) -> Option<(String, bool)> {
        let (id, on) = camera_status()?;
        let mut s = self.0.borrow_mut();
        let expected = s.camera_id.get_or_insert_with(|| id.clone());
        (*expected == id).then_some((id, on))
    }
    fn enable_camera(&self, id: &str) -> bool {
        match camera_status() {
            Some((v, on)) if v == id => on || enable(id),
            _ => false,
        }
    }
    fn state(&self, i: usize) -> Option<bool> {
        match i {
            0 => touchpad::read_ptp_registry_enabled(),
            1 => Some(win_key_hook::is_locked()),
            4 => microphone(),
            7 => Some(self.0.borrow().power.keep_awake_enabled()),
            _ => None,
        }
    }
    fn set(&self, i: usize, on: bool) -> bool {
        match i {
            0 => touchpad::set_native_touchpad_state(on).is_ok(),
            1 => win_key_hook::set_locked(on).is_ok(),
            4 => audio::toggle_microphone().ok() == Some(on),
            7 => {
                let mut s = self.0.borrow_mut();
                s.due.is_none() && s.input.is_none() && s.power.toggle_keep_awake().ok() == Some(on)
            }
            8 => self.0.borrow_mut().schedule(Instant::now()),
            _ => false,
        }
    }
}
// The frozen convenience getter does not uninitialize COM. Read on a balanced
// apartment here, and use its ID-checked toggle for the actual mute operation.
fn microphone() -> Option<bool> {
    use windows::Win32::{
        Media::Audio::{Endpoints::IAudioEndpointVolume, *},
        System::Com::*,
    };
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let _apartment = Apartment;
        let devices: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = devices.GetDefaultAudioEndpoint(eCapture, eConsole).ok()?;
        let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
        Some(!volume.GetMute().ok()?.as_bool())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Fake {
        step: u32,
        log: Rc<RefCell<Vec<&'static str>>>,
        fail: bool,
    }
    impl Session for Fake {
        fn begin(&mut self) -> u32 {
            self.log.borrow_mut().push("begin");
            350
        }
        fn display_off(&mut self) -> Option<u32> {
            self.log.borrow_mut().push("send");
            (!self.fail).then_some(self.step)
        }
        fn input(&mut self) -> Option<u32> {
            Some(self.step)
        }
        fn resume(&mut self) {
            self.log.borrow_mut().push("resume")
        }
        fn cancel(&mut self) {
            self.log.borrow_mut().push("cancel")
        }
        fn close(&mut self) {
            self.log.borrow_mut().push("shutdown")
        }
    }
    #[test]
    fn screen_is_deferred_until_due_resumes_on_input_and_releases_once() {
        let t = Instant::now();
        for fail in [false, true] {
            let mut s = Screen::<Fake>::default();
            s.power.fail = fail;
            let log = s.power.log.clone();
            assert!(s.schedule(t));
            assert!(!s.schedule(t));
            assert_eq!(s.poll(t + Duration::from_millis(349)), 1);
            assert_eq!(log.borrow().as_slice(), ["begin"]);
            let wait = s.poll(t + Duration::from_millis(350));
            if !fail {
                assert_eq!(wait, 200);
                assert!(!s.schedule(t));
                s.power.step = 1
            }
            assert_eq!(s.poll(t + Duration::from_secs(1)), u32::MAX);
            s.stop();
            drop(s);
            assert_eq!(
                log.borrow().as_slice(),
                [
                    "begin",
                    "send",
                    if fail { "cancel" } else { "resume" },
                    "shutdown"
                ]
            );
        }
        let mut s = Screen::<Fake>::default();
        let log = s.power.log.clone();
        s.schedule(t);
        drop(s);
        assert_eq!(log.borrow().as_slice(), ["begin", "shutdown"])
    }
    #[test]
    fn only_exact_camera_instances_and_canonical_plan_ids() {
        assert_eq!(
            key(GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e)),
            "381b4222-f694-41f0-9685-ff5bb260df2e"
        );
        for id in ["", "/class", "*", "USB\\*", "-a\\b"] {
            assert!(exact_camera(id.into(), 0).is_none())
        }
        for status in [0, 22, 10] {
            assert_eq!(
                exact_camera("USB\\one".into(), status).map(|v| v.1),
                match status {
                    0 => Some(true),
                    22 => Some(false),
                    _ => None,
                }
            );
        }
    }
}

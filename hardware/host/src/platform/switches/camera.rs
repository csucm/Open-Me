//! Device state only. Never request a video stream or change privacy permissions.
use super::DesktopControls;
use openme_protocol::{
    CameraProbe::{self, *},
    Checked,
};
use std::{
    os::windows::process::CommandExt,
    time::{Duration, Instant},
};
use windows::{
    core::{GUID, PCWSTR},
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, Properties::*},
        Foundation::*,
    },
};

const CAMERA: GUID = GUID::from_u128(0xca3e7ab9_b4c3_4ae6_8251_579ef933890f);
const VIDEO: GUID = GUID::from_u128(0xe5323777_f976_4f5b_9b55_b94699c46e44);
const SENSOR: GUID = GUID::from_u128(0x24e552d7_6523_47f7_a647_d3465bf1f5ca);
type Probe<T> = Result<T, CameraProbe>;

struct Devices(HDEVINFO);
impl Drop for Devices {
    fn drop(&mut self) {
        unsafe {
            let _ = SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}

// The first component of an instance ID is its enumerator. Never match a
// localized friendly name or issue a class-wide PnP command.
fn choose(nodes: impl IntoIterator<Item = Probe<(String, u32)>>) -> Probe<(String, u32)> {
    let mut found = None;
    let mut absent = NoCamera;
    for node in nodes {
        let (id, dev) = node?;
        let mut parts = id.split('\\');
        let bus = parts.next().ok_or(ProbeFailed)?.to_ascii_uppercase();
        if matches!(
            bus.as_str(),
            "SWD" | "ROOT" | "SW" | "UMB" | "VMBUS" | "HTREE"
        ) {
            absent = VirtualOnly;
            continue;
        }
        if !matches!(bus.as_str(), "USB" | "ACPI" | "PCI" | "DISPLAY") {
            return Err(ExternalOrUnproven);
        }
        if !parts.next().is_some_and(|s| !s.is_empty())
            || !parts.next().is_some_and(|s| !s.is_empty())
            || parts.next().is_some()
            || id.contains('/')
            || exact_camera(id.clone(), 0).is_none()
        {
            return Err(ProbeFailed);
        }
        if found.replace((id, dev)).is_some() {
            return Err(Ambiguous);
        }
    }
    found.ok_or(absent)
}
fn unique() -> Probe<(String, u32)> {
    unsafe {
        let list = Devices(
            SetupDiGetClassDevsW(
                Some(&CAMERA),
                PCWSTR::null(),
                HWND::default(),
                DIGCF_PRESENT,
            )
            .map_err(|_| ProbeFailed)?,
        );
        let mut index = 0;
        choose(std::iter::from_fn(|| {
            let mut device = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            if let Err(e) = SetupDiEnumDeviceInfo(list.0, index, &mut device) {
                return (e.code() != ERROR_NO_MORE_ITEMS.to_hresult()).then_some(Err(ProbeFailed));
            }
            index += 1;
            let mut buf = [0u16; 512];
            let result = SetupDiGetDeviceInstanceIdW(list.0, &device, Some(&mut buf), None)
                .ok()
                .and_then(|_| String::from_utf16(&buf[..buf.iter().position(|c| *c == 0)?]).ok())
                .map(|id| (id, device.DevInst))
                .ok_or(ProbeFailed);
            Some(result)
        }))
    }
}
fn status(dev: u32) -> Probe<(u32, u32)> {
    let mut flags = CM_DEVNODE_STATUS_FLAGS::default();
    let mut problem = CM_PROB::default();
    if unsafe { CM_Get_DevNode_Status(&mut flags, &mut problem, dev, 0) } != CR_SUCCESS {
        return Err(ProbeFailed);
    }
    Ok((flags.0, problem.0))
}

fn property<const N: usize>(
    dev: u32,
    key: &DEVPROPKEY,
    expected: DEVPROPTYPE,
) -> Probe<Option<[u8; N]>> {
    let mut kind = DEVPROPTYPE::default();
    let mut bytes = [0; N];
    let mut size = N as u32;
    let code = unsafe {
        CM_Get_DevNode_PropertyW(dev, key, &mut kind, Some(bytes.as_mut_ptr()), &mut size, 0)
    };
    match code {
        CR_SUCCESS if kind == expected && size == N as u32 => Ok(Some(bytes)),
        CR_NO_SUCH_VALUE => Ok(None),
        _ => Err(ProbeFailed),
    }
}
fn builtin(local: Option<[u8; 1]>, caps: Option<[u8; 4]>) -> bool {
    local == Some([0xff])
        && caps.is_some_and(|v| u32::from_le_bytes(v) & CM_DEVCAP_REMOVABLE.0 == 0)
}
fn composite_interface(id: &str) -> bool {
    let mut parts = id.split('\\');
    parts
        .next()
        .is_some_and(|bus| bus.eq_ignore_ascii_case("USB"))
        && parts.next().is_some_and(|id| {
            id.rsplit('&').next().is_some_and(|mi| {
                let bytes = mi.as_bytes();
                bytes.len() == 5
                    && bytes[..3].eq_ignore_ascii_case(b"MI_")
                    && bytes[3..].iter().all(u8::is_ascii_hexdigit)
            })
        })
}

#[derive(Clone, Copy)]
struct Membership {
    local: Option<[u8; 1]>,
    caps: Option<[u8; 4]>,
}
impl Membership {
    fn read(dev: u32) -> Probe<Self> {
        Ok(Self {
            local: property(
                dev,
                &DEVPKEY_Device_InLocalMachineContainer,
                DEVPROP_TYPE_BOOLEAN,
            )?,
            caps: property(dev, &DEVPKEY_Device_Capabilities, DEVPROP_TYPE_UINT32)?,
        })
    }
    fn builtin(self) -> bool {
        builtin(self.local, self.caps)
    }
}

// CM_DEVCAP_REMOVABLE can describe a USB function relative to its composite
// parent. Only the function may have that bit, and both nodes must independently
// identify the system chassis and report a fixed default and effective policy.
const SYSTEM_CONTAINER: [u8; 16] = [
    0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255,
];
#[derive(Clone, Copy)]
struct FixedUsb {
    node: Membership,
    containers: [Option<[u8; 16]>; 2],
    policies: [Option<[u8; 4]>; 2],
}
impl FixedUsb {
    fn read(dev: u32, node: Membership) -> Probe<Self> {
        Ok(Self {
            node,
            containers: [
                property(dev, &DEVPKEY_Device_ContainerId, DEVPROP_TYPE_GUID)?,
                property(dev, &DEVPKEY_Device_BaseContainerId, DEVPROP_TYPE_GUID)?,
            ],
            policies: [
                property(dev, &DEVPKEY_Device_RemovalPolicy, DEVPROP_TYPE_UINT32)?,
                property(
                    dev,
                    &DEVPKEY_Device_RemovalPolicyDefault,
                    DEVPROP_TYPE_UINT32,
                )?,
            ],
        })
    }
    fn matches(self, function: bool) -> bool {
        self.node.local == Some([0xff])
            && self.node.caps.is_some_and(|caps| {
                let flags = u32::from_le_bytes(caps);
                flags & CM_DEVCAP_EJECTSUPPORTED.0 == 0
                    && (flags & CM_DEVCAP_REMOVABLE.0 != 0) == function
            })
            && self.containers == [Some(SYSTEM_CONTAINER); 2]
            && self.policies == [Some(CM_REMOVAL_POLICY_EXPECT_NO_REMOVAL.0.to_le_bytes()); 2]
    }
}
fn internal(id: &str, dev: u32) -> Probe<bool> {
    let node = Membership::read(dev)?;
    let upper = id.to_ascii_uppercase();
    if !upper.starts_with("USB\\") || !upper.contains("&MI_") {
        return Ok(node.builtin());
    }
    if !composite_interface(id) {
        return Ok(false);
    }
    let mut parent = 0;
    if unsafe { CM_Get_Parent(&mut parent, dev, 0) } != CR_SUCCESS || parent == dev {
        return Err(ProbeFailed);
    }
    let physical = Membership::read(parent)?;
    Ok(physical.builtin()
        && (node.builtin()
            || (FixedUsb::read(dev, node)?.matches(true)
                && FixedUsb::read(parent, physical)?.matches(false))))
}
// ALL_DEVICES includes registrations of a disabled camera. Active interfaces
// would disappear as soon as we disable it. Reject sensor/Hello endpoints.
fn registered(id: &[u16], category: &GUID) -> Probe<bool> {
    let mut list = [0u16; 4096];
    let code = unsafe {
        CM_Get_Device_Interface_ListW(
            category,
            PCWSTR(id.as_ptr()),
            &mut list,
            CM_GET_DEVICE_INTERFACE_LIST_ALL_DEVICES,
        )
    };
    if code != CR_SUCCESS {
        return Err(ProbeFailed);
    }
    Ok(list[0] != 0)
}
fn eligible(local: bool, video: bool, sensor: bool) -> Probe<()> {
    if !local {
        Err(ExternalOrUnproven)
    } else if !video || sensor {
        Err(UnsupportedState)
    } else {
        Ok(())
    }
}
fn enabled(flags: u32, problem: u32, reboot: Option<[u8; 1]>) -> Probe<bool> {
    if !matches!(reboot, None | Some([0])) || flags & DN_NEED_RESTART.0 != 0 {
        return Err(UnsupportedState);
    }
    match problem {
        0 if flags & DN_STARTED.0 != 0
            && flags & DN_DISABLEABLE.0 != 0
            && flags & DN_HAS_PROBLEM.0 == 0 =>
        {
            Ok(true)
        }
        22 if flags & DN_HAS_PROBLEM.0 != 0 && flags & DN_STARTED.0 == 0 => Ok(false),
        _ => Err(UnsupportedState),
    }
}
fn inspect() -> Probe<(String, bool)> {
    let (id, dev) = unique()?;
    let local = internal(&id, dev)?;
    let wide: Vec<_> = id.encode_utf16().chain([0]).collect();
    eligible(
        local,
        registered(&wide, &VIDEO)?,
        registered(&wide, &SENSOR)?,
    )?;
    let (flags, problem) = status(dev)?;
    let reboot = property(dev, &DEVPKEY_Device_IsRebootRequired, DEVPROP_TYPE_BOOLEAN)?;
    Ok((id, enabled(flags, problem, reboot)?))
}

// The native EC still owns cutoff and rollback. Existing boards need not
// supply the extra container metadata required for Windows-only disable.
pub(super) fn camera_status() -> Option<(String, bool)> {
    let (id, dev) = unique().ok()?;
    exact_camera(id, status(dev).ok()?.1)
}
pub(super) fn exact_camera(id: String, problem: u32) -> Option<(String, bool)> {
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

fn success(code: Option<i32>) -> bool {
    code == Some(0)
}
fn invoke(id: &str, on: bool, end: Instant) -> bool {
    let Some(root) = std::env::var_os("SystemRoot") else {
        return false;
    };
    let exe = std::path::PathBuf::from(root).join("System32/pnputil.exe");
    if !exe.is_absolute() {
        return false;
    }
    let Ok(mut child) = std::process::Command::new(exe)
        .creation_flags(0x08000000)
        // PnPUtil prints the instance path. Do not inherit diagnostic streams.
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .args([
            if on {
                "/enable-device"
            } else {
                "/disable-device"
            },
            id,
        ])
        .spawn()
    else {
        return false;
    };
    loop {
        match child.try_wait() {
            Ok(Some(s)) if success(s.code()) => return true,
            Ok(Some(_)) => return false,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

fn transition(
    id: &str,
    old: bool,
    mut observe: impl FnMut() -> Option<(String, bool)>,
    run: impl FnOnce(&str, bool, Instant) -> bool,
) -> bool {
    if !matches!(observe(),Some((ref v,state)) if v==id && state==old) {
        return false;
    }
    let end = Instant::now() + Duration::from_millis(2600);
    if !run(id, !old, end) {
        return false;
    }
    while Instant::now() < end {
        match observe() {
            Some((v, state)) if v == id => {
                if state != old {
                    return Instant::now() < end;
                }
            }
            // Driver teardown/restart can briefly leave a node unready. Only
            // repeat the read, never the operation. A different ID fails now.
            None => (),
            Some(_) => return false,
        }
        std::thread::sleep(Duration::from_millis(50))
    }
    false
}
pub(super) fn enable(id: &str) -> bool {
    transition(id, false, camera_status, invoke)
}

impl DesktopControls {
    pub(in crate::platform) fn inspect_camera(&self) -> Probe<bool> {
        let mut state = self.0.borrow_mut();
        state.camera_id = None;
        let (id, on) = inspect()?;
        state.camera_id = Some(id);
        Ok(on)
    }
    pub(in crate::platform) fn set_camera(&self, old: bool) -> Checked<()> {
        let state = self.0.borrow();
        let id = state
            .camera_id
            .as_deref()
            .ok_or("未确认内置相机，请重新读取并接管")?;
        transition(id, old, || inspect().ok(), invoke)
            .then_some(())
            .ok_or("相机状态未确认，请关闭占用相机的应用并重新读取")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn camera_selects_one_physical_node_without_guessing() {
        let pick = |ids: &[&str]| choose(ids.iter().map(|v| Ok((v.to_string(), 1)))).map(|p| p.0);
        const ID: &str = r"USB\VID_0001&PID_0002&MI_00\X";
        assert_eq!(pick(&[]), Err(NoCamera));
        assert_eq!(pick(&[r"SWD\Foo\0", r"ROOT\Cam\2"]), Err(VirtualOnly));
        assert_eq!(pick(&[r"SWD\Foo\0", ID]).unwrap(), ID);
        assert_eq!(pick(&[ID, r"USB\EXT\1"]), Err(Ambiguous));
        assert_eq!(pick(&[ID, r"ACPI\IR\1"]), Err(Ambiguous));
        assert_eq!(pick(&[r"Other\A\1"]), Err(ExternalOrUnproven));
        for bad in [
            r"USB\X\*",
            r"USB\X\Y\Z",
            r"USB\X\/force",
            r"USB\X\",
            "USB\\X\\Y\n",
        ] {
            assert_eq!(pick(&[bad]), Err(ProbeFailed));
        }
        assert!(builtin(Some([255]), Some([0; 4])));
        for local in [Some([1]), Some([0]), None] {
            assert!(!builtin(local, Some([0; 4])))
        }
        assert!(!builtin(Some([255]), None));
        assert!(!builtin(Some([255]), Some(4u32.to_le_bytes())));
        assert_eq!(eligible(false, true, false), Err(ExternalOrUnproven));
        assert!(eligible(true, true, false).is_ok());
        assert!(eligible(true, true, true).is_err());
        assert!(eligible(true, false, false).is_err());
    }
    #[test]
    fn camera_wujie_composite_requires_fixed_chassis_on_both_nodes() {
        assert!(composite_interface(r"USB\VID_0001&PID_0002&MI_00\X"));
        for id in [
            r"USB\CAMERA\&MI_00",
            r"USB\CAMERA&MI_ZZ\X",
            r"PCI\CAMERA&MI_00\X",
            r"USB\CAMERA\X",
        ] {
            assert!(!composite_interface(id));
        }
        for function in [false, true] {
            let caps: u32 = if function { 132 } else { 128 };
            let live = FixedUsb {
                node: Membership {
                    local: Some([255]),
                    caps: Some(caps.to_le_bytes()),
                },
                containers: [Some(SYSTEM_CONTAINER); 2],
                policies: [Some(1u32.to_le_bytes()); 2],
            };
            assert_eq!(live.node.builtin(), !function);
            assert!(live.matches(function));
            assert!(!live.matches(!function));
            for i in 0..2 {
                for bad in [None, Some([0; 16]), Some([3; 16])] {
                    let mut changed = live;
                    changed.containers[i] = bad;
                    assert!(!changed.matches(function));
                }
                for bad in [None, Some(2u32.to_le_bytes()), Some(3u32.to_le_bytes())] {
                    let mut changed = live;
                    changed.policies[i] = bad;
                    assert!(!changed.matches(function));
                }
            }
            for bad in [None, Some([0]), Some([1])] {
                let mut changed = live;
                changed.node.local = bad;
                assert!(!changed.matches(function));
            }
            for bad in [None, Some((caps | 2).to_le_bytes())] {
                let mut changed = live;
                changed.node.caps = bad;
                assert!(!changed.matches(function));
            }
        }
    }
    #[test]
    fn camera_states_and_reboot() {
        let live = DN_STARTED.0 | DN_DISABLEABLE.0;
        assert_eq!(enabled(live, 0, None), Ok(true));
        assert_eq!(enabled(DN_HAS_PROBLEM.0, 22, Some([0])), Ok(false));
        for problem in [10, 14, 22, 43] {
            assert!(enabled(live, problem, None).is_err());
        }
        for flags in [
            0,
            DN_STARTED.0,
            DN_DISABLEABLE.0,
            live | DN_HAS_PROBLEM.0,
            live | DN_NEED_RESTART.0,
        ] {
            assert!(enabled(flags, 0, None).is_err());
        }
        assert!(enabled(live, 0, Some([255])).is_err());
        assert!(!success(Some(3010)) && !success(None) && !success(Some(5)) && success(Some(0)));
    }
    #[test]
    fn camera_only_accepts_the_pinned_transition() {
        for old in [false, true] {
            let mut attempts = 0;
            for first in [
                None,
                Some(("replacement".into(), old)),
                Some(("id".into(), !old)),
            ] {
                assert!(!transition(
                    "id",
                    old,
                    || first.clone(),
                    |_, _, _| {
                        attempts += 1;
                        true
                    }
                ));
            }
            assert_eq!(attempts, 0);
            for (second, ok) in [
                (Some(("other".into(), !old)), false),
                (Some(("id".into(), !old)), true),
            ] {
                let mut steps = [Some(("id".into(), old)), second].into_iter();
                assert_eq!(
                    transition(
                        "id",
                        old,
                        || steps.next().unwrap(),
                        |id, on, _| {
                            attempts += 1;
                            id == "id" && on != old
                        }
                    ),
                    ok
                );
            }
            assert_eq!(attempts, 2);
            let mut restart =
                [Some(("id".into(), old)), None, Some(("id".into(), !old))].into_iter();
            assert!(transition(
                "id",
                old,
                || restart.next().unwrap(),
                |_, _, _| true
            ));
            assert!(!transition(
                "id",
                old,
                || Some(("id".into(), old)),
                |_, _, _| false
            ));
        }
    }
}

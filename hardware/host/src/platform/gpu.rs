//! GPU evidence and serialized cold staging. Only the resident actor consumes results.
mod stage;
use super::{probe, Store, SystemInfoSnapshot};
use hardware_adapter::{board::runtime, commands::Route, driver::Save};
use openme_protocol::diagnostics::{FirmwareError, GpuObservation, GpuProbeReason, PanelSource};
use openme_protocol::Checked;
use openme_protocol::{Command, FanTopology, GpuSwitch, IgpuLock, Snapshot};
use openrevo_core::driver::wmi_mulong::mulong_query_raw;
use sha2::{Digest, Sha256};
use stage::{Gate, Permission};
use std::os::windows::io::AsRawHandle;
use std::sync::Arc;
use std::{
    cell::RefCell,
    rc::Rc,
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, Display::*},
        Foundation::*,
        Security::*,
        System::{Power::CM_POWER_DATA, Threading::*},
    },
};

#[link(name = "kernel32")]
extern "system" {
    fn GetFirmwareEnvironmentVariableW(
        name: *const u16,
        guid: *const u16,
        data: *mut u8,
        len: u32,
    ) -> u32;
    fn SetFirmwareEnvironmentVariableW(
        name: *const u16,
        guid: *const u16,
        data: *const u8,
        len: u32,
    ) -> BOOL;
    fn GetTickCount64() -> u64;
}
pub(crate) fn tick_ms() -> u32 {
    unsafe { GetTickCount64() as u32 }
}
const BUDGET: Duration = Duration::from_millis(2800);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Error {
    Missing,
    Denied,
    Buffer,
    Other,
}
fn classify(e: u32) -> Error {
    match e {
        203 => Error::Missing,
        5 | 1300 | 1314 => Error::Denied,
        122 | 234 => Error::Buffer,
        _ => Error::Other,
    }
}
#[derive(Clone, Copy, Debug)]
struct Header {
    size: usize,
    ap: Option<u8>,
    raw: Option<u8>,
}
impl Header {
    fn known_ap(self) -> bool {
        matches!(self.ap, Some(1..=254))
    }
}
fn active<T>(mut read: impl FnMut(&str) -> Result<T, Error>) -> (&'static str, Result<T, Error>) {
    let first = "OemMagicVariable";
    match read(first) {
        Err(Error::Missing) => ("UniWillVariable", read("UniWillVariable")),
        value => (first, value),
    }
}
// Adjust a temporary thread token only. Revert even on early failure or unwind.
struct ScopedToken(HANDLE);
impl Drop for ScopedToken {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_invalid() {
                let _ = CloseHandle(self.0);
            }
            if RevertToSelf().is_err() {
                std::process::abort()
            }
        }
    }
}
fn privilege() -> Result<ScopedToken, Error> {
    unsafe {
        if ImpersonateSelf(SecurityImpersonation).is_err() {
            return Err(Error::Denied);
        }
        let mut token = ScopedToken(HANDLE::default());
        let mut luid = LUID::default();
        if OpenThreadToken(
            GetCurrentThread(),
            TOKEN_QUERY | TOKEN_ADJUST_PRIVILEGES,
            true,
            &mut token.0,
        )
        .is_err()
            || LookupPrivilegeValueW(
                PCWSTR::null(),
                w!("SeSystemEnvironmentPrivilege"),
                &mut luid,
            )
            .is_err()
        {
            return Err(Error::Denied);
        }
        let new = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        SetLastError(WIN32_ERROR(0));
        if AdjustTokenPrivileges(token.0, false, Some(&new), 0, None, None).is_err()
            || GetLastError().0 != 0
        {
            return Err(Error::Denied);
        }
        Ok(token)
    }
}
fn read_variable(_token: &ScopedToken, name: &str) -> Result<Vec<u8>, Error> {
    unsafe {
        let name: Vec<_> = name.encode_utf16().chain([0]).collect();
        let mut data = [0u8; 512];
        let n = GetFirmwareEnvironmentVariableW(
            name.as_ptr(),
            w!("{9F33F85C-13CA-4FD1-9C4A-96217722C593}").0,
            data.as_mut_ptr(),
            data.len() as u32,
        ) as usize;
        if n == 0 {
            return Err(classify(GetLastError().0));
        }
        let bytes = data.get(..n).ok_or(Error::Buffer)?;
        Ok(bytes.to_vec())
    }
}
pub(super) fn modern_size() -> Option<usize> {
    std::thread::Builder::new()
        .name("fan-preflight".into())
        .spawn(|| firmware().1.ok().map(|h| h.size))
        .ok()?
        .join()
        .ok()?
}
fn firmware() -> (&'static str, Result<Header, Error>) {
    let Ok(token) = privilege() else {
        return ("privilege", Err(Error::Denied));
    };
    active(|name| {
        let bytes = read_variable(&token, name)?;
        let n = bytes.len();
        Ok(Header {
            size: n,
            ap: bytes.get(67).copied(),
            raw: bytes.get(98).copied(),
        })
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cpu {
    Intel,
    Amd,
    NoIntegrated { intel: bool },
    Dual,
    // Keep previous two-mode behavior on suffix variants outside the opt-in list.
    RestrictedAmd,
}
fn cpu(name: &str) -> Option<Cpu> {
    let upper = name.to_ascii_uppercase();
    let mut tokens = upper
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty());
    let intel = tokens.clone().any(|s| s == "INTEL");
    if intel == tokens.clone().any(|s| s == "AMD") {
        return None;
    }
    if intel {
        let f = tokens.any(|s| {
            s.strip_suffix("KF")
                .or_else(|| s.strip_suffix('F'))
                .is_some_and(|part| {
                    part.as_bytes()
                        .iter()
                        .rev()
                        .take_while(|b| b.is_ascii_digit())
                        .count()
                        >= 3
                })
        });
        Some(if f {
            Cpu::NoIntegrated { intel }
        } else {
            Cpu::Intel
        })
    } else if tokens
        .clone()
        .any(|s| s.contains("7435H") || s.contains("7235H"))
    {
        Some(Cpu::NoIntegrated { intel: false })
    } else if tokens.clone().any(|s| matches!(s, "7745HX" | "7945HX")) {
        Some(Cpu::Dual)
    } else if tokens.any(|s| s.contains("7745HX") || s.contains("7945HX")) {
        Some(Cpu::RestrictedAmd)
    } else {
        Some(Cpu::Amd)
    }
}
impl Cpu {
    fn integrated(self) -> bool {
        matches!(self, Self::Intel | Self::Amd)
    }
    // Existing firmware or runtime state is evidence, never authority to write.
    fn observed_raw(self, n: usize) -> Option<(Route, u8)> {
        if n == 0 && self == Self::Dual {
            Some((Route::Integrated, 2))
        } else {
            self.raw(n)
        }
    }
    fn raw(self, n: usize) -> Option<(Route, u8)> {
        let route = *[Route::Integrated, Route::Hybrid, Route::Discrete].get(n)?;
        if n == 0 && !self.integrated() {
            return None;
        }
        let codes = if matches!(self, Self::Intel | Self::NoIntegrated { intel: true }) {
            [1, 4, 2]
        } else {
            [2, 0, 1]
        };
        Some((route, codes[n]))
    }
}
fn decode(kind: Cpu, h: Header) -> Option<Route> {
    if !(99..=512).contains(&h.size) {
        return None;
    }
    (0..3)
        .filter_map(|n| kind.observed_raw(n))
        .find(|(_, raw)| Some(*raw) == h.raw)
        .map(|v| v.0)
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    Physical(String),
    NoActivePanel,
    Indeterminate(&'static str),
}
impl Default for Source {
    fn default() -> Self {
        Self::Indeterminate("unobserved")
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Default)]
struct Topology {
    nv: Option<String>,
    other: Option<String>,
    source: Source,
    d: Option<u8>,
    virtual_count: u16,
}
struct List(HDEVINFO);
impl Drop for List {
    fn drop(&mut self) {
        unsafe {
            let _ = SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}
// PanelRead intentionally collapses several errors. Only an independent,
// successful active-path walk may certify absence. Never parse its messages.
fn source() -> Source {
    let count = unsafe {
        let (mut n, mut m) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut n, &mut m).0 != 0
            || n > 256
            || m > 1024
        {
            return Source::Indeterminate("display_sizes");
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); n.max(1) as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); m.max(1) as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut n,
            paths.as_mut_ptr(),
            &mut m,
            modes.as_mut_ptr(),
            None,
        )
        .0 != 0
            || n as usize > paths.len()
            || m as usize > modes.len()
        {
            return Source::Indeterminate("display_query");
        }
        let mut count = 0;
        for p in &paths[..n as usize] {
            if p.flags & 1 == 0 || !p.targetInfo.targetAvailable.as_bool() {
                return Source::Indeterminate("inactive_target");
            }
            match p.targetInfo.outputTechnology.0 {
                6 | 11 | 13 | i32::MIN => count += 1,
                0..=5 | 8..=10 | 12 | 14..=18 => (),
                _ => return Source::Indeterminate("unknown_output"),
            }
        }
        count
    };
    match count {
        0 => Source::NoActivePanel,
        1 => match panel_source() {
            Ok(id) => Source::Physical(id),
            Err(reason) => Source::Indeterminate(reason),
        },
        _ => Source::Indeterminate("multiple_panels"),
    }
}
fn panel_source() -> Result<String, &'static str> {
    let panel = openrevo_readonly::display_read::PanelRead::read_with_rates(false)
        .map_err(|_| "panel_read_error")?;
    let instance = openrevo_readonly::display_read::monitor_instance(&panel.monitor_path)
        .ok_or("panel_instance_error")?;
    if !super::rates::physical_panel(&panel.monitor_path, &instance, &panel.panel) {
        return Err("non_physical_panel");
    }
    let mut name = DISPLAYCONFIG_ADAPTER_NAME::default();
    name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME;
    name.header.size = size_of_val(&name) as u32;
    name.header.adapterId = panel.source_adapter;
    if unsafe { DisplayConfigGetDeviceInfo(&mut name.header) } != 0 {
        return Err("adapter_name_error");
    }
    let end = name
        .adapterDevicePath
        .iter()
        .position(|&x| x == 0)
        .ok_or("adapter_name_error")?;
    let path = String::from_utf16(&name.adapterDevicePath[..end])
        .map_err(|_| "adapter_name_error")?
        .to_ascii_uppercase();
    adapter_instance(&path).ok_or("adapter_name_error")
}
fn adapter_instance(path: &str) -> Option<String> {
    Some(
        path.strip_prefix(r"\\?\")?
            .split_once("#{")?
            .0
            .replace('#', r"\"),
    )
}
// MRID6 key 9 is a boot target, not proof of the live panel route.
// Read only the existing Windows PnP and physical panel topology.
pub(super) fn panel_discrete() -> Option<bool> {
    let first = topology().ok()?;
    let second = topology().ok()?;
    if !first.consistent(&second) {
        return None;
    }
    let Source::Physical(id) = &first.source else {
        return None;
    };
    if first.nv.as_ref() == Some(id) {
        Some(true)
    } else if first.other.as_ref() == Some(id) && first.nv.is_some() {
        Some(false)
    } else {
        None
    }
}
#[derive(Clone)]
pub(super) struct PanelProof(Topology);
use openme_protocol::DisplayTopology;
fn classify_panel(
    first: &Topology,
    second: &Topology,
    integrated: impl FnOnce() -> bool,
) -> DisplayTopology {
    use DisplayTopology::*;
    if !first.consistent(second) {
        return Unstable;
    }
    let Source::Physical(source) = &first.source else {
        return NoPanel;
    };
    if first.nv.is_some() {
        return if first.nv.as_ref() == Some(source) || first.other.as_ref() == Some(source) {
            Nvidia
        } else {
            NoPanel
        };
    }
    if first.other.as_ref() != Some(source)
        || !(source.starts_with(r"PCI\VEN_1002&") || source.starts_with(r"PCI\VEN_8086&"))
    {
        return NoPanel;
    }
    if integrated() {
        Integrated
    } else {
        Unconfirmed
    }
}
impl PanelProof {
    pub(super) fn current(&self) -> bool {
        topology().is_ok_and(|now| self.0.consistent(&now))
    }
}
pub(super) fn panel_proof() -> (DisplayTopology, Option<PanelProof>) {
    use DisplayTopology::*;
    let first = match topology() {
        Ok(t) => t,
        Err("multiple_nv" | "multiple_other") => return (Multiple, None),
        _ => return (Unstable, None),
    };
    let Ok(second) = topology() else {
        return (Unstable, None);
    };
    let kind = classify_panel(&first, &second, || {
        let mut gpu = openrevo_readonly::windows_gpu::Gpu::default();
        gpu.read(None, false, false)
            .is_some_and(|v| v["AdapterKind"] == "Integrated")
            && gpu.diagnostic["Selection"] == "single-confirmed-hardware-adapter"
            && gpu.diagnostic["Candidates"].as_array().is_some_and(|all| {
                all.iter()
                    .filter(|a| a["Physical"] == true)
                    .all(|a| a["ArchitectureConflict"] == false)
            })
    });
    let proof = PanelProof(second);
    if matches!(kind, Integrated | Nvidia) {
        if !proof.current() {
            return (Unstable, None);
        }
        (kind, Some(proof))
    } else {
        (kind, None)
    }
}
#[test]
fn r26_preflight_blocks_mixed_unknown_and_moving_panels() {
    use DisplayTopology::*;
    let id = r"PCI\VEN_1002&X".to_string();
    let base = Topology {
        other: Some(id.clone()),
        source: Source::Physical(id),
        ..Default::default()
    };
    assert_eq!(classify_panel(&base, &base, || true), Integrated);
    assert_eq!(classify_panel(&base, &base, || false), Unconfirmed);
    let mut next = base.clone();
    next.nv = Some("NVIDIA".into());
    next.d = Some(3);
    assert_eq!(classify_panel(&next, &next, || panic!()), Nvidia);
    assert_eq!(classify_panel(&base, &next, || panic!()), Unstable);
    next.source = Source::NoActivePanel;
    assert_eq!(classify_panel(&next, &next, || panic!()), NoPanel);
    next.nv = None;
    next.source = Source::Physical("virtual".into());
    assert_eq!(classify_panel(&next, &next, || panic!()), NoPanel);
}
fn topology() -> Result<Topology, &'static str> {
    topology_with_nvidia(|_, _| {})
}

pub(super) fn clock_instance() -> Option<String> {
    let (panel, name) = nvidia_display()?;
    clock_display(panel, &name)
}

fn clock_display(panel: Topology, name: &str) -> Option<String> {
    panel
        .nv
        .filter(|_| panel.d == Some(0) && probe::supported_laptop_gpu(name))
}

#[test]
fn r31_clock_uses_the_awake_laptop_display_not_a_single_sku() {
    for (model, state, allowed) in [
        ("RTX 4070 Laptop GPU", Some(0), true),
        ("RTX 5060 Laptop GPU", Some(0), true),
        ("RTX 5070 Ti Laptop GPU", Some(0), true),
        ("RTX 5060 Laptop GPU", Some(3), false),
        ("RTX 5060 Laptop GPU", None, false),
        ("RTX 5060", Some(0), false),
    ] {
        let mut panel = Topology {
            nv: Some("synthetic".into()),
            d: state,
            ..Default::default()
        };
        let name = format!("NVIDIA GeForce {model}");
        assert_eq!(clock_display(panel.clone(), &name).is_some(), allowed);
        panel.nv = None;
        assert!(clock_display(panel, &name).is_none());
    }
}

fn nvidia_display() -> Option<(Topology, String)> {
    let mut name = None;
    let result = topology_with_nvidia(|list, device| {
        let mut bytes = [0u8; 512];
        let mut size = 0;
        if unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                list,
                device,
                SPDRP_DEVICEDESC,
                None,
                Some(&mut bytes),
                Some(&mut size),
            )
        }
        .is_ok()
            && (2..=512).contains(&size)
            && size % 2 == 0
        {
            let words: Vec<_> = bytes[..size as usize]
                .chunks_exact(2)
                .map(|v| u16::from_le_bytes([v[0], v[1]]))
                .collect();
            if let Some(text) = words.strip_suffix(&[0]) {
                name = String::from_utf16(text).ok();
            }
        }
    });
    Some((result.ok()?, name?))
}

fn topology_with_nvidia(
    mut visit: impl FnMut(HDEVINFO, &SP_DEVINFO_DATA),
) -> Result<Topology, &'static str> {
    let mut t = Topology {
        source: source(),
        ..Default::default()
    };
    unsafe {
        let list = List(
            SetupDiGetClassDevsW(
                Some(&GUID_DEVCLASS_DISPLAY),
                PCWSTR::null(),
                HWND::default(),
                DIGCF_PRESENT,
            )
            .map_err(|_| "pnp_list")?,
        );
        for i in 0..64 {
            let mut d = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            if let Err(e) = SetupDiEnumDeviceInfo(list.0, i, &mut d) {
                return (e.code() == ERROR_NO_MORE_ITEMS.to_hresult())
                    .then_some(t)
                    .ok_or("pnp_incomplete");
            }
            let mut id = [0u16; 512];
            SetupDiGetDeviceInstanceIdW(list.0, &d, Some(&mut id), None)
                .map_err(|_| "pnp_instance")?;
            let s =
                String::from_utf16(&id[..id.iter().position(|&x| x == 0).ok_or("pnp_instance")?])
                    .map_err(|_| "pnp_encoding")?
                    .to_ascii_uppercase();
            if s.starts_with(r"PCI\VEN_10DE&") {
                if t.nv.replace(s).is_some() {
                    return Err("multiple_nv");
                }
                visit(list.0, &d);
                let mut buf = [0u8; size_of::<CM_POWER_DATA>()];
                let mut n = 0;
                if SetupDiGetDeviceRegistryPropertyW(
                    list.0,
                    &d,
                    SPDRP_DEVICE_POWER_DATA,
                    None,
                    Some(&mut buf),
                    Some(&mut n),
                )
                .is_ok()
                    && n as usize == buf.len()
                {
                    let power = buf.as_ptr().cast::<CM_POWER_DATA>().read_unaligned();
                    let state = power.PD_MostRecentPowerState.0;
                    if power.PD_Size == n && (1..=4).contains(&state) {
                        t.d = Some((state - 1) as u8)
                    }
                }
            } else if s.starts_with(r"PCI\VEN_8086&") || s.starts_with(r"PCI\VEN_1002&") {
                if t.other.replace(s).is_some() {
                    return Err("multiple_other");
                }
            } else if [r"ROOT\", r"SWD\", r"DISPLAY\"]
                .iter()
                .any(|prefix| s.starts_with(prefix))
            {
                t.virtual_count = t.virtual_count.saturating_add(1);
            } else {
                return Err("unexpected_display_device");
            }
        }
    }
    Err("pnp_limit")
}
impl Topology {
    fn nvidia_with_peer(&self) -> bool {
        self.other.is_some()
            && matches!(&self.source, Source::Physical(id) if self.nv.as_ref() == Some(id))
    }
    fn stable_route(&self, other: &Self) -> bool {
        self.consistent(other)
            && (!self.nvidia_with_peer() || (self.d == Some(0) && other.d == Some(0)))
    }
    fn consistent(&self, other: &Self) -> bool {
        self.source == other.source && self.nv == other.nv && self.other == other.other
    }
    fn reason(&self) -> &'static str {
        match &self.source {
            Source::Indeterminate(e) => e,
            Source::NoActivePanel => "no_active_panel_pci",
            Source::Physical(id)
                if self.nv.as_ref() == Some(id) || self.other.as_ref() == Some(id) =>
            {
                "ok"
            }
            _ => "source_mismatch",
        }
    }
}
// Capability and current state are independent MULong low bytes.
fn acpi_pair(support: Option<u64>, state: Option<u64>) -> Option<(u8, u8)> {
    let pair = (support? as u8, state? as u8);
    matches!(pair, (0x55 | 0xaa, 0x55 | 0xaa)).then_some(pair)
}
// A panel driven by NVIDIA is evidence for a read, not for a MUX setting.
// Never persist it, issue a Grant, or reuse it in the tuning proof.
fn panel_telemetry(
    before: &Topology,
    after: &Topology,
    kind: Cpu,
    support: Option<u64>,
    state: Option<u64>,
) -> bool {
    let other = match kind {
        Cpu::Intel => r"PCI\VEN_8086&",
        Cpu::Amd | Cpu::RestrictedAmd | Cpu::Dual => r"PCI\VEN_1002&",
        Cpu::NoIntegrated { .. } => return false,
    };
    before.consistent(after)
        && before.d == Some(0)
        && after.d == Some(0)
        && matches!(&after.source, Source::Physical(id) if after.nv.as_ref() == Some(id))
        && after.other.as_ref().is_some_and(|id| id.starts_with(other))
        && support.is_none_or(|n| matches!(n as u8, 0x55 | 0xaa))
        && state.is_none_or(|n| n as u8 == 0xaa)
}
fn resolve(
    t: &Topology,
    kind: Cpu,
    support: Option<u64>,
    state: Option<u64>,
    native_dual: bool,
) -> Option<Route> {
    let pair = acpi_pair(support, state);
    let (capability, current) = pair.unwrap_or_default();
    let hot = runtime(support, state);
    let cold = native_dual && capability == 0xaa;
    if let Some(other) = &t.other {
        if matches!(kind, Cpu::NoIntegrated { .. })
            || (kind == Cpu::Intel) != other.starts_with(r"PCI\VEN_8086&")
        {
            return None;
        }
    }
    let on_nv = match &t.source {
        Source::Indeterminate(_) => return None,
        Source::NoActivePanel if native_dual && (cold || hot.is_some()) => t.other.is_none(),
        Source::Physical(id) if t.nv.as_ref() == Some(id) => true,
        Source::Physical(id) if t.other.as_ref() == Some(id) => false,
        _ => return None,
    };
    // A live iGPU PCI function can coexist with a direct NVIDIA panel.
    // Never infer this route from a missing panel or a sleeping adapter.
    if on_nv && t.other.is_some() {
        let vendor = match kind {
            Cpu::Intel => r"PCI\VEN_8086&",
            Cpu::Amd | Cpu::RestrictedAmd | Cpu::Dual => r"PCI\VEN_1002&",
            Cpu::NoIntegrated { .. } => return None,
        };
        return (t.nvidia_with_peer()
            && t.other.as_ref()?.starts_with(vendor)
            && t.d == Some(0)
            && match pair {
                Some((_, state)) => state == 0xaa,
                None => native_dual && state.map(|v| v as u8) != Some(0x55),
            })
        .then_some(Route::Discrete);
    }
    if pair.is_none() {
        if !native_dual || !matches!(t.source, Source::Physical(_)) {
            return None;
        }
        return match (on_nv, t.nv.is_some(), t.other.is_some()) {
            (true, true, false) if state.map(|v| v as u8) != Some(0x55) => Some(Route::Discrete),
            (false, true, true) if state.map(|v| v as u8) != Some(0x55) => Some(Route::Hybrid),
            (false, false, true)
                if (kind.integrated() || kind == Cpu::Dual)
                    && state.map(|v| v as u8) != Some(0xaa) =>
            {
                Some(Route::Integrated)
            }
            _ => None,
        };
    }
    if on_nv {
        return (t.nv.is_some() && t.other.is_none() && current == 0xaa).then_some(Route::Discrete);
    }
    if cold {
        if t.nv.is_some() {
            return (current == 0xaa).then_some(Route::Hybrid);
        }
        return (kind.integrated() || kind == Cpu::Dual).then_some(Route::Integrated);
    }
    match hot? {
        Route::Integrated if kind.integrated() || (native_dual && kind == Cpu::Dual) => {
            Some(Route::Integrated)
        }
        Route::Hybrid if t.nv.is_some() => Some(Route::Hybrid),
        _ => None,
    }
}
fn observed_route(
    t: &Topology,
    kind: Cpu,
    support: Option<u64>,
    state: Option<u64>,
    native: bool,
    selected: Option<Route>,
) -> Option<Route> {
    if t.nvidia_with_peer()
        && (!native || !matches!(selected, Some(Route::Hybrid | Route::Discrete)))
    {
        return None;
    }
    resolve(t, kind, support, state, native)
}
fn stable_native_route(
    before: &Topology,
    after: &Topology,
    kind: Cpu,
    support: Option<u64>,
    state: Option<u64>,
) -> Option<Route> {
    before
        .stable_route(after)
        .then(|| resolve(after, kind, support, state, true))
        .flatten()
}
pub(super) fn current() -> Option<Route> {
    let kind = cpu(&probe::identity().cpu_name)?;
    let t = topology().ok()?;
    // The single-sample reader cannot prove the shared-adapter route.
    if t.nvidia_with_peer() {
        return None;
    }
    resolve(
        &t,
        kind,
        mulong_query_raw(0x30000000003),
        mulong_query_raw(0x30000000002),
        false,
    )
}

#[derive(Clone)]
struct Identity {
    fans: FanTopology,
    control: [u8; 4],
    key: String,
}
impl Identity {
    fn new(id: &SystemInfoSnapshot, control: [u8; 4], fans: FanTopology) -> Self {
        let mut hash = Sha256::new();
        hash.update([control[0]]);
        for s in [
            &id.board_model,
            &id.system_product,
            &id.bios_version,
            &id.cpu_name,
        ] {
            hash.update(s.as_bytes());
            hash.update([0]);
        }
        Self {
            control,
            fans,
            key: format!("{:x}", hash.finalize()),
        }
    }
}
enum Observation {
    Routes(Reading),
    PanelOnly(Topology),
}
struct Reading {
    selected: Option<Route>,
    running: Route,
    size: usize,
    boot: u64,
    permission: Option<Permission>,
}
fn panel_binding(
    id: &Identity,
    current: &SystemInfoSnapshot,
    size: Option<usize>,
    eligible: impl FnOnce(&SystemInfoSnapshot, [u8; 4], usize) -> bool,
) -> bool {
    Identity::new(current, id.control, id.fans).key == id.key
        && size.is_some_and(|n| eligible(current, id.control, n))
}
fn modern(id: &SystemInfoSnapshot, control: [u8; 4], size: usize) -> bool {
    super::declared::native(id)
        && hardware_adapter::board::family::accepts_presets(id, control, size)
        && probe::still_native(control)
}
fn observe(
    expected: &Identity,
    end: Instant,
    unlocked: bool,
    size: &mut Option<usize>,
    trace: &mut Option<GpuObservation>,
) -> Option<Observation> {
    let id = probe::identity();
    let valid = expected.key == Identity::new(&id, expected.control, expected.fans).key
        && [
            &id.board_model,
            &id.system_product,
            &id.bios_version,
            &id.cpu_name,
        ]
        .iter()
        .all(|s| !s.trim().is_empty());
    let kind = cpu(&id.cpu_name);
    let before = topology();
    let (var, result) = firmware();
    let header = result.ok();
    if valid {
        *size = header.map(|h| h.size)
    }
    let selected = kind.zip(header).and_then(|(c, h)| decode(c, h));
    let query = |code| {
        if Instant::now() < end {
            mulong_query_raw(code)
        } else {
            None
        }
    };
    let support = query(0x30000000003);
    let state = query(0x30000000002);
    let after = topology();
    let stable = matches!((&before,&after),(Ok(a),Ok(b)) if a.stable_route(b));
    let t = after.as_ref().ok();
    let native = valid && size.is_some_and(|n| modern(&id, expected.control, n));
    let running = kind
        .zip(t)
        .and_then(|(c, p)| observed_route(p, c, support, state, native, selected));
    let in_time = Instant::now() < end;
    let ok = valid && stable && running.is_some() && in_time && (native || selected.is_some());
    let mut permission = if ok && native && selected.is_some() {
        stage::Grant::for_device(&id, expected.control, var, header?, support, state, t?)
            .zip(t)
            .zip(running)
            .map(|((grant, t), run)| Permission::new(t.clone(), run, grant))
    } else {
        None
    };
    if let Some(proof) = &mut permission {
        proof.restore(|| unlocked);
    }
    let caps = permission
        .as_ref()
        .map(Permission::capabilities)
        .unwrap_or_default();
    let reason = match (&before, &after) {
        (Err(e), _) | (_, Err(e)) => *e,
        _ if !stable => "topology_changed",
        (_, Ok(t)) if t.reason() == "ok" && running.is_none() => "ambiguous",
        (_, Ok(t)) => t.reason(),
    };
    let vendor = t.and_then(|p| match &p.source {
        Source::Physical(id) if p.nv.as_ref() == Some(id) => Some("nvidia"),
        Source::Physical(id) if p.other.as_ref() == Some(id) => Some("integrated"),
        _ => None,
    });
    // Retain only classified facts. Device paths, adapter IDs and the
    // firmware buffer never cross the report boundary.
    use openme_protocol::diagnostics::{CpuClass, FirmwareVariable, TopologyReason};
    use openme_protocol::diagnostics::{Eligibility as E, RouteEvidence};
    let acpi_valid = acpi_pair(support, state).is_some();
    let cold = if !valid || !native {
        E::Identity
    } else if !in_time || !stable {
        E::Unstable
    } else if running.is_none() {
        E::Route
    } else if header.is_none() {
        E::Missing
    } else if selected.is_none() || (permission.is_none() && !header.is_some_and(Header::known_ap))
    {
        E::Selector
    } else if caps.writable == 0 {
        E::Unsupported
    } else {
        E::Eligible
    };
    *trace = Some(GpuObservation {
        support_high: support.is_some_and(|v| v > 255),
        state_high: state.is_some_and(|v| v > 255),
        acpi_valid,
        unexpected_display_count: t.map_or(u16::from(reason == "unexpected_display_device"), |t| {
            t.virtual_count
        }),
        route_evidence: if !stable || !valid || !in_time {
            RouteEvidence::Unavailable
        } else if running.is_some() {
            if acpi_valid {
                RouteEvidence::AcpiAndTopology
            } else {
                RouteEvidence::Topology
            }
        } else if vendor.is_some() {
            RouteEvidence::Conflict
        } else {
            RouteEvidence::Unavailable
        },
        cold,
        hot: if cold != E::Eligible {
            cold
        } else if caps.paths != 0 {
            E::Eligible
        } else if !acpi_valid || support.map(|v| v as u8) != Some(0x55) {
            E::Acpi
        } else {
            E::Unsupported
        },
        reason: if !valid {
            GpuProbeReason::Identity
        } else if !in_time {
            GpuProbeReason::Deadline
        } else if kind.is_none() {
            GpuProbeReason::Cpu
        } else if header.is_none() {
            GpuProbeReason::Firmware
        } else if selected.is_none() {
            GpuProbeReason::Selector
        } else if before.is_err() || after.is_err() {
            GpuProbeReason::Topology
        } else if !stable {
            GpuProbeReason::TopologyChanged
        } else if ok {
            GpuProbeReason::Confirmed
        } else if support.is_none() || state.is_none() {
            GpuProbeReason::MissingAcpi
        } else {
            GpuProbeReason::Ambiguous
        },
        firmware_error: result.err().map(|e| match e {
            Error::Missing => FirmwareError::Missing,
            Error::Denied => FirmwareError::Denied,
            Error::Buffer => FirmwareError::Buffer,
            Error::Other => FirmwareError::Other,
        }),
        variable: match var {
            "UniWillVariable" => FirmwareVariable::UniWill,
            "privilege" => FirmwareVariable::Privilege,
            _ => FirmwareVariable::Oem,
        },
        cpu_class: kind.map(|v| match v {
            Cpu::Intel => CpuClass::Intel,
            Cpu::Amd => CpuClass::Amd,
            Cpu::NoIntegrated { intel: true } => CpuClass::IntelNoIntegrated,
            Cpu::NoIntegrated { intel: false } => CpuClass::AmdNoIntegrated,
            Cpu::Dual => CpuClass::Dual,
            Cpu::RestrictedAmd => CpuClass::RestrictedAmd,
        }),
        topology_reason: match reason {
            "unobserved" => TopologyReason::Unobserved,
            "display_sizes" => TopologyReason::DisplaySizes,
            "display_query" => TopologyReason::DisplayQuery,
            "inactive_target" => TopologyReason::InactiveTarget,
            "unknown_output" => TopologyReason::UnknownOutput,
            "multiple_panels" => TopologyReason::MultiplePanels,
            "panel_read_error" => TopologyReason::PanelReadError,
            "panel_instance_error" => TopologyReason::PanelInstanceError,
            "non_physical_panel" => TopologyReason::NonPhysicalPanel,
            "adapter_name_error" => TopologyReason::AdapterNameError,
            "pnp_list" => TopologyReason::PnpList,
            "pnp_incomplete" => TopologyReason::PnpIncomplete,
            "pnp_instance" => TopologyReason::PnpInstance,
            "pnp_encoding" => TopologyReason::PnpEncoding,
            "multiple_nv" => TopologyReason::MultipleNv,
            "multiple_other" => TopologyReason::MultipleOther,
            "unexpected_display_device" => TopologyReason::UnexpectedDisplayDevice,
            "pnp_limit" => TopologyReason::PnpLimit,
            "no_active_panel_pci" => TopologyReason::NoActivePanelPci,
            "ok" => TopologyReason::Ok,
            "source_mismatch" => TopologyReason::SourceMismatch,
            "topology_changed" => TopologyReason::TopologyChanged,
            "ambiguous" => TopologyReason::Ambiguous,
            _ => TopologyReason::Other,
        },
        bytes: header.map(|h| h.size as u16),
        ap67: header.and_then(|h| h.ap),
        mode98: header.and_then(|h| h.raw),
        support: support.map(|s| s as u8),
        state: state.map(|s| s as u8),
        stable,
        native_dual: native && expected.fans == FanTopology::Dual,
        source: match (vendor, t.map(|p| &p.source)) {
            (Some("nvidia"), _) => PanelSource::Nvidia,
            (Some("integrated"), _) => PanelSource::Integrated,
            (_, Some(Source::NoActivePanel)) => PanelSource::NoActivePanel,
            (_, Some(Source::Physical(_))) => PanelSource::Mismatch,
            _ => PanelSource::Unknown,
        },
        nvidia: t.map(|p| p.nv.is_some()),
        other: t.map(|p| p.other.is_some()),
        d_before: before.as_ref().ok().and_then(|p| p.d),
        d_after: t.and_then(|p| p.d),
        selected: selected.map(|r| r as u8),
        running: running.map(|r| r as u8),
        writable: caps.writable,
    });
    if !ok {
        return (native
            && in_time
            && running.is_none()
            && panel_telemetry(
                before.as_ref().ok()?,
                after.as_ref().ok()?,
                kind?,
                support,
                state,
            ))
        .then_some(Observation::PanelOnly(after.ok()?));
    }
    let boot = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs()
        .checked_sub(unsafe { GetTickCount64() } / 1000)?;
    Some(Observation::Routes(Reading {
        selected,
        running: running?,
        size: header.map_or(0, |v| v.size),
        boot,
        permission,
    }))
}
fn record(store: &Store, id: &Identity, v: &Reading) {
    let Some(selected) = v.selected else { return };
    if store
        .record_gpu(&id.key, v.boot, selected as u8, v.running as u8)
        .is_err()
    {
        eprintln!("gpu.boot: corroboration unavailable");
    }
}
pub(crate) type Shared = Rc<RefCell<Slot>>;
struct Job {
    worker: JoinHandle<Option<Observation>>,
    read_only: bool,
    end: Instant,
    discard: bool,
}
#[derive(Default)]
pub(crate) struct Slot {
    nvram_size: Option<usize>,
    pub(super) last_probe: Arc<std::sync::Mutex<Option<GpuObservation>>>,
    identity: Option<Identity>,
    panel: Option<Topology>,
    recheck: Option<(Topology, u64)>,
    rechecking: bool,
    unlocked: bool,
    preference: Option<hardware_adapter::storage::UnlockReader>,
    job: Option<Job>,
    result: Option<Observation>,
    permission: Option<Permission>,
    command: Option<Command>,
    gate: Option<Arc<Gate>>,
}
impl Slot {
    pub(super) fn device_key(&self) -> Checked<String> {
        self.identity
            .as_ref()
            .map(|id| id.key.clone())
            .ok_or("missing device identity")
    }
    pub(super) fn initial(
        &mut self,
        id: &SystemInfoSnapshot,
        control: [u8; 4],
        fans: FanTopology,
        store: &Store,
        size: &mut Option<usize>,
        trace: &mut Option<GpuObservation>,
    ) -> Option<(Option<Route>, Option<Route>, usize, GpuSwitch)> {
        self.nvram_size = None;
        let identity = Identity::new(id, control, fans);
        // Both paths adjust privileges on a fresh, non-impersonating thread.
        self.preference = (cpu(&id.cpu_name) == Some(Cpu::Dual)).then(|| store.unlock_reader());
        let unlocked = self
            .preference
            .as_ref()
            .and_then(|reader| reader.hold(&identity.key))
            .is_some();
        let worker_id = identity.clone();
        let Some(v) = std::thread::Builder::new()
            .name("gpu-initial".into())
            .spawn(move || {
                let mut measured = None;
                let mut sample = None;
                let result = observe(
                    &worker_id,
                    Instant::now() + Duration::from_secs(6),
                    unlocked,
                    &mut measured,
                    &mut sample,
                );
                (result, measured, sample)
            })
            .ok()
            .and_then(|worker| worker.join().ok())
            .and_then(|(reading, measured, sample)| {
                *trace = sample;
                *size = measured;
                self.nvram_size = measured;
                reading
            })
        else {
            // Keep only the binding needed for an explicit ReadGpu.
            self.identity = Some(identity);
            self.permission = None;
            self.unlocked = false;
            return None;
        };
        self.panel = None;
        let v = match v {
            Observation::Routes(v) => v,
            Observation::PanelOnly(panel) => {
                self.panel = Some(panel);
                self.identity = Some(identity);
                self.permission = None;
                self.unlocked = false;
                return Some((
                    None,
                    None,
                    0,
                    GpuSwitch {
                        status: openme_protocol::GpuStatus::PanelOnly,
                        ..Default::default()
                    },
                ));
            }
        };
        record(store, &identity, &v);
        self.permission = v.permission;
        self.unlocked = self.capabilities().igpu_lock == IgpuLock::SoftUnlocked;
        self.identity = Some(identity);
        Some((v.selected, Some(v.running), v.size, self.capabilities()))
    }
    pub(super) fn refresh_fans(&mut self, store: &Store, fans: FanTopology) {
        self.withdraw();
        if let Some(id) = self.identity.as_mut() {
            if id.fans != fans {
                id.fans = fans;
                self.unlocked = false;
                self.preference = Some(store.unlock_reader());
            }
        }
    }
    pub(super) fn set_unlock(&mut self, store: &Store, current: GpuSwitch, enable: bool) -> Save {
        if self.busy()
            || self.result.is_some()
            || !current.status.confirmed()
            || self.capabilities() != current.grants()
            || current.grants() != GpuSwitch::soft(!enable, current.soft_hot)
        {
            return Save::Blocked;
        }
        let (Some(identity), Some(proof)) = (&self.identity, &mut self.permission) else {
            return Save::Blocked;
        };
        let id = probe::identity();
        if !modern(&id, identity.control, proof.grant.size)
            || cpu(&id.cpu_name) != Some(Cpu::Dual)
            || Identity::new(&id, identity.control, identity.fans).key != identity.key
            || !probe::still_native(identity.control)
        {
            return Save::Blocked;
        }
        let result = proof.persist(enable, || {
            store.save_gpu_unlock(&identity.key, enable).is_ok()
        });
        if matches!(result, Save::Saved) {
            self.unlocked = enable;
        }
        result
    }
    pub(crate) fn staging(&self) -> bool {
        self.job.is_some() && self.gate.is_some()
    }
    fn capabilities(&self) -> GpuSwitch {
        self.permission
            .as_ref()
            .map(Permission::capabilities)
            .unwrap_or_default()
    }
    /// Re-prove the route immediately before a tuning write. The initial GPU
    /// observation already accepted this topology, but `current()` is a
    /// legacy low-cost reader and deliberately does not assume the native
    /// dual-GPU path. Reuse the same identity, native-EC and stable-topology
    /// evidence here without waking or writing the GPU.
    pub(super) fn tuning_route(&self) -> Option<Route> {
        self.tuning_route_with(
            self.nvram_size,
            probe::identity,
            modern,
            topology,
            mulong_query_raw,
        )
    }
    fn tuning_route_with(
        &self,
        nvram: Option<usize>,
        identity: impl FnOnce() -> SystemInfoSnapshot,
        modern: impl FnOnce(&SystemInfoSnapshot, [u8; 4], usize) -> bool,
        mut topology: impl FnMut() -> Result<Topology, &'static str>,
        mut query: impl FnMut(u64) -> Option<u64>,
    ) -> Option<Route> {
        if self.busy() || self.result.is_some() {
            return None;
        }
        let expected = self.identity.as_ref()?;
        let id = identity();
        let valid = expected.key == Identity::new(&id, expected.control, expected.fans).key
            && [
                &id.board_model,
                &id.system_product,
                &id.bios_version,
                &id.cpu_name,
            ]
            .iter()
            .all(|s| !s.trim().is_empty());
        // Reuse the controller's measured size, never a selector or a default.
        // A subsequent GPU observation cannot replace a conflicting binding.
        if !valid
            || self
                .permission
                .as_ref()
                .is_some_and(|p| Some(p.grant.size) != nvram)
            || !modern(&id, expected.control, nvram?)
        {
            return None;
        }
        let kind = cpu(&id.cpu_name)?;
        let before = topology().ok()?;
        let support = query(0x30000000003);
        let state = query(0x30000000002);
        let after = topology().ok()?;
        if after.nvidia_with_peer()
            && !self
                .permission
                .as_ref()?
                .confirms_shared_panel(&after, support, state)
        {
            return None;
        }
        stable_native_route(&before, &after, kind, support, state)
    }
    pub(super) fn take(
        &mut self,
        store: &Store,
        command: &Command,
    ) -> Option<hardware_adapter::commands::GpuRead> {
        let v = self.result.take()?;
        if self.command.take().as_ref() != Some(command) {
            return None;
        }
        use hardware_adapter::commands::GpuRead;
        self.panel = None;
        let v = match v {
            Observation::Routes(v) => v,
            Observation::PanelOnly(panel) => {
                self.panel = Some(panel);
                self.permission = None;
                self.unlocked = false;
                return matches!(command, Command::ReadGpu).then_some(GpuRead::PanelOnly);
            }
        };
        record(store, self.identity.as_ref()?, &v);
        self.permission = v.permission;
        if matches!(command, Command::ReadGpu) && self.permission.is_some() {
            self.unlocked = self.capabilities().igpu_lock == IgpuLock::SoftUnlocked;
        }
        let mut caps = self.capabilities();
        if v.selected.is_none() {
            caps.status = openme_protocol::GpuStatus::RunningOnly;
        }
        Some(GpuRead::Routes(
            v.selected.unwrap_or(v.running),
            v.running,
            caps,
        ))
    }
    pub(crate) fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub(crate) fn unsettled(&self) -> bool {
        self.result.is_some()
    }
    pub(crate) fn mark_stale(&mut self) {
        if let Some(proof) = &mut self.permission {
            proof.stale = true;
        }
    }
    // Reuse the single bounded read worker. The old physical identity is a
    // constraint on a fresh observation, never an authorization on its own.
    pub(crate) fn defer_panel(&mut self, epoch: u64) {
        if let Some(panel) = self.panel.take() {
            self.recheck = Some((panel, epoch));
        }
        self.cancel_panel_check();
    }
    fn cancel_panel_check(&mut self) {
        if self.rechecking {
            self.rechecking = false;
            if let Some(job) = &mut self.job {
                job.discard = true;
            }
            self.result = None;
        }
    }
    pub(crate) fn start_panel_check(&mut self, s: &Snapshot) {
        let Some((saved, epoch)) = &self.recheck else {
            return;
        };
        if self.busy() || self.result.is_some() {
            return;
        }
        if s.switching.epoch != *epoch
            || s.switching.status != openme_protocol::GpuStatus::Unconfirmed
            || s.released()
            || self.identity.is_none()
        {
            self.recheck = None;
            return;
        }
        let id = self.identity.clone().unwrap();
        let saved = saved.clone();
        let size = self.nvram_size;
        let end = Instant::now() + BUDGET;
        self.command = None;
        self.rechecking = true;
        if !self.launch(end, move || {
            let current = probe::identity();
            if !panel_binding(&id, &current, size, modern) {
                return None;
            }
            let kind = cpu(&current.cpu_name)?;
            let before = topology().ok()?;
            if !saved.consistent(&before) || before.d != Some(0) || Instant::now() >= end {
                return None;
            }
            let support = mulong_query_raw(0x30000000003);
            if Instant::now() >= end {
                return None;
            }
            let state = mulong_query_raw(0x30000000002);
            let after = topology().ok()?;
            (Instant::now() < end && panel_telemetry(&before, &after, kind, support, state))
                .then_some(Observation::PanelOnly(after))
        }) {
            self.recheck = None;
            self.rechecking = false;
        }
    }
    pub(crate) fn finish_panel_check(&mut self) -> Option<Option<u64>> {
        if !std::mem::take(&mut self.rechecking) {
            return None;
        }
        let result = self.result.take();
        let saved = self.recheck.take();
        Some(match (saved, result) {
            (Some((old, epoch)), Some(Observation::PanelOnly(now)))
                if old.consistent(&now) && now.d == Some(0) =>
            {
                self.panel = Some(now);
                Some(epoch)
            }
            _ => None,
        })
    }
    pub(crate) fn withdraw(&mut self) {
        self.cancel_panel_check();
        self.recheck = None;
        self.panel = None;
        self.permission = None;
        if let Some(g) = &self.gate {
            g.cancel()
        }
    }
    pub(crate) fn start(&mut self, command: Command, s: &Snapshot) -> bool {
        if self.busy() {
            return false;
        }
        let Some(id) = self.identity.clone() else {
            return false;
        };
        self.recheck = None;
        self.panel = None;
        let permission = self.permission.take();
        self.gate = None;
        self.result = None;
        self.command = Some(command.clone());
        match command {
            Command::ReadGpu => {
                let end = Instant::now() + BUDGET;
                let unlocked = self.unlocked
                    && self
                        .preference
                        .as_ref()
                        .and_then(|reader| reader.hold(&id.key))
                        .is_some();
                let expected_size = self.nvram_size;
                let sample = Arc::new(std::sync::Mutex::new(None));
                self.last_probe = sample.clone();
                self.launch(end, move || {
                    let mut trace = None;
                    let mut measured = None;
                    let observed = observe(&id, end, unlocked, &mut measured, &mut trace);
                    if let Ok(mut slot) = sample.lock() {
                        *slot = trace;
                    }
                    observed.filter(|_| expected_size.is_none() || measured == expected_size)
                })
            }
            Command::Gpu {
                target,
                expected,
                running,
                ..
            } if command.candidate_for(s) && command.apply(s).is_ok() => {
                let Some(proof) = permission else {
                    return false;
                };
                let caps = proof.capabilities();
                if caps != s.switching.grants() || !caps.candidate_target(target) {
                    return false;
                }
                let end = Instant::now()
                    + Duration::from_millis(if caps.hot(running, target) {
                        3700
                    } else {
                        3200
                    });
                let gate = Arc::new(Gate::default());
                self.gate = Some(gate.clone());
                let reader = self.preference.clone();
                self.launch(end, move || {
                    let _pin = if target == 0 && caps.igpu_lock == IgpuLock::SoftUnlocked {
                        Some(reader?.hold(&id.key)?)
                    } else {
                        None
                    };
                    stage::run(id, proof, expected, target, running, &gate, end)
                        .map(Observation::Routes)
                })
            }
            _ => false,
        }
    }
    fn launch(
        &mut self,
        end: Instant,
        f: impl FnOnce() -> Option<Observation> + Send + 'static,
    ) -> bool {
        if self.busy() {
            return false;
        }
        self.result = None;
        let Ok(worker) = std::thread::Builder::new().name("gpu-read".into()).spawn(f) else {
            return false;
        };
        self.job = Some(Job {
            worker,
            read_only: self.rechecking || matches!(self.command, Some(Command::ReadGpu)),
            end,
            discard: false,
        });
        true
    }
    pub(crate) fn cancel(&mut self) {
        self.withdraw();
        self.result = None;
        if let Some(j) = &mut self.job {
            j.discard = true
        }
    }
    #[cfg(test)]
    pub(crate) fn simulate_worker(&mut self, work: impl FnOnce() + Send + 'static) {
        assert!(self.launch(Instant::now() + BUDGET, move || {
            work();
            None
        }));
    }
    #[cfg(test)]
    pub(crate) fn pending_read(&mut self) -> std::sync::mpsc::Sender<()> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.simulate_worker(move || {
            let _ = rx.recv();
        });
        tx
    }
    #[cfg(test)]
    pub(crate) fn read_cancelled(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.discard)
    }
    // Retain the handle even after cancellation: ownership is released only
    // when the OS thread has exited, including panic and thread-local cleanup.
    pub(crate) fn signal(&self) -> Option<HANDLE> {
        self.job.as_ref().map(|j| HANDLE(j.worker.as_raw_handle()))
    }
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.job.as_ref().filter(|j| !j.discard).map(|j| j.end)
    }
    // Expiration settles the request exactly once. Keep ownership until the
    // driver actually returns. Never publish late values into another lease.
    pub(crate) fn poll(&mut self, now: Instant) -> Checked<bool> {
        let Some(job) = self.job.as_mut() else {
            return Ok(false);
        };
        let expired = now >= job.end;
        if expired {
            if let Some(g) = &self.gate {
                g.cancel()
            }
        }
        let notify = !job.discard;
        if openme_ipc::wait_until(&[HANDLE(job.worker.as_raw_handle())], 0)
            .map_err(|_| "GPU worker wait failed")?
            .is_none()
        {
            if expired {
                job.discard = true;
            }
            return Ok(expired && notify);
        }
        let job = self.job.take().unwrap();
        let result = job.finish()?;
        if notify && !expired {
            self.result = result
        }
        Ok(notify)
    }
    pub(crate) fn drain(&mut self) -> Checked<()> {
        self.cancel();
        if let Some(job) = self.job.take() {
            job.finish()?;
        }
        Ok(())
    }
}
impl Job {
    fn finish(self) -> Checked<Option<Observation>> {
        match self.worker.join() {
            Ok(value) => Ok(value),
            Err(_) if self.read_only => Ok(None),
            Err(_) => Err("hardware boundary panic"),
        }
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        let _ = self.drain();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use Route::*;
    #[test]
    fn r33_tuning_route_uses_bound_firmware_size_and_live_shared_panel() {
        let id = SystemInfoSnapshot {
            board_model: "KUANGSHI-JIGUANG Series-X6xx55xW-B2".into(),
            system_product: "JIGUANG Series".into(),
            bios_version: "N.1.35MRO58".into(),
            cpu_name: "13th Gen Intel(R) Core(TM) i7-13700HX".into(),
            ..Default::default()
        };
        let control = [26, 7, 161, 148];
        let panel = Topology {
            source: Source::Physical("nv".into()),
            nv: Some("nv".into()),
            other: Some(r"PCI\VEN_8086&123".into()),
            d: Some(0),
            virtual_count: 1,
        };
        let grant = stage::Grant::for_device(
            &id,
            control,
            "OemMagicVariable",
            Header {
                size: 180,
                ap: Some(24),
                raw: Some(2),
            },
            Some(0x55),
            Some(0xaa),
            &panel,
        )
        .unwrap();
        let mut slot = Slot::default();
        slot.identity = Some(Identity::new(&id, control, FanTopology::Dual));
        slot.permission = Some(Permission::new(panel.clone(), Discrete, grant));
        let check = |s: &Slot, size, live: &SystemInfoSnapshot, after: &Topology, state| {
            let mut pair = [panel.clone(), after.clone()].into_iter();
            s.tuning_route_with(
                size,
                || live.clone(),
                hardware_adapter::board::family::accepts_presets,
                || Ok(pair.next().unwrap()),
                |code| match code {
                    0x30000000003 => Some(0x55),
                    0x30000000002 => state,
                    _ => panic!("unexpected query"),
                },
            )
        };
        assert_eq!(
            check(&slot, Some(180), &id, &panel, Some(0xaa)),
            Some(Discrete)
        );
        for size in [None, Some(79), Some(181)] {
            assert_eq!(check(&slot, size, &id, &panel, Some(0xaa)), None);
        }
        let mut changed = id.clone();
        changed.bios_version.push('x');
        for (live, size, ok) in [
            (&id, None, false),
            (&id, Some(79), false),
            (&id, Some(180), true),
            (&changed, Some(180), false),
        ] {
            assert_eq!(
                panel_binding(
                    slot.identity.as_ref().unwrap(),
                    live,
                    size,
                    hardware_adapter::board::family::accepts_presets
                ),
                ok
            );
        }
        assert_eq!(check(&slot, Some(180), &changed, &panel, Some(0xaa)), None);
        let asleep = Topology {
            d: Some(3),
            ..panel.clone()
        };
        assert_eq!(check(&slot, Some(180), &id, &asleep, Some(0xaa)), None);
        assert_eq!(check(&slot, Some(180), &id, &panel, Some(0x55)), None);
        slot.mark_stale();
        assert_eq!(check(&slot, Some(180), &id, &panel, Some(0xaa)), None);
        slot.withdraw();
        assert_eq!(check(&slot, Some(180), &id, &panel, Some(0xaa)), None);
        // A stable integrated panel plus NVIDIA can prove hybrid without
        // promoting an unconfirmed shared NVIDIA panel to a write grant.
        let hybrid = Topology {
            source: Source::Physical(panel.other.clone().unwrap()),
            ..panel
        };
        for (size, expected) in [(Some(80), Some(Hybrid)), (Some(79), None), (None, None)] {
            assert_eq!(
                slot.tuning_route_with(
                    size,
                    || id.clone(),
                    hardware_adapter::board::family::accepts_presets,
                    || Ok(hybrid.clone()),
                    |code| Some(if code == 0x30000000003 { 0x55 } else { 0xaa }),
                ),
                expected
            );
        }
    }
    #[test]
    fn fallback_only_when_missing() {
        for code in [5, 1300, 1314, 122, 234, 203, 1] {
            let mut calls = Vec::new();
            let (name, err) = active(|v| {
                calls.push(v.to_owned());
                Err::<Header, _>(classify(code))
            });
            assert_eq!(calls.len(), if code == 203 { 2 } else { 1 });
            assert_eq!(calls.last().unwrap(), name);
            assert_eq!(
                err.unwrap_err(),
                match code {
                    203 => Error::Missing,
                    122 | 234 => Error::Buffer,
                    1 => Error::Other,
                    _ => Error::Denied,
                }
            );
        }
    }
    #[test]
    fn strict_firmware_cpu_and_length() {
        for (cpu, raw) in [(Cpu::Intel, [1, 4, 2]), (Cpu::Amd, [2, 0, 1])] {
            for (n, r) in raw.into_iter().zip([Integrated, Hybrid, Discrete]) {
                let h = Header {
                    size: 99,
                    ap: Some(0),
                    raw: Some(n),
                };
                assert!(!h.known_ap());
                assert!(!Header { ap: Some(255), ..h }.known_ap());
                assert!(Header { ap: Some(23), ..h }.known_ap());
                assert_eq!(decode(cpu, h), Some(r));
                assert_eq!(decode(cpu, Header { size: 98, ..h }), None);
                assert_eq!(decode(cpu, Header { raw: Some(9), ..h }), None);
            }
        }
        for name in [
            "Intel Core i7-14700KF @ 3.40GHz",
            "Intel(R) Core(TM) i9-13900F CPU",
            "AMD Ryzen 7 7435HS",
            "AMD 7235H",
        ] {
            assert!(matches!(cpu(name), Some(Cpu::NoIntegrated { .. })))
        }
        assert_eq!(cpu("Intel(R) Core(TM) i7-14650HX"), Some(Cpu::Intel));
        assert_eq!(cpu("AMD Ryzen 9 7945HX3D"), Some(Cpu::RestrictedAmd));
        for s in ["AMD 7745HX", "AMD 7945HX"] {
            assert_eq!(cpu(s), Some(Cpu::Dual));
            assert_eq!(
                decode(
                    Cpu::Dual,
                    Header {
                        size: 512,
                        ap: Some(24),
                        raw: Some(2)
                    }
                ),
                Some(Route::Integrated)
            );
            assert!(Cpu::Dual.raw(0).is_none());
        }
    }
    #[test]
    fn r31_shared_panel_needs_independent_selector_and_route_evidence() {
        for (cpu, vendor, virtual_count) in [
            (Cpu::Intel, "8086", 1),
            (Cpu::Intel, "8086", 0),
            (Cpu::Dual, "1002", 0),
            (Cpu::Amd, "1002", 0),
            (Cpu::RestrictedAmd, "1002", 0),
        ] {
            let t = Topology {
                source: Source::Physical("nv".into()),
                nv: Some("nv".into()),
                other: Some(format!(r"PCI\VEN_{vendor}&123")),
                d: Some(0),
                virtual_count,
            };
            let panel =
                |after: &Topology, state| panel_telemetry(&t, after, cpu, Some(0x55), state);
            assert!(panel(&t, Some(0xaa)));
            for (observation, accepted) in [
                (Some(t.clone()), true),
                (None, false),
                (
                    Some(Topology {
                        d: Some(3),
                        ..t.clone()
                    }),
                    false,
                ),
                (
                    Some(Topology {
                        source: Source::NoActivePanel,
                        ..t.clone()
                    }),
                    false,
                ),
            ] {
                let mut slot = Slot::default();
                slot.panel = Some(t.clone());
                slot.defer_panel(6);
                slot.rechecking = true;
                slot.result = observation.map(Observation::PanelOnly);
                assert_eq!(slot.finish_panel_check(), Some(accepted.then_some(6)));
                assert_eq!(slot.finish_panel_check(), None);
                assert_eq!(slot.panel.is_some(), accepted);
                slot.withdraw();
                assert!(slot.panel.is_none() && slot.recheck.is_none());
            }
            assert!(panel_telemetry(&t, &t, cpu, None, None));
            for selected in [None, Some(Route::Integrated)] {
                assert_eq!(
                    observed_route(&t, cpu, Some(0x55), Some(0xaa), true, selected),
                    None
                );
            }
            for selected in [Route::Hybrid, Route::Discrete] {
                assert_eq!(
                    observed_route(&t, cpu, Some(0x55), Some(0xaa), true, Some(selected)),
                    Some(Route::Discrete)
                );
            }
            assert_eq!(
                stable_native_route(&t, &t, cpu, Some(0x55), Some(0xaa)),
                Some(Route::Discrete)
            );
            assert_eq!(
                stable_native_route(&t, &t, cpu, None, None),
                Some(Route::Discrete)
            );
            for power in [Some(3), None] {
                let drift = Topology {
                    d: power,
                    ..t.clone()
                };
                assert!(stable_native_route(&drift, &t, cpu, None, None).is_none());
                assert!(stable_native_route(&t, &drift, cpu, None, None).is_none());
            }
            for state in [0x55, 0xff, 0] {
                assert!(!panel(&t, Some(state)));
            }
            assert!(!panel_telemetry(
                &t,
                &t,
                Cpu::NoIntegrated { intel: true },
                None,
                None
            ));
            let wrong = if cpu == Cpu::Intel {
                Cpu::Amd
            } else {
                Cpu::Intel
            };
            assert!(!panel_telemetry(&t, &t, wrong, None, None));
            for kind in [
                wrong,
                Cpu::NoIntegrated {
                    intel: cpu == Cpu::Intel,
                },
            ] {
                assert!(resolve(&t, kind, Some(0x55), Some(0xaa), true).is_none());
            }
            assert!(resolve(&t, cpu, None, Some(0x55), true).is_none());
            assert!(resolve(&t, cpu, Some(0x55), Some(0x55), true).is_none());
            assert!(resolve(&t, cpu, None, None, false).is_none());
            for d in [Some(3), None] {
                let stale = Topology { d, ..t.clone() };
                assert!(!panel(&stale, Some(0xaa)));
                assert!(!panel_telemetry(&stale, &t, cpu, None, None));
            }
            let mut changed = t.clone();
            changed.source = Source::NoActivePanel;
            assert!(!panel(&changed, Some(0xaa)));
            assert!(!panel_telemetry(&changed, &changed, cpu, None, None));
            changed.source = Source::Physical(t.other.clone().unwrap());
            assert!(!panel_telemetry(&changed, &changed, cpu, None, None));
        }
    }
    #[test]
    fn r29_physical_route_survives_missing_acpi_but_not_a_conflict() {
        let mut t = Topology {
            nv: Some("nv".into()),
            source: Source::Physical("nv".into()),
            ..Default::default()
        };
        assert_eq!(resolve(&t, Cpu::Intel, None, None, true), Some(Discrete));
        assert_eq!(resolve(&t, Cpu::Intel, None, Some(0x55), true), None);
        t.other = Some(r"PCI\VEN_8086&123".into());
        t.source = Source::Physical(t.other.clone().unwrap());
        assert_eq!(resolve(&t, Cpu::Intel, None, None, true), Some(Hybrid));
        assert_eq!(resolve(&t, Cpu::Intel, None, None, false), None);
        assert_eq!(
            stable_native_route(&t, &t, Cpu::Intel, None, None),
            Some(Hybrid)
        );
        let mut changed = t.clone();
        changed.nv = None;
        assert_eq!(
            stable_native_route(&t, &changed, Cpu::Intel, None, None),
            None
        );
        assert_eq!(
            stable_native_route(&t, &t, Cpu::Intel, None, Some(0x55)),
            None
        );
        t.nv = None;
        assert_eq!(resolve(&t, Cpu::Intel, None, None, true), Some(Integrated));
        t.source = Source::NoActivePanel;
        assert_eq!(resolve(&t, Cpu::Intel, None, None, true), None);
        assert_eq!(
            stage::Grant::new(
                Cpu::Intel,
                "OemMagicVariable",
                Header {
                    size: 99,
                    ap: Some(23),
                    raw: Some(4)
                },
                None,
                None
            )
            .unwrap()
            .capabilities()
            .paths,
            0
        );
    }
    #[test]
    fn running_is_independent_of_firmware() {
        assert_eq!(
            adapter_instance(r"\\?\PCI#VEN_10DE&DEV_2820#4&AB#{GUID}").as_deref(),
            Some(r"PCI\VEN_10DE&DEV_2820\4&AB")
        );
        assert!(adapter_instance("PCI").is_none());
        let mut t = Topology {
            nv: Some("nv".into()),
            source: Source::Physical("nv".into()),
            ..Default::default()
        };
        let route = |t: &Topology, b| resolve(t, Cpu::Intel, Some(0x55), Some(b), false);
        assert_eq!(route(&t, 0xaa), Some(Discrete));
        assert_eq!(route(&t, 0x55), None);
        t.other = Some(r"PCI\VEN_8086&123".into());
        assert_eq!(route(&t, 0xaa), None);
        t.source = Source::Physical(t.other.clone().unwrap());
        assert_eq!(route(&t, 0xaa), Some(Hybrid));
        assert_eq!(route(&t, 0x55), Some(Integrated));
        assert_eq!(route(&t, 0), None);
        t.nv = None;
        assert_eq!(route(&t, 0xaa), None);
    }
    #[test]
    fn native_dual_no_active_panel_route_is_reused_for_tuning() {
        let t = Topology {
            nv: Some("PCI\\VEN_10DE&DEV_2820".into()),
            other: Some(r"PCI\VEN_8086&123".into()),
            source: Source::NoActivePanel,
            ..Default::default()
        };
        assert_eq!(resolve(&t, Cpu::Intel, Some(0xaa), Some(0xaa), false), None);
        assert_eq!(
            resolve(&t, Cpu::Intel, Some(0xaa), Some(0xaa), true),
            Some(Hybrid)
        );
        let changed = Topology {
            other: Some(r"PCI\VEN_8086&456".into()),
            ..t.clone()
        };
        assert!(!t.consistent(&changed));
    }
    #[test]
    fn late_observation_cannot_cross_sessions() {
        for cancel in [true, false] {
            let mut s = Slot::default();
            let now = Instant::now();
            assert!(
                s.launch(now + Duration::from_secs(5), || Some(Observation::Routes(
                    Reading {
                        selected: Some(Integrated),
                        running: Hybrid,
                        size: 123,
                        boot: 100,
                        permission: None
                    }
                )))
            );
            if cancel {
                s.cancel()
            }
            assert_eq!(
                openme_ipc::wait_until(&[s.signal().unwrap()], 5000).unwrap(),
                Some(0)
            );
            assert_eq!(s.poll(now).unwrap(), !cancel);
            assert!(!s.busy());
            assert_eq!(s.result.is_some(), !cancel);
            assert!(!s.poll(now).unwrap());
        }
    }
    #[test]
    fn q61_gpu_read_loss_withdraws_permission_without_stopping_host() {
        let mut s = Slot::default();
        s.command = Some(Command::ReadGpu);
        let now = Instant::now();
        assert!(s.launch(now + BUDGET, || panic!("injected GPU read failure")));
        assert_eq!(
            openme_ipc::wait_until(&[s.signal().unwrap()], 5000).unwrap(),
            Some(0)
        );
        assert_eq!(s.poll(now), Ok(true));
        assert!(s.result.is_none() && s.permission.is_none() && s.signal().is_none());
    }
    #[test]
    fn panic_signals_the_thread_handle_and_retires_the_job() {
        let mut s = Slot::default();
        let now = Instant::now();
        assert!(s.launch(now + BUDGET, || panic!("injected GPU failure")));
        assert_eq!(s.deadline(), Some(now + BUDGET));
        assert_eq!(
            openme_ipc::wait_until(&[s.signal().unwrap()], 5000).unwrap(),
            Some(0)
        );
        assert_eq!(s.poll(now), Err("hardware boundary panic"));
        assert!(s.signal().is_none() && s.deadline().is_none());
    }
    #[test]
    fn timeout_or_cancel_waits_for_real_exit_then_removes_handle() {
        for timeout in [false, true] {
            let mut s = Slot::default();
            let tx = s.pending_read();
            let end = s.deadline().unwrap();
            if timeout {
                assert!(s.poll(end).unwrap());
            } else {
                s.cancel();
            }
            assert!(s.deadline().is_none() && !s.poll(end).unwrap());
            let signal = s.signal().unwrap();
            assert_eq!(openme_ipc::wait_until(&[signal], 0).unwrap(), None);
            tx.send(()).unwrap();
            assert_eq!(openme_ipc::wait_until(&[signal], 5000).unwrap(), Some(0));
            assert!(!s.poll(end).unwrap());
            assert!(s.signal().is_none() && !s.busy() && s.result.is_none());
        }
    }
    #[test]
    fn hung_driver_expires_once_without_blocking_or_replaying() {
        let mut s = Slot::default();
        let now = Instant::now();
        let (tx, rx) = std::sync::mpsc::channel();
        assert!(s.launch(now, move || {
            rx.recv_timeout(Duration::from_secs(2)).unwrap();
            Some(Observation::Routes(Reading {
                selected: Some(Hybrid),
                running: Discrete,
                size: 512,
                boot: 123,
                permission: None,
            }))
        }));
        assert!(s.poll(now).unwrap());
        assert!(s.busy());
        assert!(!s.poll(now).unwrap());
        assert!(!s.launch(now, || None));
        tx.send(()).unwrap();
        s.drain().unwrap();
        assert!(!s.busy() && s.result.is_none());
    }
}

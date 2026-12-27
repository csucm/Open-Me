//! GPU evidence and serialized cold staging. Only the resident actor consumes results.
mod stage;
use super::{probe, Store, SystemInfoSnapshot};
use hardware_adapter::{board::runtime, commands::Route, driver::Save};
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
fn topology() -> Result<Topology, &'static str> {
    topology_with_nvidia(|_, _| {})
}

// Device Manager's existing description is available even in D3. Do not
// initialize NVML or open the adapter to populate a startup card.
pub(super) fn startup_4070() -> bool {
    let mut matched = false;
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
            matched = bytes[..size as usize]
                .chunks_exact(2)
                .map(|v| u16::from_le_bytes([v[0], v[1]]))
                .eq("NVIDIA GeForce RTX 4070 Laptop GPU\0".encode_utf16());
        }
    });
    matched && result.is_ok_and(|t| t.nv.is_some())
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
            } else if !s.starts_with(r"ROOT\") && !s.starts_with(r"SWD\") {
                return Err("unexpected_display_device");
            }
        }
    }
    Err("pnp_limit")
}
impl Topology {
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
fn resolve(
    t: &Topology,
    kind: Cpu,
    support: Option<u64>,
    state: Option<u64>,
    native_dual: bool,
) -> Option<Route> {
    let (capability, current) = acpi_pair(support, state)?;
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
pub(super) fn current() -> Option<Route> {
    let kind = cpu(&probe::identity().cpu_name)?;
    let t = topology().ok()?;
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
struct Reading {
    selected: Route,
    running: Route,
    size: usize,
    boot: u64,
    permission: Option<Permission>,
}
fn observe(
    expected: &Identity,
    end: Instant,
    unlocked: bool,
    size: &mut Option<usize>,
) -> Option<Reading> {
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
    let stable = matches!((&before,&after),(Ok(a),Ok(b)) if a.consistent(b));
    let t = after.as_ref().ok();
    let native =
        valid && expected.fans == FanTopology::Dual && probe::still_native(expected.control);
    let running = kind
        .zip(t)
        .and_then(|(c, p)| resolve(p, c, support, state, native));
    let ok = valid && stable && selected.is_some() && running.is_some() && Instant::now() < end;
    let mut permission = if ok && native {
        stage::Grant::new(kind?, var, header?, support, state)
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
    eprintln!(
        "gpu.read {}",
        serde_json::json!({
        "variable":var,"oem_missing":var=="UniWillVariable","error":result.err().map(|e|format!("{e:?}")),
        "bytes":header.map(|h|h.size),"ap67":header.and_then(|h|h.ap),"mode98":header.and_then(|h|h.raw),
        "ap_known":header.is_some_and(Header::known_ap),
        "cpu":id.cpu_name,"board":id.board_model,"product":id.system_product,"bios":id.bios_version,"project":expected.control[0],
        "source":vendor,"nv":t.map(|p|p.nv.is_some()),"other":t.map(|p|p.other.is_some()),
        "topology_reason":reason,"d_before":before.ok().and_then(|p|p.d),"d_after":t.and_then(|p|p.d),
        "support":support.map(|s|s as u8),"state":state.map(|s|s as u8),
        "selected":selected.map(|r|r as u8),"running":running.map(|r|r as u8),"confirmed":ok,"writable":caps.writable,"paths":caps.paths,"igpu_lock":caps.igpu_lock
        })
    );
    if !ok {
        return None;
    }
    let boot = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs()
        .checked_sub(unsafe { GetTickCount64() } / 1000)?;
    Some(Reading {
        selected: selected?,
        running: running?,
        size: header?.size,
        boot,
        permission,
    })
}
fn record(store: &Store, id: &Identity, v: &Reading) {
    if store
        .record_gpu(&id.key, v.boot, v.selected as u8, v.running as u8)
        .is_err()
    {
        eprintln!("gpu.boot: corroboration unavailable");
    }
}
pub(crate) type Shared = Rc<RefCell<Slot>>;
struct Job {
    worker: JoinHandle<Option<Reading>>,
    read_only: bool,
    end: Instant,
    discard: bool,
}
#[derive(Default)]
pub(crate) struct Slot {
    identity: Option<Identity>,
    unlocked: bool,
    preference: Option<hardware_adapter::storage::UnlockReader>,
    job: Option<Job>,
    result: Option<Reading>,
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
    ) -> Option<(Route, Route, usize, GpuSwitch)> {
        let identity = Identity::new(id, control, fans);
        // Both paths adjust privileges on a fresh, non-impersonating thread.
        self.preference = (fans == FanTopology::Dual && cpu(&id.cpu_name) == Some(Cpu::Dual))
            .then(|| store.unlock_reader());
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
                let result = observe(
                    &worker_id,
                    Instant::now() + Duration::from_secs(6),
                    unlocked,
                    &mut measured,
                );
                (result, measured)
            })
            .ok()
            .and_then(|worker| worker.join().ok())
            .and_then(|(reading, measured)| {
                *size = measured;
                reading
            })
        else {
            // Keep only the binding needed for an explicit ReadGpu.
            self.identity = Some(identity);
            self.permission = None;
            self.unlocked = false;
            return None;
        };
        record(store, &identity, &v);
        self.permission = v.permission;
        self.unlocked = self.capabilities().igpu_lock == IgpuLock::SoftUnlocked;
        self.identity = Some(identity);
        Some((v.selected, v.running, v.size, self.capabilities()))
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
        if identity.fans != FanTopology::Dual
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
        if self.busy() || self.result.is_some() {
            return None;
        }
        let expected = self.identity.as_ref()?;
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
        if !valid || expected.fans != FanTopology::Dual || !probe::still_native(expected.control) {
            return None;
        }
        let kind = cpu(&id.cpu_name)?;
        let before = topology().ok()?;
        let support = mulong_query_raw(0x30000000003);
        let state = mulong_query_raw(0x30000000002);
        let after = topology().ok()?;
        before
            .consistent(&after)
            .then(|| resolve(&after, kind, support, state, true))
            .flatten()
    }
    pub(super) fn take(
        &mut self,
        store: &Store,
        command: &Command,
    ) -> Option<(Route, Route, GpuSwitch)> {
        let v = self.result.take()?;
        if self.command.take().as_ref() != Some(command) {
            return None;
        }
        record(store, self.identity.as_ref()?, &v);
        self.permission = v.permission;
        if matches!(command, Command::ReadGpu) && self.permission.is_some() {
            self.unlocked = self.capabilities().igpu_lock == IgpuLock::SoftUnlocked;
        }
        Some((v.selected, v.running, self.capabilities()))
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
    pub(crate) fn withdraw(&mut self) {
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
                self.launch(end, move || observe(&id, end, unlocked, &mut None))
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
                if caps != s.switching.grants()
                    || !caps.candidate_target(target)
                    || id.fans != FanTopology::Dual
                {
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
                })
            }
            _ => false,
        }
    }
    fn launch(
        &mut self,
        end: Instant,
        f: impl FnOnce() -> Option<Reading> + Send + 'static,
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
            read_only: matches!(self.command, Some(Command::ReadGpu)),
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
    fn finish(self) -> Checked<Option<Reading>> {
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
            assert!(s.launch(now + Duration::from_secs(5), || Some(Reading {
                selected: Integrated,
                running: Hybrid,
                size: 123,
                boot: 100,
                permission: None
            })));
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
            Some(Reading {
                selected: Hybrid,
                running: Discrete,
                size: 512,
                boot: 123,
                permission: None,
            })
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

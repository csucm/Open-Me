//! Calibrated P0 ABI. Only NVML exposes a setter, and it takes one domain.
//! The module and both initialized APIs live for one owner transaction.
use hardware_adapter::board::clocks::{Device, Domain, Reading};
use std::{
    ffi::c_void,
    mem::transmute,
    ptr::null_mut,
    sync::atomic::{AtomicBool, Ordering},
};
use windows::{
    core::{s, w, PCWSTR},
    Win32::{
        Foundation::{FreeLibrary, HANDLE, HMODULE},
        System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
    },
};

type Handle = *mut c_void;
type Init = unsafe extern "C" fn() -> i32;
type Count = unsafe extern "C" fn(*mut u32) -> i32;
type Lookup = unsafe extern "C" fn(u32, *mut Handle) -> i32;
type Info = unsafe extern "C" fn(Handle, *mut Pci) -> i32;
type Clock = unsafe extern "C" fn(Handle, *mut Offset) -> i32;
type Enumerate = unsafe extern "C" fn(*mut Handle, *mut u32) -> i32;
type Pstates = unsafe extern "C" fn(Handle, *mut u32) -> i32;
type Address = unsafe extern "C" fn(Handle, *mut u32) -> i32;
type Id = unsafe extern "C" fn(Handle, *mut u32, *mut u32, *mut u32, *mut u32) -> i32;
type Query = unsafe extern "C" fn(u32) -> Handle;
const P0_V1: u32 = (1 << 16) | 7316;
const OFFSET_V1: u32 = (1 << 24) | 24;
static RELEASE_FAILED: AtomicBool = AtomicBool::new(false);

#[repr(C)]
#[derive(Default)]
struct Pci {
    legacy: [u8; 16],
    ids: [u32; 5],
    address: [u8; 32],
}
#[repr(C)]
struct Offset {
    version: u32,
    domain: u32,
    state: u32,
    value: i32,
    min: i32,
    max: i32,
}
const _: () = assert!(size_of::<Pci>() == 68 && size_of::<Offset>() == 24);
impl Offset {
    fn new(i: usize, value: i32) -> Self {
        Self {
            version: OFFSET_V1,
            domain: [0, 2][i],
            state: 0,
            value,
            min: 0,
            max: 0,
        }
    }
}

fn driver_matches(text: &[u8], v: u32) -> bool {
    // NVML reports e.g. "581.08" and NVAPI reports 58108.
    (10000..=99999).contains(&v)
        && text.starts_with(format!("{}.{:02}\0", v / 100, v % 100).as_bytes())
}

// Match the unique awake Windows display to both vendor APIs. Only retain
// PCI model/subsystem fields, never the Windows instance identifier.
fn display_ids(instance: &str) -> Option<[u32; 2]> {
    let rest = instance.strip_prefix(r"PCI\VEN_10DE&DEV_")?;
    let (dev, rest) = rest.split_once("&SUBSYS_")?;
    let sub = rest.split(['&', '\\']).next()?;
    if dev.len() != 4
        || sub.len() != 8
        || !dev
            .bytes()
            .chain(sub.bytes())
            .all(|c| c.is_ascii_hexdigit())
    {
        return None;
    }
    let dev = u32::from_str_radix(dev, 16).ok()?;
    let sub = u32::from_str_radix(sub, 16).ok()?;
    (dev != 0 && dev != 0xffff && sub != 0 && sub != u32::MAX)
        .then_some([(dev << 16) | 0x10de, sub])
}

fn pci_matches(pci: &Pci, display: [u32; 2], [bus, slot, dev, sub]: [u32; 4]) -> bool {
    (1..=255).contains(&bus)
        && slot < 32
        && [dev, sub] == display
        && pci.ids == [0, bus, slot, dev, sub]
        && pci
            .address
            .starts_with(format!("00000000:{bus:02X}:{slot:02X}.0\0").as_bytes())
}

#[test]
fn r31_clock_requires_one_consistent_pci_identity() {
    for (bus, slot, dev, sub) in [
        (1, 0, 0x282010de, 0x13991d05),
        (10, 3, 0x2d5810de, 0x12341d05),
    ] {
        let id = format!(
            r"PCI\VEN_10DE&DEV_{:04X}&SUBSYS_{sub:08X}&REV_A1\TEST",
            dev >> 16
        );
        let ids = display_ids(&id).unwrap();
        let mut pci = Pci {
            ids: [0, bus, slot, dev, sub],
            ..Default::default()
        };
        let addr = format!("00000000:{bus:02X}:{slot:02X}.0\0");
        pci.address[..addr.len()].copy_from_slice(addr.as_bytes());
        let api = [bus, slot, dev, sub];
        assert!(pci_matches(&pci, ids, api));
        for i in 0..4 {
            let mut changed = api;
            changed[i] ^= 1;
            assert!(!pci_matches(&pci, ids, changed));
        }
        assert!(!pci_matches(&pci, [dev, sub ^ 1], api));
        pci.address[15] = b'1';
        assert!(!pci_matches(&pci, ids, api));
    }
    for bad in [
        r"PCI\VEN_8086&DEV_2820&SUBSYS_13991D05",
        r"PCI\VEN_10DE&DEV_1234",
        r"PCI\VEN_10DE&DEV_0000&SUBSYS_12345678",
        r"PCI\VEN_10DE&DEV_1234&SUBSYS_FFFFFFFF",
    ] {
        assert!(display_ids(bad).is_none());
    }
}

#[test]
fn r31_clock_driver_matches_observed_versions() {
    assert!(driver_matches(b"621.47\0", 62147));
    assert!(driver_matches(b"581.08\0", 58108));
    for bad in [
        b"581.08".as_slice(),
        b"581.8\0",
        b"581.08x\0",
        b"+81.08\0",
        b"000.00\0",
    ] {
        assert!(!driver_matches(bad, 58108));
    }
    assert!(!driver_matches(b"581.08\0", 58109));
}

struct Library(HMODULE, Option<Init>);
impl Library {
    fn load(name: PCWSTR) -> Option<Self> {
        // SAFETY: only static system DLL names are passed here.
        unsafe {
            Some(Self(
                LoadLibraryExW(name, HANDLE::default(), LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?,
                None,
            ))
        }
    }
}
impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: shutdown is registered exactly once after successful initialization.
        unsafe {
            let stopped = self.1.is_none_or(|close| close() == 0);
            if !stopped || FreeLibrary(self.0).is_err() {
                RELEASE_FAILED.store(true, Ordering::Release);
                eprintln!("GPU clock driver release failed");
            }
        }
    }
}
use openme_protocol::diagnostics::{ClockFailure as Failure, NativeReport};
// A failure code is diagnostic only. Neither a successful recovery read nor
// an unavailable report buffer may alter the outcome of a driver operation.
#[derive(Clone)]
struct Diagnostic(std::rc::Rc<std::cell::RefCell<NativeReport>>);
impl Diagnostic {
    fn record(&self, value: Option<Failure>) {
        if let Ok(mut report) = self.0.try_borrow_mut() {
            report.tuning.clock_failure = value;
        }
    }
    fn failed<T>(&self, stage: Failure) -> Option<T> {
        self.record(Some(stage));
        None
    }
}
struct Session {
    diagnostic: Diagnostic,
    id: u64,
    _api: Library,
    _ml: Library,
    count: Count,
    lookup: Lookup,
    info: Info,
    get: Clock,
    set: Clock,
    enumerate: Enumerate,
    display: [u32; 2],
    pci_id: Id,
    bus: Address,
    slot: Address,
    bound_pci: Option<[u32; 5]>,
    states: Pstates,
    gpu: Handle,
    nv: Handle,
}

pub(super) fn open(
    id: u64,
    report: std::rc::Rc<std::cell::RefCell<NativeReport>>,
) -> Option<Box<dyn Device>> {
    let diagnostic = Diagnostic(report);
    let mut stage = Failure::Device;
    let result = open_checked(id, &diagnostic, &mut stage);
    diagnostic.record(result.is_none().then_some(stage));
    result
}
fn open_checked(id: u64, diagnostic: &Diagnostic, stage: &mut Failure) -> Option<Box<dyn Device>> {
    if RELEASE_FAILED.load(Ordering::Acquire) || openme_ipc::discrete_state() != Some((id, true)) {
        return None;
    }
    *stage = Failure::Display;
    let display = display_ids(&super::gpu::clock_instance()?)?;
    *stage = Failure::Library;
    let mut ml = Library::load(w!("nvml.dll"))?;
    let mut api = Library::load(w!("nvapi64.dll"))?;
    *stage = Failure::Api;
    // SAFETY: signatures match nvml.h and NVAPI x64. Resolve before use,
    // retain both modules, and pass only aligned buffers of the indicated sizes.
    unsafe {
        macro_rules! export {
            ($lib:ident,$name:literal,$ty:ty) => {
                transmute::<unsafe extern "system" fn() -> isize, $ty>(GetProcAddress(
                    $lib.0,
                    s!($name),
                )?)
            };
        }
        let query = export!(api, "nvapi_QueryInterface", Query);
        macro_rules! getter {
            ($code:expr,$ty:ty) => {{
                let p = query($code);
                if p.is_null() {
                    return None;
                }
                transmute::<Handle, $ty>(p)
            }};
        }
        let shutdown = export!(ml, "nvmlShutdown", Init);
        let unload = getter!(0xd22bdd7e, Init);
        *stage = Failure::Init;
        if export!(ml, "nvmlInit_v2", Init)() != 0 {
            return None;
        }
        ml.1 = Some(shutdown);
        if getter!(0x0150e828, Init)() != 0 {
            return None;
        }
        api.1 = Some(unload);
        *stage = Failure::Driver;
        let version = export!(
            ml,
            "nvmlSystemGetDriverVersion",
            unsafe extern "C" fn(*mut u8, u32) -> i32
        );
        let driver = getter!(0x2926aaad, unsafe extern "C" fn(*mut u32, *mut u8) -> i32);
        let mut text = [0u8; 128];
        let mut v = 0;
        if version(text.as_mut_ptr(), 128) != 0
            || driver(&mut v, [0u8; 128].as_mut_ptr()) != 0
            || !driver_matches(&text, v)
        {
            return None;
        }
        *stage = Failure::Api;
        let mut session = Session {
            diagnostic: diagnostic.clone(),
            id,
            count: export!(ml, "nvmlDeviceGetCount_v2", Count),
            lookup: export!(ml, "nvmlDeviceGetHandleByIndex_v2", Lookup),
            info: export!(ml, "nvmlDeviceGetPciInfo_v3", Info),
            get: export!(ml, "nvmlDeviceGetClockOffsets", Clock),
            set: export!(ml, "nvmlDeviceSetClockOffsets", Clock),
            display,
            pci_id: getter!(0x2ddfb66e, Id),
            bus: getter!(0x1be0b8e5, Address),
            slot: getter!(0x2a0a350f, Address),
            bound_pci: None,
            enumerate: getter!(0xe5ac921f, Enumerate),
            states: getter!(0x6ff81213, Pstates),
            gpu: null_mut(),
            nv: null_mut(),
            _api: api,
            _ml: ml,
        };
        *stage = Failure::Pci;
        let (gpu, nv, pci) = session.identify()?;
        session.bound_pci = Some(pci);
        session.gpu = gpu;
        session.nv = nv;
        Some(Box::new(session))
    }
}
impl Session {
    fn handles(&self) -> Option<(Handle, Handle)> {
        let (gpu, nv, pci) = self.identify()?;
        (self.bound_pci == Some(pci)).then_some((gpu, nv))
    }

    fn identify(&self) -> Option<(Handle, Handle, [u32; 5])> {
        if openme_ipc::discrete_state() != Some((self.id, true)) {
            return None;
        }
        let mut gpus = [null_mut(); 64];
        let mut n = 0;
        let mut gpu = null_mut();
        let mut pci = Pci::default();
        // SAFETY: NVAPI_MAX_PHYSICAL_GPUS slots and nvmlPciInfo_t v3.
        unsafe {
            if (self.count)(&mut n) != 0
                || n != 1
                || (self.lookup)(0, &mut gpu) != 0
                || gpu.is_null()
                || (self.info)(gpu, &mut pci) != 0
                || (self.enumerate)(gpus.as_mut_ptr(), &mut n) != 0
                || n != 1
                || gpus[0].is_null()
            {
                return None;
            }
            let (mut dev, mut sub, mut rev, mut ext, mut bus, mut slot) = (0, 0, 0, 0, 0, 0);
            if (self.pci_id)(gpus[0], &mut dev, &mut sub, &mut rev, &mut ext) != 0
                || (self.bus)(gpus[0], &mut bus) != 0
                || (self.slot)(gpus[0], &mut slot) != 0
                || !pci_matches(&pci, self.display, [bus, slot, dev, sub])
            {
                return None;
            }
        }
        Some((gpu, gpus[0], pci.ids))
    }
}

// NV_GPU_PERF_PSTATES20_INFO_V1. Five header words, sixteen 114-word
// states, eight 11-word clock entries per state. Reject duplicate matches.
fn paired(w: &[u32; 1829], ml: [Offset; 2], observed: &mut Reading) -> Option<[Domain; 2]> {
    if w[0] != P0_V1 || !(1..=16).contains(&w[2]) || !(1..=8).contains(&w[3]) || w[4] > 4 {
        return None;
    }
    let mut states = w[5..]
        .chunks_exact(114)
        .take(w[2] as usize)
        .filter(|s| s[0] == 0);
    let p = states.next()?;
    if states.next().is_some() {
        return None;
    }
    let row_for = |i: usize| {
        let mut rows = p[2..]
            .chunks_exact(11)
            .take(w[3] as usize)
            .filter(|r| r[0] == [0, 4][i]);
        let row = rows.next()?;
        let v = &ml[i];
        if rows.next().is_some() || (v.version, v.domain, v.state) != (OFFSET_V1, [0, 2][i], 0) {
            return None;
        }
        Some(row)
    };
    let rows = [row_for(0)?, row_for(1)?];
    observed.nvapi_khz = Some(rows.map(|row| row[3] as i32));
    let domain = |i: usize| {
        let row = rows[i];
        let v = &ml[i];
        for (native, api) in [v.value, v.min, v.max].into_iter().zip(&row[3..6]) {
            if native.checked_mul([1000, 500][i])? != *api as i32 {
                return None;
            }
        }
        Some(Domain {
            value: v.value,
            min: v.min,
            max: v.max,
            editable: w[1] & p[1] & row[2] & 1 != 0,
        })
    };
    Some([domain(0)?, domain(1)?])
}

#[test]
fn p0_requires_unique_domains_exact_units_and_valid_layout() {
    let mut w = [0u32; 1829];
    w[..5].copy_from_slice(&[P0_V1, 1, 1, 2, 0]);
    w[6] = 1;
    w[9..13].copy_from_slice(&[1, 1000, (-1000000i32) as u32, 1000000]);
    w[18] = 4;
    w[20..24].copy_from_slice(&[1, 6500, (-1000000i32) as u32, 3000000]);
    let read = |w: &[u32; 1829]| {
        let mut ml = [Offset::new(0, 1), Offset::new(1, 13)];
        ml[0].min = -1000;
        ml[0].max = 1000;
        ml[1].min = -2000;
        ml[1].max = 6000;
        paired(w, ml, &mut Reading::default())
    };
    assert_eq!(read(&w).unwrap().map(|d| d.value), [1, 13]);
    for (i, v) in [(0, 0), (2, 2), (3, 9), (4, 5), (18, 0), (21, 6501), (22, 0)] {
        let mut bad = w;
        bad[i] = v;
        assert!(read(&bad).is_none());
    }
    w[20] = 0;
    assert_eq!(read(&w).unwrap().map(|d| d.editable), [true, false]);
}

impl Device for Session {
    fn read(&self, observed: &mut Reading) -> Option<[Domain; 2]> {
        if self.handles() != Some((self.gpu, self.nv)) {
            return self.diagnostic.failed(Failure::Pci);
        }
        let mut ml = [Offset::new(0, 0), Offset::new(1, 0)];
        let mut w = [0u32; 1829];
        w[0] = P0_V1;
        // SAFETY: fresh validated handles and versioned P0 output buffers.
        unsafe {
            for d in &mut ml {
                if (self.get)(self.gpu, d) != 0 {
                    return self.diagnostic.failed(Failure::NvmlRead);
                }
            }
            observed.nvml_mhz = Some([ml[0].value, ml[1].value]);
            if (self.states)(self.nv, w.as_mut_ptr()) != 0 {
                return self.diagnostic.failed(Failure::P0Read);
            }
        }
        paired(&w, ml, observed).or_else(|| self.diagnostic.failed(Failure::P0Layout))
    }
    fn set(&self, i: usize, value: i32) -> bool {
        if i >= 2 || self.handles() != Some((self.gpu, self.nv)) {
            self.diagnostic.record(Some(Failure::Pci));
            return false;
        }
        // SAFETY: only the owner supplies a checked single-domain P0 value.
        let accepted = unsafe { (self.set)(self.gpu, &mut Offset::new(i, value)) == 0 };
        // The calibration used this settle interval. A failed call can also
        // have changed P0, so wait before the compensating read in either case.
        std::thread::sleep(std::time::Duration::from_millis(80));
        if !accepted {
            self.diagnostic.record(Some(Failure::Set));
        }
        accepted
    }
}

#[test]
fn r33_chain_clock_failure_diagnostics_are_passive() {
    let report = std::rc::Rc::new(std::cell::RefCell::new(NativeReport::default()));
    let diag = Diagnostic(report.clone());
    for reason in [
        Failure::Device,
        Failure::Driver,
        Failure::Pci,
        Failure::P0Layout,
        Failure::Set,
    ] {
        assert_eq!(diag.failed::<u8>(reason), None);
        let locked = report.borrow();
        diag.record(None);
        assert_eq!(locked.tuning.clock_failure, Some(reason));
    }
}

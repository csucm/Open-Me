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
type Lookup = unsafe extern "C" fn(*const u8, *mut Handle) -> i32;
type Info = unsafe extern "C" fn(Handle, *mut Pci) -> i32;
type Clock = unsafe extern "C" fn(Handle, *mut Offset) -> i32;
type Enumerate = unsafe extern "C" fn(*mut Handle, *mut u32) -> i32;
type Pstates = unsafe extern "C" fn(Handle, *mut u32) -> i32;
type Address = unsafe extern "C" fn(Handle, *mut u32) -> i32;
type Id = unsafe extern "C" fn(Handle, *mut u32, *mut u32, *mut u32, *mut u32) -> i32;
type Query = unsafe extern "C" fn(u32) -> Handle;
const BDF: &[u8] = b"00000000:01:00.0\0";
const PCI: [u32; 5] = [0, 1, 0, 0x282010de, 0x13991d05];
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
struct Session {
    id: u64,
    _api: Library,
    _ml: Library,
    count: Count,
    lookup: Lookup,
    info: Info,
    get: Clock,
    set: Clock,
    enumerate: Enumerate,
    states: Pstates,
    gpu: Handle,
    nv: Handle,
}

pub(super) fn open(id: u64) -> Option<Box<dyn Device>> {
    if RELEASE_FAILED.load(Ordering::Acquire) || openme_ipc::discrete_state() != Some((id, true)) {
        return None;
    }
    let mut ml = Library::load(w!("nvml.dll"))?;
    let mut api = Library::load(w!("nvapi64.dll"))?;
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
        if export!(ml, "nvmlInit_v2", Init)() != 0 {
            return None;
        }
        ml.1 = Some(shutdown);
        if getter!(0x0150e828, Init)() != 0 {
            return None;
        }
        api.1 = Some(unload);
        let version = export!(
            ml,
            "nvmlSystemGetDriverVersion",
            unsafe extern "C" fn(*mut u8, u32) -> i32
        );
        let driver = getter!(0x2926aaad, unsafe extern "C" fn(*mut u32, *mut u8) -> i32);
        let mut text = [0u8; 128];
        let mut v = 0;
        if version(text.as_mut_ptr(), 128) != 0
            || !text.starts_with(b"621.47\0")
            || driver(&mut v, text.as_mut_ptr()) != 0
            || v != 62147
        {
            return None;
        }
        let mut session = Session {
            id,
            count: export!(ml, "nvmlDeviceGetCount_v2", Count),
            lookup: export!(ml, "nvmlDeviceGetHandleByPciBusId_v2", Lookup),
            info: export!(ml, "nvmlDeviceGetPciInfo_v3", Info),
            get: export!(ml, "nvmlDeviceGetClockOffsets", Clock),
            set: export!(ml, "nvmlDeviceSetClockOffsets", Clock),
            enumerate: getter!(0xe5ac921f, Enumerate),
            states: getter!(0x6ff81213, Pstates),
            gpu: null_mut(),
            nv: null_mut(),
            _api: api,
            _ml: ml,
        };
        let (gpu, nv) = session.handles()?;
        let (mut dev, mut sub, mut rev, mut ext, mut bus, mut slot) = (0, 0, 0, 0, 0, 0);
        if getter!(0x2ddfb66e, Id)(nv, &mut dev, &mut sub, &mut rev, &mut ext) != 0
            || getter!(0x1be0b8e5, Address)(nv, &mut bus) != 0
            || getter!(0x2a0a350f, Address)(nv, &mut slot) != 0
            || [0, bus, slot, dev, sub] != PCI
        {
            return None;
        }
        session.gpu = gpu;
        session.nv = nv;
        Some(Box::new(session))
    }
}
impl Session {
    fn handles(&self) -> Option<(Handle, Handle)> {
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
                || (self.lookup)(BDF.as_ptr(), &mut gpu) != 0
                || gpu.is_null()
                || (self.info)(gpu, &mut pci) != 0
                || pci.ids != PCI
                || !pci.address.starts_with(BDF)
                || (self.enumerate)(gpus.as_mut_ptr(), &mut n) != 0
                || n != 1
                || gpus[0].is_null()
            {
                return None;
            }
        }
        Some((gpu, gpus[0]))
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
        if self.handles()? != (self.gpu, self.nv) {
            return None;
        }
        let mut ml = [Offset::new(0, 0), Offset::new(1, 0)];
        let mut w = [0u32; 1829];
        w[0] = P0_V1;
        // SAFETY: fresh validated handles and versioned P0 output buffers.
        unsafe {
            for d in &mut ml {
                if (self.get)(self.gpu, d) != 0 {
                    return None;
                }
            }
            observed.nvml_mhz = Some([ml[0].value, ml[1].value]);
            if (self.states)(self.nv, w.as_mut_ptr()) != 0 {
                return None;
            }
        }
        paired(&w, ml, observed)
    }
    fn set(&self, i: usize, value: i32) -> bool {
        if i >= 2 || self.handles() != Some((self.gpu, self.nv)) {
            return false;
        }
        // SAFETY: only the owner supplies a checked single-domain P0 value.
        let accepted = unsafe { (self.set)(self.gpu, &mut Offset::new(i, value)) == 0 };
        // The calibration used this settle interval. A failed call can also
        // have changed P0, so wait before the compensating read in either case.
        std::thread::sleep(std::time::Duration::from_millis(80));
        accepted
    }
}

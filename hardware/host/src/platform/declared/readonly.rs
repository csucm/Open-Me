//! Non-stock BLD: local read-only WMI transaction. No generic mailbox fallback.
use super::super::{gpu::PanelProof, probe};
use super::{decode_mode, decode_mux, speeds, BoardValues, Demand, Family, SystemInfoSnapshot};
use openme_protocol::{DisplayTopology, PanelRead, VendorProtocol};
use std::time::{Duration, Instant};
use windows::{
    core::{imp, w, BSTR, PCWSTR, VARIANT},
    Win32::System::{
        Com::{
            CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize,
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_PKT_PRIVACY,
            RPC_C_IMP_LEVEL_IMPERSONATE,
        },
        Ole::{
            SafeArrayAccessData, SafeArrayCreateVector, SafeArrayDestroy, SafeArrayUnaccessData,
        },
        Variant::VT_UI1,
        Wmi::*,
    },
};
fn identify(board: &str, bios: &str, display: DisplayTopology) -> VendorProtocol {
    use VendorProtocol::*;
    match (
        hardware_adapter::board::family::bld_identity(board, bios),
        display,
    ) {
        (Some(Family::T140), DisplayTopology::Integrated) => T140Read,
        (Some(Family::Mrid6), DisplayTopology::Nvidia) => Mrid6Read,
        (Some(_), _) => TopologyConflict,
        _ => IdentityConflict,
    }
}
fn family(v: VendorProtocol) -> Option<Family> {
    match v {
        VendorProtocol::T140Read => Some(Family::T140),
        VendorProtocol::Mrid6Read => Some(Family::Mrid6),
        _ => None,
    }
}
fn stable(id: &SystemInfoSnapshot, proof: &PanelProof) -> bool {
    let n = probe::identity();
    n.board_model == id.board_model
        && n.system_product == id.system_product
        && n.bios_version == id.bios_version
        && n.cpu_name == id.cpu_name
        && proof.current()
}
#[derive(Clone, Copy)]
enum Key {
    Mode = 8,
    Mux = 9,
    Lock = 11,
    Fans = 13,
    White = 18,
    Temperature = 22,
}
fn frame(k: Key) -> [u8; 32] {
    let mut v = [0; 32];
    v[1] = 250;
    v[3] = k as u8;
    v
}
fn twice<T: PartialEq>(mut read: impl FnMut() -> Option<T>) -> Option<T> {
    let x = read()?;
    (read()? == x).then_some(x)
}
fn statuses(r: Family, out: &mut PanelRead, mut read: impl FnMut(Key) -> Option<[u8; 32]>) {
    out.mode = twice(|| decode_mode(r, read(Key::Mode)?[4]).map(|n| n as u8));
    if r == Family::T140 {
        out.white = twice(|| Some(read(Key::White)?[4]).filter(|v| *v <= 3));
        out.fn_lock = twice(|| match read(Key::Lock)?[4] {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        });
    } else if r == Family::Mrid6 {
        out.mux = twice(|| decode_mux(&read(Key::Mux)?));
    }
}
fn sample(r: Family, f: Demand, mut read: impl FnMut(Key) -> Option<[u8; 32]>) -> BoardValues {
    let mut v = BoardValues::default();
    if f.has(Demand::CPU_FAN | Demand::SECOND_FAN) {
        let pair = |bytes: [u8; 32]| speeds(r, &bytes).map(|v| v.filter(|n| *n <= 20000));
        if let Some((a, b)) = read(Key::Fans)
            .map(pair)
            .and_then(|a| Some((a, pair(read(Key::Fans)?))))
        {
            v.rpm = std::array::from_fn(|i| a[i].filter(|n| Some(*n) == b[i]));
        }
    }
    if f.has(Demand::CPU_TEMP) {
        v.cpu_temp =
            twice(|| Some(read(Key::Temperature)?[4] as u16).filter(|n| (1..125).contains(n)));
    }
    v
}
pub(super) fn discover(id: &SystemInfoSnapshot, out: &mut PanelRead, proof: Option<&PanelProof>) {
    let v = identify(&id.board_model, &id.bios_version, out.display);
    out.vendor = v;
    let Some(r) = family(v) else { return };
    out.vendor = VendorProtocol::TransportRejected;
    let Some(proof) = proof.cloned() else { return };
    let id = id.clone();
    let display = out.display;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let deadline = Instant::now() + Duration::from_secs(2);
    let _task = std::thread::Builder::new()
        .name("panel-identify".into())
        .spawn(move || {
            let identify = || {
                if !stable(&id, &proof) {
                    return None;
                }
                let bus = Bus::open()?;
                if Instant::now() >= deadline || !stable(&id, &proof) {
                    return None;
                }
                let mut info = PanelRead {
                    vendor: v,
                    display,
                    ..Default::default()
                };
                statuses(r, &mut info, |k| {
                    if Instant::now() < deadline {
                        bus.read(k)
                    } else {
                        None
                    }
                });
                stable(&id, &proof).then_some(info)
            };
            let _ = tx.send(identify());
        });
    if let Ok(Some(info)) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        *out = info
    }
}
#[derive(Default)]
pub(super) struct Sensors {
    bus: Option<Bus>,
    blocked: u16,
    reconnect: Option<Instant>,
}
fn sample_guarded(
    r: Family,
    f: Demand,
    blocked: &mut u16,
    mut read: impl FnMut(Key) -> (Option<[u8; 32]>, bool),
) -> BoardValues {
    sample(r, Demand(f.0 & !*blocked), |key| {
        let mask = match key {
            Key::Fans => Demand::CPU_FAN | Demand::SECOND_FAN,
            Key::Temperature => Demand::CPU_TEMP,
            _ => return None,
        };
        if *blocked & mask != 0 {
            return None;
        }
        let (value, timeout) = read(key);
        if timeout {
            *blocked |= mask;
            return None;
        }
        value
    })
}
impl Sensors {
    pub(super) fn read(
        &mut self,
        id: &SystemInfoSnapshot,
        proof: &PanelProof,
        v: VendorProtocol,
        f: Demand,
    ) -> BoardValues {
        let Some(r) = family(v) else {
            return BoardValues::default();
        };
        if !Demand(f.0 & !self.blocked).has(Demand::CPU_FAN | Demand::SECOND_FAN | Demand::CPU_TEMP)
            || self.reconnect.is_some_and(|at| Instant::now() < at)
        {
            return BoardValues::default();
        }
        if !stable(id, proof) {
            self.bus = None;
            return BoardValues::default();
        }
        if self.bus.is_none() {
            self.bus = Bus::open();
            if self.bus.is_none() || !stable(id, proof) {
                self.bus = None;
                self.reconnect = Some(Instant::now() + Duration::from_secs(30));
                return BoardValues::default();
            }
            self.reconnect = None;
        }
        let Some(bus) = self.bus.as_mut() else {
            return BoardValues::default();
        };
        bus.end = Instant::now() + Duration::from_millis(1000);
        let mut failed = false;
        let mut answered = false;
        let values = sample_guarded(r, f, &mut self.blocked, |k| {
            let at = Instant::now();
            let result = bus.read(k);
            let timeout = result.is_none() && at.elapsed() >= Duration::from_millis(190);
            failed |= result.is_none() && !timeout;
            answered |= result.is_some();
            (result, timeout)
        });
        if !stable(id, proof) {
            self.bus = None;
            return BoardValues::default();
        }
        if failed && !answered {
            self.bus = None;
            self.reconnect = Some(Instant::now() + Duration::from_secs(5));
        }
        values
    }
}
#[test]
fn r26_wmi_timeout_only_stops_failed_key() {
    let mut mask = 0;
    let mut hits = [0, 0];
    for _ in 0..3 {
        let v = sample_guarded(Family::T140, Demand(Demand::ALL), &mut mask, |k| match k {
            Key::Fans => {
                hits[0] += 1;
                (None, true)
            }
            Key::Temperature => {
                hits[1] += 1;
                let mut b = [0; 32];
                b[4] = 52;
                (Some(b), false)
            }
            _ => panic!(),
        });
        assert_eq!((v.cpu_temp, v.rpm), (Some(52), [None, None]));
    }
    assert_eq!(hits, [1, 6]);
}
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
struct Bus {
    svc: IWbemServices,
    path: BSTR,
    params: IWbemClassObject,
    input: PCWSTR,
    output: PCWSTR,
    end: Instant,
    _apt: Apartment,
}
fn binary(sig: &IWbemClassObject, names: &[PCWSTR]) -> Option<PCWSTR> {
    let mut hits = names.iter().copied().filter(|name| unsafe {
        let mut kind = 0;
        sig.Get(*name, 0, &mut VARIANT::default(), Some(&mut kind), None)
            .is_ok()
            && kind == (CIM_UINT8.0 | CIM_FLAG_ARRAY.0)
    });
    let name = hits.next()?;
    hits.next().is_none().then_some(name)
}
fn bytes(input: [u8; 32]) -> Option<VARIANT> {
    unsafe {
        let sa = SafeArrayCreateVector(VT_UI1, 0, 32);
        if sa.is_null() {
            return None;
        }
        let mut ptr = std::ptr::null_mut();
        if SafeArrayAccessData(sa, &mut ptr).is_err() {
            let _ = SafeArrayDestroy(sa);
            return None;
        }
        std::ptr::copy_nonoverlapping(input.as_ptr(), ptr.cast(), 32);
        if SafeArrayUnaccessData(sa).is_err() {
            let _ = SafeArrayDestroy(sa);
            return None;
        }
        let v = VARIANT::from_raw(imp::VARIANT {
            Anonymous: imp::VARIANT_0 {
                Anonymous: imp::VARIANT_0_0 {
                    vt: 0x2011,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: imp::VARIANT_0_0_0 { parray: sa.cast() },
                },
            },
        });
        Some(v)
    }
}
fn unpack(v: &VARIANT) -> Option<[u8; 32]> {
    unsafe {
        let raw = v.as_raw().Anonymous.Anonymous;
        if raw.vt != 0x2011 {
            return None;
        }
        let ptr = raw.Anonymous.parray;
        let a = ptr.as_ref()?;
        if a.cDims != 1
            || a.cbElements != 1
            || a.rgsabound[0].lLbound != 0
            || a.rgsabound[0].cElements != 32
        {
            return None;
        }
        let mut data = std::ptr::null_mut();
        SafeArrayAccessData(ptr.cast(), &mut data).ok()?;
        let result = data.cast::<[u8; 32]>().read_unaligned();
        SafeArrayUnaccessData(ptr.cast()).ok()?;
        Some(result)
    }
}
impl Bus {
    fn open() -> Option<Self> {
        let end = Instant::now() + Duration::from_millis(1800);
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
            let apt = Apartment;
            let locator: IWbemLocator =
                CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
            let empty = BSTR::new();
            let svc = locator
                .ConnectServer(
                    &BSTR::from(r"root\WMI"),
                    &empty,
                    &empty,
                    &empty,
                    128,
                    &empty,
                    None,
                )
                .ok()?;
            CoSetProxyBlanket(
                &svc,
                10,
                0,
                None,
                RPC_C_AUTHN_LEVEL_PKT_PRIVACY,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
            )
            .ok()?;
            let get = |name: &str| {
                let mut call = None;
                svc.GetObject(
                    &BSTR::from(name),
                    WBEM_FLAG_RETURN_IMMEDIATELY,
                    None,
                    None,
                    Some(&mut call),
                )?;
                call.ok_or_else(windows::core::Error::empty)?
                    .GetResultObject(150)
            };
            for other in [
                "OemWMIMethod",
                "PowerSwitchInterface",
                "SuRwECRegInterface",
                "AcpiTest_WMI",
                "AcpiTest_MULong",
            ] {
                match get(other) {
                    Err(e) if matches!(e.code().0,c if c==WBEM_E_NOT_FOUND.0 || c==WBEM_E_INVALID_CLASS.0) => {
                        ()
                    }
                    _ => return None,
                }
            }
            let class = get("MICommonInterface").ok()?;
            let (mut ins, mut outs) = (None, None);
            class
                .GetMethod(w!("MiInterface"), 0, &mut ins, &mut outs)
                .ok()?;
            let params = ins?;
            let input = binary(&params, &[w!("u8Input"), w!("InData"), w!("Data")])?;
            let output = binary(
                &outs?,
                &[w!("u8Output"), w!("OutData"), w!("OutBuf"), w!("Return")],
            )?;
            let rows = svc
                .ExecQuery(
                    &BSTR::from("WQL"),
                    &BSTR::from("SELECT * FROM MICommonInterface"),
                    WBEM_GENERIC_FLAG_TYPE(
                        WBEM_FLAG_FORWARD_ONLY.0 | WBEM_FLAG_RETURN_IMMEDIATELY.0,
                    ),
                    None,
                )
                .ok()?;
            let mut one = [None];
            let mut count = 0;
            if rows.Next(200, &mut one, &mut count).0 != 0 || count != 1 {
                return None;
            }
            let row = one[0].take()?;
            if rows.Next(200, &mut one, &mut count).0 != 1 || count != 0 {
                return None;
            }
            let mut value = VARIANT::default();
            row.Get(w!("__RELPATH"), 0, &mut value, None, None).ok()?;
            let path = BSTR::try_from(&value).ok()?;
            if path.as_wide().contains(&0)
                || !path
                    .to_string()
                    .to_ascii_uppercase()
                    .starts_with("MICOMMONINTERFACE.")
                || Instant::now() >= end
            {
                return None;
            }
            Some(Self {
                svc,
                path,
                params,
                input,
                output,
                end,
                _apt: apt,
            })
        }
    }
    fn read(&self, key: Key) -> Option<[u8; 32]> {
        if Instant::now() >= self.end {
            return None;
        }
        unsafe {
            let p = self.params.SpawnInstance(0).ok()?;
            let input = bytes(frame(key))?;
            p.Put(self.input, 0, &input, 0).ok()?;
            let mut call = None;
            self.svc
                .ExecMethod(
                    &self.path,
                    &BSTR::from("MiInterface"),
                    WBEM_FLAG_RETURN_IMMEDIATELY,
                    None,
                    &p,
                    None,
                    Some(&mut call),
                )
                .ok()?;
            let row = call?.GetResultObject(200).ok()?;
            let mut value = VARIANT::default();
            row.Get(self.output, 0, &mut value, None, None).ok()?;
            unpack(&value)
        }
    }
}
#[test]
fn r26_read_only_protocol_is_closed() {
    use DisplayTopology::*;
    use VendorProtocol::*;
    assert_eq!(
        identify("T140 Series-PHX", "T140_PHXR65_V25", Integrated),
        T140Read
    );
    assert_eq!(identify("MRID6-23", "MRID6_01", Nvidia), Mrid6Read);
    assert_eq!(identify("T141_PHX", "T141_02", Integrated), T140Read);
    assert_eq!(identify("T141_PHX", "T141_02", Nvidia), TopologyConflict);
    assert_eq!(identify("MRID60", "MRID6_01", Nvidia), IdentityConflict);
    assert_eq!(identify("MRID6-23", "MRID6A", Nvidia), IdentityConflict);
    for (b, v, d) in [
        ("Unknown", "T140", Integrated),
        ("T140", "T140", Nvidia),
        ("MRID6", "MRID6", Integrated),
        ("MRID6", "T140", Nvidia),
        ("MRID6 T140", "T140", Integrated),
    ] {
        assert!(family(identify(b, v, d)).is_none());
    }
    let mut out = PanelRead::default();
    let mut keys = Vec::new();
    statuses(Family::T140, &mut out, |k| {
        let msg = frame(k);
        assert_eq!(msg[1], 250);
        keys.push(msg[3]);
        let mut buf = [0; 32];
        buf[4] = if msg[3] == 18 { 9 } else { 1 };
        Some(buf)
    });
    assert_eq!(keys, [8, 8, 18, 11, 11]);
    assert_eq!(
        (out.mode, out.white, out.fn_lock, out.mux),
        (Some(1), None, Some(true), None)
    );
    let mut n = 0;
    let v = sample(Family::T140, Demand(Demand::ALL), |k| {
        n += 1;
        let mut a = [0; 32];
        a[4] = n;
        a[6] = 0;
        match k {
            Key::Fans => Some(a),
            _ => None,
        }
    });
    assert_eq!(v.rpm, [None, Some(0)]);
    assert_eq!(v.cpu_temp, None);
}

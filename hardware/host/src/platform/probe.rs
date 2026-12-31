//! Executed only by the admitted resident actor. Do not call the broad
//! inventory helper (GPU discovery), saved profile resolver or mock fallback.
use super::*;
use crate::audit::{Audit, ModeGap, Op, Status};
use hardware_adapter::{
    board::{charge_observation, rgb_supported, FactoryImage, FactoryRefresh, ModeEvidence},
    projection,
};
use openrevo_core::{driver::wmi_ec as ec, system::model_engine};
use windows::{core::HSTRING, Win32::System::Registry::*};
mod tuning;

pub(super) fn supported_laptop_gpu(name: &str) -> bool {
    tuning::generation(name).is_some()
}

fn string(path: &str, name: &str) -> String {
    let mut buf = [0u16; 512];
    let mut len = size_of_val(&buf) as u32;
    if unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(path),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    }
    .is_err()
    {
        return String::new();
    }
    String::from_utf16(&buf[..buf.iter().position(|x| *x == 0).unwrap_or(0)])
        .unwrap_or_default()
        .trim()
        .to_owned()
}
pub(super) fn identity() -> SystemInfoSnapshot {
    let bios = r"HARDWARE\DESCRIPTION\System\BIOS";
    SystemInfoSnapshot {
        board_model: string(bios, "BaseBoardProduct"),
        system_product: string(bios, "SystemProductName"),
        bios_version: string(bios, "BIOSVersion"),
        cpu_name: string(
            r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
            "ProcessorNameString",
        ),
        os_caption: string(
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            "ProductName",
        ),
    }
}
use openme_protocol::diagnostics::{ChargeCheck, ModeFlags, ProfileMatch};

// Compare complete, literal tokens. An "x" in the catalogue is not a wildcard.
// Do not use a series, a BIOS substring, or a project alone to pick a profile.
fn normalized(value: &str) -> String {
    value
        .split_ascii_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase()
}
fn resolve(
    id: &SystemInfoSnapshot,
    project: u8,
    profiles: Vec<ModelProfile>,
) -> (ProfileMatch, Option<ModelProfile>) {
    let board = normalized(&id.board_model);
    let mut result = None;
    for p in profiles
        .into_iter()
        .filter(|p| p.project_id == project && !p.is_inferred && !p.model_id.trim().is_empty())
    {
        let kind = if p.model_id.eq_ignore_ascii_case(&id.board_model)
            || p.model_id.eq_ignore_ascii_case(&id.system_product)
        {
            ProfileMatch::Exact
        } else if !board.is_empty()
            && (normalized(&p.display_name) == board || normalized(&p.model_id) == board)
        {
            ProfileMatch::BoardReference
        } else {
            continue;
        };
        if result.is_some() {
            return (ProfileMatch::Ambiguous, None);
        }
        result = Some((kind, Some(p)));
    }
    result.unwrap_or((ProfileMatch::NoMatch, None))
}
#[cfg(test)]
fn matched(
    id: &SystemInfoSnapshot,
    project: u8,
    profiles: Vec<ModelProfile>,
) -> Option<ModelProfile> {
    resolve(id, project, profiles).1
}
fn flags(e: ModeEvidence) -> ModeFlags {
    ModeFlags::from(e.0)
}
fn read<const N: usize>(keys: [u16; N]) -> Option<[u8; N]> {
    ec::wmi_batch_read_ec_checked(&keys).ok()?.try_into().ok()
}
pub(super) fn still_native(control: [u8; 4]) -> bool {
    super::declared::native(&identity())
        && read([
            ec::ADDR_PROJECT_ID,
            ec::ADDR_PLATFORM_REAL_ID,
            ec::ADDR_SUPPORT_BYTE1,
            ec::ADDR_SUPPORT_BYTE2,
        ]) == Some(control)
}
fn native_identity(expected: &SystemInfoSnapshot) -> bool {
    let current = identity();
    [
        &current.board_model,
        &current.system_product,
        &current.bios_version,
        &current.cpu_name,
    ]
    .iter()
    .all(|v| !v.trim().is_empty())
        && current.board_model == expected.board_model
        && current.system_product == expected.system_product
        && current.cpu_name == expected.cpu_name
        && current.bios_version == expected.bios_version
        && matches!(
            hardware_adapter::board::family::family(&current),
            ChargeRoute::Pending | ChargeRoute::LegacyBlocked
        )
        && super::declared::native(&current)
}
fn startup_mode(e: ModeEvidence, standard: bool) -> InitialMode {
    if let Some(m) = e.startup(standard) {
        return InitialMode::Observed(m);
    }
    let [oem, clamp, index, ramp, _, _, custom, ..] = e.0;
    InitialMode::Restricted(ModeGap::ConflictingFlags {
        latched: oem & 1 != 0,
        custom: custom != 0xff && custom & 1 != 0,
        ramp: ramp & 128 != 0,
        index: index & 0x1e,
        clamp: clamp & 0xb0,
    })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InitialMode {
    Observed(usize),
    Restricted(ModeGap),
}
impl InitialMode {
    fn project(self, refresh: u16) -> Snapshot {
        let mut s = base(
            match self {
                Self::Observed(n) => n,
                Self::Restricted(_) => openme_model::MODE_UNKNOWN,
            },
            refresh,
        );
        s.mode_pending = !matches!(self, Self::Observed(_));
        s
    }
}
// Only an absent full read on the legacy path permits the short read.
// Uncertainty removes mode authority, never the independent display session.
fn initial_mode_decision(
    image: Option<ModeEvidence>,
    standard: bool,
    native: impl FnOnce() -> bool,
    legacy: impl FnOnce() -> Option<[u8; 2]>,
) -> Checked<InitialMode> {
    if !native() {
        return Err("EC identity changed during mode detection");
    }
    let decision = match image {
        Some(e) => startup_mode(e, standard),
        None if standard => InitialMode::Restricted(ModeGap::Incomplete),
        None => match legacy() {
            None => InitialMode::Restricted(ModeGap::LegacyUnreadable),
            Some(raw) => mode(raw)
                .map(InitialMode::Observed)
                .unwrap_or(InitialMode::Restricted(ModeGap::LegacyConflict)),
        },
    };
    Ok(decision)
}
fn mode([bits, silent]: [u8; 2]) -> Checked<usize> {
    match (bits & 0x1e, silent) {
        (0, 1) => Ok(0),
        (0, 0) => Ok(1),
        (16, 0) => Ok(2),
        _ => Err("unrecognized EC mode"),
    }
}
fn fan_topology(second: Option<u16>, single_verified: bool) -> FanTopology {
    match second {
        Some(1..=20000) => FanTopology::Dual,
        Some(0) if single_verified => FanTopology::Single,
        _ => FanTopology::Unknown,
    }
}
fn fan_tables(m: Option<&ModelProfile>) -> Option<[FanTableData; 3]> {
    let tables = m.filter(|p| !p.is_inferred)?.fan_tables.as_ref()?;
    let result = [
        tables.office.clone()?,
        tables.balanced.clone()?,
        tables.turbo.clone()?,
    ];
    result.iter().all(tuning::trusted).then_some(result)
}
fn thermal(cpu: &str, tcc: Option<u8>) -> Option<Thermal> {
    let f = tcc? & 127;
    let cpu = cpu.to_ascii_uppercase();
    if cpu.contains("AMD") && cpu.contains("INTEL") {
        return None;
    }
    if cpu.split_whitespace().any(|v| v == "AMD") && (60..=105).contains(&f) {
        return Some(Thermal::Literal);
    }
    // Use only EC offset families with an established 105 °C reference.
    // A published maximum operating temperature alone is not an EC contract.
    // No global TjMax helper: it also consults old per-user overrides.
    let intel = cpu
        .split_whitespace()
        .any(|v| matches!(v, "INTEL" | "INTEL(R)"));
    if intel
        && cpu.split_whitespace().any(|v| v == "ULTRA")
        && (1..=30).contains(&f)
        && cpu.split_whitespace().any(|s| {
            matches!(
                s,
                "285HX" | "265HX" | "245HX" | "185H" | "165H" | "155H" | "135H" | "125H"
            )
        })
    {
        return Some(Thermal::Offset(105));
    }
    if intel && !cpu.contains("ULTRA") && (1..=30).contains(&f) {
        let words: Vec<_> = cpu.split_whitespace().collect();
        if words.windows(3).any(|w| {
            matches!(w[0], "CORE" | "CORE(TM)")
                && matches!(w[1], "3" | "5" | "7")
                && matches!(
                    w[2],
                    "100U" | "120U" | "150U" | "210H" | "220H" | "240H" | "250H" | "270H"
                )
        }) {
            return Some(Thermal::Offset(100));
        }
    }
    // Match complete mobile CPU tokens, never desktop names or a partial
    // marketing string. Unknown encodings disable TCC independently of PL.
    if intel
        && !cpu.contains("ULTRA")
        && !cpu.contains("AMD")
        && (1..=30).contains(&f)
        && cpu.split_whitespace().any(|word| {
            let Some((tier, sku)) = word.split_once('-') else {
                return false;
            };
            let Some(number) = ["HX", "HK", "H", "P", "U"]
                .iter()
                .find_map(|suffix| sku.strip_suffix(suffix))
            else {
                return false;
            };
            matches!(tier, "I3" | "I5" | "I7" | "I9")
                && number.len() == 5
                && number.bytes().all(|b| b.is_ascii_digit())
                && matches!(&number[..2], "12" | "13" | "14")
        })
    {
        return Some(Thermal::Offset(100));
    }
    None
}
// Catalogue names are only report hints. Recoverable factory data must be
// identified by the controller, not the chassis label or a marketing alias.
fn capture_limits() -> Option<[u8; 9]> {
    read([
        ec::ADDR_OFFICE_PL1,
        ec::ADDR_OFFICE_PL2,
        ec::ADDR_OFFICE_PL4,
        ec::ADDR_BALANCE_PL1,
        ec::ADDR_BALANCE_PL2,
        ec::ADDR_BALANCE_PL4,
        ec::ADDR_TURBO_PL1,
        ec::ADDR_TURBO_PL2,
        ec::ADDR_TURBO_PL4,
    ])
}
fn read_fan_table() -> Option<[u8; 96]> {
    read(std::array::from_fn(|i| 3840 + i as u16))
}
fn capture_factory() -> Option<(ModeEvidence, FactoryImage)> {
    let first = ModeEvidence(read(ModeEvidence::KEYS)?);
    let limits = capture_limits()?;
    let table = read_fan_table()?;
    let mode = ModeEvidence(read(ModeEvidence::KEYS)?);
    Some((
        first,
        FactoryImage {
            mode,
            limits,
            table,
        },
    ))
}
fn stable_factory(
    mut take: impl FnMut() -> Option<(ModeEvidence, FactoryImage)>,
    mut valid: impl FnMut() -> bool,
    previous: Option<ModeEvidence>,
) -> Option<FactoryImage> {
    let (start, image) = take()?;
    if previous.is_some_and(|old| !start.follows(old)) || !image.mode.follows(start) || !valid() {
        return None;
    }
    let (next, latest) = take()?;
    (next.follows(image.mode) && latest.mode.follows(next) && latest.follows(&image) && valid())
        .then_some(latest)
}
mod factory;
use factory::{capture, refresh_factory, remember_curve};
fn stopped_size(
    second: Option<u16>,
    id: &SystemInfoSnapshot,
    control: [u8; 4],
    stable: impl FnOnce() -> bool,
    measure: impl FnOnce() -> Option<usize>,
) -> Option<usize> {
    (second == Some(0)
        && hardware_adapter::board::family::modern_controller(id, control)
        && stable())
    .then(measure)
    .flatten()
}
fn stopped_topology(image: Option<&FactoryImage>) -> FanTopology {
    if image.is_some_and(|i| {
        tuning::shape(&i.table) && i.mode.0[8] == 4 && i.mode.table_index().is_some()
    }) {
        FanTopology::Dual
    } else {
        FanTopology::Unknown
    }
}
use openme_protocol::diagnostics::KeyboardBus;
fn classify_bus(ids: &[u16]) -> KeyboardBus {
    use KeyboardBus::*;
    let Some(end) = ids.windows(2).position(|pair| pair == [0, 0]) else {
        return Unknown;
    };
    if end == 0 || ids[end..].iter().any(|&c| c != 0) {
        return Unknown;
    }
    let mut bus = NoIte;
    for id in ids[..end].split(|&c| c == 0) {
        let Ok(s) = String::from_utf16(id) else {
            return Unknown;
        };
        let s = s.to_ascii_uppercase();
        if s.trim().is_empty() {
            return Unknown;
        }
        if s.contains("VID_048D") {
            if s.contains("PID_600B") {
                bus = PerKey;
            } else if s.contains("PID_CE00") && bus != PerKey {
                bus = FourZone;
            }
        }
    }
    bus
}
#[cfg(test)]
fn excludes_ite(ids: &[u16]) -> bool {
    classify_bus(ids) == KeyboardBus::NoIte
}
pub(super) fn no_ite() -> bool {
    keyboard_bus() == KeyboardBus::NoIte
}
// Present PnP IDs only. Do not open keyboards or start a lighting controller.
fn keyboard_bus() -> KeyboardBus {
    #[link(name = "cfgmgr32")]
    extern "system" {
        fn CM_Get_Device_ID_List_SizeW(len: *mut u32, filter: *const u16, flags: u32) -> u32;
        fn CM_Get_Device_ID_ListW(filter: *const u16, buf: *mut u16, len: u32, flags: u32) -> u32;
    }
    const PRESENT: u32 = 0x100;
    let mut n = 0;
    let filter = std::ptr::null();
    unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut n, filter, PRESENT) != 0
            || !(2..=1_048_576).contains(&n)
        {
            return KeyboardBus::Unknown;
        }
        let mut buf = vec![0u16; n as usize];
        if CM_Get_Device_ID_ListW(filter, buf.as_mut_ptr(), n, PRESENT) != 0 {
            return KeyboardBus::Unknown;
        }
        classify_bus(&buf)
    }
}
fn keyboard(
    base: &mut Snapshot,
    identity: &SystemInfoSnapshot,
    control: [u8; 4],
    absent: impl FnOnce() -> bool,
    read_rgb: impl FnOnce() -> Option<[u8; 6]>,
) -> bool {
    use hardware_adapter::control::rgb::Image;
    if !rgb_supported(identity, control) || !absent() {
        return false;
    }
    let Some(rgb) = read_rgb().and_then(Image::decode) else {
        return false;
    };
    rgb.project(base);
    true
}
fn graphics() -> Option<hardware_adapter::control::Graphics> {
    if !openme_ipc::discrete_awake() {
        return None;
    }
    let c = openrevo_readonly::gpu_capabilities::Capabilities::probe();
    if !c.supported || tuning::generation(&c.name).is_none() {
        return None;
    }
    Some(hardware_adapter::control::Graphics {
        floor: c.floor_watts.try_into().ok()?,
        base: c.base_max_watts.try_into().ok()?,
        db: c.boost_max_watts.try_into().ok()?,
    })
}
fn base(mode: usize, refresh: u16) -> Snapshot {
    // Only preference defaults. No simulated readings. Physical facts are
    // installed by projection::project before this can leave the actor.
    let mut toggles = [false; 9];
    toggles[5] = true;
    Snapshot {
        startup_access: Default::default(),
        startup_clock_warning: false,
        switching: Default::default(),
        custom: Default::default(),
        hardware: openme_protocol::HardwareControl::Active,
        declarative: false,
        panel_route: None,
        panel_read: Default::default(),
        windows_camera: Default::default(),
        panel_mux: Default::default(),
        native_modes: false,
        custom_slot: false,
        mode_pending: false,
        linked_fans_only: false,
        turbo_submode: Default::default(),
        custom_targets: Default::default(),
        power: openme_protocol::PowerSnapshot::system(vec![], String::new(), false),
        options: Default::default(),
        maintenance: None,
        mini: project_layout(None),
        lighting: Default::default(),
        fans: FanTopology::Unknown,
        book: TuneBook::for_profile(2),
        icc_status: Default::default(),
        color_status: Default::default(),
        profile: 0,
        revision: Revision(1),
        mode,
        prefs: Default::default(),
        gpu: 0,
        brightness: -1,
        light: 0,
        rainbow: false,
        color: 0,
        percent: None,
        charge: ChargeState::for_route(ChargeRoute::Unsupported),
        refresh,
        rates: vec![],
        display: PANEL.into(),
        trial: None,
        last_trial: None,
        low: false,
        toggle_caps: [false; 9],
        toggles,
        name: "自定义".into(),
        named_mode: 3,
        tiles: Default::default(),
        plugins: Default::default(),
        active_theme: None,
    }
}
fn limits(ec: Option<[u8; 3]>) -> Limits {
    let mut limits = Limits::default();
    limits.turbo = ec.and_then(
        |raw| match openme_model::baseline::LimitsSample::factory(raw) {
            openme_model::baseline::LimitsSample::Observed(safe) => Some(safe),
            _ => None,
        },
    );
    limits.ceilings = limits.turbo.map(|v| {
        let mut book = TuneBook::default();
        book.turbo = Some(v);
        std::array::from_fn(|i| book.ceiling_range(i).expect("three channels").0)
    });
    limits
}
// A failed native probe must keep its original error. Only a positive
// declaration selects the panel-only backend, before touching native I/O.
pub(super) fn native_if_unmatched<T>(
    matched: bool,
    native: impl FnOnce() -> Checked<T>,
) -> Checked<Option<T>> {
    if matched {
        Ok(None)
    } else {
        native().map(Some)
    }
}
// Legacy re-entry cannot promote a device into a factory controller. The
// complete 11B read is preferred. Use the original two-register fallback only
// when it is absent. Optional diagnostic reads never gate this handoff.
fn observe_legacy(p: &Platform) -> Checked<hardware_adapter::board::LegacyObservation> {
    let stable = || {
        let now = identity();
        now.board_model == p.identity.board_model
            && now.system_product == p.identity.system_product
            && now.bios_version == p.identity.bios_version
            && now.cpu_name == p.identity.cpu_name
            && still_native(p.control)
    };
    if p.refresh_factory.is_some() || !stable() {
        return Err("设备身份或控制字已变化");
    }
    let raw = read(ModeEvidence::KEYS).map(ModeEvidence);
    let short = if raw.is_none() {
        read([ec::ADDR_MODE_INDEX, ec::ADDR_TURBO_TRIGGER_1115])
    } else {
        None
    };
    let decision = initial_mode_decision(raw, false, stable, || short)?;
    let mode = match decision {
        InitialMode::Observed(n) => n,
        InitialMode::Restricted(ModeGap::LegacyUnreadable) => return Err("性能档无法读取"),
        _ => openme_model::MODE_UNKNOWN,
    };
    let limits = capture_limits();
    let conflict_table = if raw.is_some() && mode == openme_model::MODE_UNKNOWN {
        read_fan_table()
    } else {
        None
    };
    if read(ModeEvidence::KEYS).map(ModeEvidence) != raw
        || (raw.is_none() && read([ec::ADDR_MODE_INDEX, ec::ADDR_TURBO_TRIGGER_1115]) != short)
        || !stable()
    {
        return Err("设备状态已变化，接管未确认");
    }
    Ok(hardware_adapter::board::LegacyObservation {
        raw,
        short,
        mode,
        limits,
        conflict_table,
    })
}

pub(super) fn basic_panel() -> Snapshot {
    let mut s = base(openme_model::MODE_UNKNOWN, 0);
    s.mode_pending = true;
    s
}
pub(super) fn collect(
    slot: lcd::Shared,
    gpu: gpu::Shared,
    switches: Box<dyn hardware_adapter::board::Switches>,
    audit: &mut Audit,
    store: &Store,
    root: PathBuf,
    stage: &mut Stage,
) -> Checked<(Snapshot, Platform, Facts)> {
    use hal::{HardwareDriver, MechrevoHardwareHAL};
    static HAL: hal::MechrevoHALImpl = hal::MechrevoHALImpl;
    *stage = Stage::Hal;
    if !HAL.probe() {
        return Err("native EC contract unavailable");
    }
    *stage = Stage::Identity;
    let identity = identity();
    let control = read([
        ec::ADDR_PROJECT_ID,
        ec::ADDR_PLATFORM_REAL_ID,
        ec::ADDR_SUPPORT_BYTE1,
        ec::ADDR_SUPPORT_BYTE2,
    ])
    .ok_or("missing platform identity")?;
    if !hardware_adapter::board::family::valid_control(control) {
        *stage = Stage::Unsupported;
        return Err("unsupported EC platform");
    }
    let turbo_tcc = ec::wmi_read_ec(ec::ADDR_TURBO_TCC);
    let thermal = thermal(&identity.cpu_name, turbo_tcc);
    let rpm = HAL.read_fan_rpm().ok();
    let second = rpm.map(|r| r.1);
    let stable = || native_identity(&identity) && still_native(control);
    let profiles = model_engine::get_builtin_profiles();
    let preflight_size = stopped_size(second, &identity, control, stable, gpu::modern_size);
    let preflight = preflight_size
        .filter(|n| *n >= 80)
        .and_then(|size| stable_factory(capture_factory, stable, None).map(|i| (size, i)));
    let fans = if second == Some(0) {
        let image = preflight.as_ref().map(|v| &v.1);
        stopped_topology(image)
    } else {
        fan_topology(second, false)
    };
    *stage = Stage::Gpu;
    let mut charge_nvram = None;
    let mut startup_gpu = None;
    let (selected, running, bytes, caps) = match gpu.borrow_mut().initial(
        &identity,
        control,
        fans,
        store,
        &mut charge_nvram,
        &mut startup_gpu,
    ) {
        Some(v) => v,
        None => (None, None, 0, GpuSwitch::default()),
    };
    if preflight_size.is_some_and(|n| charge_nvram.is_some_and(|new| n != new)) {
        return Err("firmware changed during topology check");
    }
    if preflight_size.is_some_and(|n| n < 80) {
        charge_nvram = preflight_size;
    }
    let device_key = gpu.borrow().device_key()?;
    let pair = read([ec::ADDR_BATTERY_LIMIT_UP, ec::ADDR_BATTERY_PROTECTION_MODE]);
    let down = read([ec::ADDR_BATTERY_LIMIT_DOWN]);
    // A partial diagnostic read must never become a synthetic transaction.
    let mut startup_charge =
        openme_protocol::diagnostics::ChargeBytes::from_read(pair, down.map(|[v]| v));
    if pair.is_none() && stable() {
        startup_charge.upper_raw = read([ec::ADDR_BATTERY_LIMIT_UP]).map(|[v]| v);
        startup_charge.mode = read([ec::ADDR_BATTERY_PROTECTION_MODE]).map(|[v]| v);
    }
    let raw = pair.map(|[up, mode]| hardware_adapter::board::Thresholds {
        up,
        down: down.map(|[v]| v),
        mode,
    });
    let support6_raw = read([0x078e]).map(|[v]| v);
    let support6 = support6_raw.filter(|v| *v != 255);
    let route = hardware_adapter::board::family::classify(
        &identity,
        control,
        charge_nvram,
        native_identity(&identity) && still_native(control),
    );
    // A pending threshold may never reach a transaction. Preserve the
    // independent gate bytes at startup even if one address is unreadable.
    let startup_gate = (route == ChargeRoute::Confirmed && stable())
        .then(|| openme_protocol::diagnostics::GateBytes {
            slot: read([0x0770]).map(|[v]| v),
            gate: read([0x0742]).map(|[v]| v),
            storage: read([0x087f]).map(|[v]| v),
            power: read([0x07cc]).map(|[v]| v),
        })
        .filter(|_| stable());
    let (battery_cap, percent, admission) = charge_observation(
        control,
        charge_nvram.unwrap_or_default(),
        route == ChargeRoute::Confirmed,
        raw,
        support6_raw,
    );
    let battery_cap = if route == ChargeRoute::Confirmed {
        battery_cap
    } else {
        route
    };
    let gpu_busy = gpu.clone();
    let unlock = gpu.clone();
    let tuning_gpu = gpu.clone();
    let refresh_gpu = gpu.clone();
    *stage = Stage::Display;
    let (rates, initial) = rates::initial();
    *stage = Stage::Identity;
    let eligible = charge_nvram
        .is_some_and(|n| hardware_adapter::board::family::accepts_presets(&identity, control, n))
        && stable();
    let initial_mode = read(ModeEvidence::KEYS).map(ModeEvidence);
    let mut turbo = hardware_adapter::board::turbo::Channel::new(
        Box::new(super::turbo_submode::Worker::default()),
        audit.turbo.clone(),
    );
    turbo.probe(eligible && stable());
    // The preflight image predates GPU/display discovery and never grants writes.
    let image = eligible
        .then(|| stable_factory(capture_factory, stable, initial_mode))
        .flatten()
        .filter(|i| initial_mode.is_some_and(|m| i.mode.follows(m)) && stable());
    let consistent = preflight.is_none_or(|(_, old)| {
        initial_mode.is_some_and(|m| m.follows(old.mode))
            && image.is_some_and(|new| new.follows(&old))
    });
    let initial_mode = image.map(|i| i.mode).or(initial_mode);
    let live_limits = if let Some(i) = image.filter(|i| consistent && !turbo.isolate(i)) {
        factory::record_report(store, &device_key, control, i, &audit.factory);
        Some(i.limits)
    } else if stable() {
        // A missing or unstable fan image must not hide a separate, stable
        // power observation, nor count a partially read curve.
        let actual =
            capture_limits().filter(|v| stable() && capture_limits() == Some(*v) && stable());
        audit.factory.replace(
            actual.and_then(|raw| store.factory_report(&device_key, control, raw, None, None)),
        );
        actual
    } else {
        None
    };
    let admitted = image.as_ref().filter(|_| {
        turbo.firmware_bank()
            && consistent
            && fans == FanTopology::Dual
            && charge_nvram.is_some_and(|n| n >= 80)
    });
    let firmware_fans = admitted.is_some_and(|i| {
        hardware_adapter::board::firmware_image(
            i,
            || store.pin_firmware(&device_key, control, i.limits).is_some(),
            || {
                store.confirmed_software_table(
                    &device_key,
                    control,
                    &factory::table_digest(&i.table),
                )
            },
        )
    });
    if let Some(i) = admitted.filter(|i| {
        turbo.common_bank()
            && super::declared::independent_fans(&identity)
            && !firmware_fans
            && !store.software_table(&device_key, control, &factory::table_digest(&i.table))
    }) {
        let _ = store.save_native_table(&device_key, control, i);
    }
    if eligible && !stable() {
        return Err("platform changed during factory observation");
    }
    let decision = initial_mode_decision(
        initial_mode,
        eligible,
        || still_native(control),
        || read([ec::ADDR_MODE_INDEX, ec::ADDR_TURBO_TRIGGER_1115]),
    )?;
    if let InitialMode::Restricted(cause) = decision {
        audit.record(
            Op::ModeUnknown {
                standard: eligible,
                cause,
            },
            Status::ReadOnly,
        );
    }
    *stage = Stage::Display;
    let mut base = decision.project(initial.hz);
    base.rates = initial.rates;
    let descriptor = initial.display;
    base.native_modes = eligible;
    base.custom_slot = eligible && initial_mode.is_some_and(ModeEvidence::custom_slot);
    base.linked_fans_only = !super::declared::independent_fans(&identity);
    base.charge = ChargeState {
        phase: ChargeState::initial_phase(admission),
        route: battery_cap,
        support6_bit3: support6.map(|v| (v & 8 != 0).into()).unwrap_or_default(),
        nvram_modern: charge_nvram.map(|n| (n >= 80).into()).unwrap_or_default(),
        reached: raw
            .filter(|_| percent.is_some())
            .map(|v| (v.up & 128 != 0).into())
            .unwrap_or_default(),
        ..Default::default()
    };
    // Capability and current mode are independent. Assembly restricts any
    // unresolved session before exposing the board to authenticated commands.
    base.display = descriptor;
    base.brightness = slot.borrow_mut().initial()?;
    let busy = slot.clone();
    let bus = keyboard_bus();
    // Even an exact name is diagnostic only. Never pass it to a write path.
    let (hint, reference) = resolve(&identity, control[0], profiles);
    let profile_match = hint;
    let named = reference.as_ref();
    audit.machine = super::machine(&identity, named.map(|p| p.model_id.as_str()));
    use openme_protocol::diagnostics::{CapabilitiesReport, Eligibility as E};
    let capabilities = CapabilitiesReport {
        preset_mode: if !eligible {
            E::Identity
        } else if base.mode_unknown() {
            E::Conflict
        } else {
            E::Eligible
        },
        cpu_power: if !eligible {
            E::Identity
        } else if live_limits.is_none() {
            E::Missing
        } else if base.mode_unknown() {
            E::Conflict
        } else {
            E::NotObserved
        },
        cpu_thermal: if thermal.is_none() {
            E::Encoding
        } else {
            E::NotObserved
        },
        fan_curve: if !eligible {
            E::Identity
        } else if fans != FanTopology::Dual {
            E::FanTopology
        } else if base.linked_fans_only {
            E::LinkedFans
        } else {
            E::NotObserved
        },
        gpu_power: if running.is_none()
            || running == Some(hardware_adapter::commands::Route::Integrated)
        {
            E::Route
        } else {
            E::NotObserved
        },
        gpu_switch: startup_gpu.map_or(E::Missing, |g| g.cold),
        battery_charge: admission.eligibility(),
    };
    audit
        .native
        .replace(openme_protocol::diagnostics::NativeReport {
            capabilities,
            startup_mode: initial_mode.map(|v| v.0),
            startup_rpm: rpm.map(|(a, b)| [a, b]),
            turbo_tcc,
            startup_gpu,
            startup_gate,
            startup_charge,
            startup_admission: Some(admission),
            support6: support6_raw,
            nvram_bytes: charge_nvram.and_then(|n| n.try_into().ok()),
            ..Default::default()
        });
    if let Some(v) = image.filter(|_| consistent) {
        let software = store.software_table(&device_key, control, &factory::table_digest(&v.table));
        v.report_sample(&mut audit.native.borrow_mut(), turbo.isolate(&v), software);
    }
    audit.machine.profile_match = profile_match;
    audit.machine.reference_tables = fan_tables(named).is_some();
    audit.machine.thermal_encoding_known = thermal.is_some();
    audit.machine.startup_retry = false;
    audit.machine.startup_charge = Some(match (route, battery_cap, raw) {
        (ChargeRoute::LegacyBlocked, _, _) => ChargeCheck::Legacy,
        (_, ChargeRoute::Confirmed, _) if admission.manual_only() => ChargeCheck::ManualOnly,
        (_, ChargeRoute::Confirmed, _) => ChargeCheck::Confirmed,
        _ if charge_nvram.is_none() => ChargeCheck::MissingNvram,
        (r, _, _) if r != ChargeRoute::Confirmed => ChargeCheck::IdentityOrController,
        _ => hardware_adapter::board::missing_charge_reason(raw),
    });
    audit.machine.keyboard_bus = Some(bus);
    audit.machine.ec_features = Some(control);
    if let InitialMode::Restricted(cause) = decision {
        audit.machine.startup_flags = initial_mode.map(flags);
        if let (ModeGap::ConflictingFlags { .. }, Some(raw)) = (cause, initial_mode) {
            use openme_protocol::diagnostics::{ModeOrigin, UnrecognizedMode};
            // Keep this separate from eligibility and from the 0-RPM preflight.
            // A failed limits read must not suppress a stable diagnostic pair.
            let observation = if let Some(i) = image {
                UnrecognizedMode::capture(
                    ModeOrigin::Startup,
                    raw.0,
                    Some(i.mode.0),
                    Some(&i.table),
                )
            } else {
                factory::conflict_observation(
                    raw,
                    || read(ModeEvidence::KEYS),
                    read_fan_table,
                    stable,
                )
            };
            audit.unrecognized.replace(Some(observation));
        }
        use openme_protocol::diagnostics::ModeGap as Gap;
        audit.machine.startup_mode_gap = Some(match cause {
            ModeGap::Incomplete => Gap::Incomplete,
            ModeGap::LegacyUnreadable => Gap::LegacyUnreadable,
            ModeGap::LegacyConflict => Gap::LegacyConflict,
            ModeGap::ConflictingFlags { .. } => Gap::ConflictingFlags,
        });
    }
    match bus {
        KeyboardBus::FourZone => audit.record(Op::KeyboardIteFourZone, Status::ReadOnly),
        KeyboardBus::PerKey => audit.record(Op::KeyboardItePerKey, Status::ReadOnly),
        KeyboardBus::Unknown => audit.record(Op::KeyboardBusUnknown, Status::Unknown),
        KeyboardBus::NoIte => {}
    }
    let single_zone = keyboard(
        &mut base,
        &identity,
        control,
        || eligible && bus == KeyboardBus::NoIte && native_identity(&identity),
        || {
            let raw = read(hardware_adapter::control::rgb::KEYS)?;
            still_native(control).then_some(raw)
        },
    );
    if eligible && bus == KeyboardBus::NoIte && control[3] & 4 == 0 {
        if let Some([raw]) = read([ec::ADDR_BACKLIGHT_WHITE]).filter(|_| still_native(control)) {
            hardware_adapter::control::rgb::project_white(&mut base, raw);
        }
    }
    let lights = (single_zone || base.lighting.white()).then_some(base.lighting);
    let limits = limits(
        live_limits
            .filter(|_| eligible && base.custom_slot && !base.mode_unknown())
            .map(|v| [v[6], v[7], v[8]]),
    );
    let facts = Facts {
        battery: battery_cap,
        charge: percent,
        fans: Some(fans),
        panel_only: caps.status == openme_protocol::GpuStatus::PanelOnly,
        selected,
        running,
        lights,
        hot_paths: running.map(|_| caps.paths),
        writable: caps.writable,
        igpu_lock: caps.igpu_lock,
        soft_hot: caps.soft_hot,
        limits,
    };
    let lcd_read = slot.clone();
    let gpu_trace = audit.native.clone();
    let platform = Platform {
        firmware_fans,
        dual_fans: fans == FanTopology::Dual,
        independent_fans: super::declared::independent_fans(&identity),
        turbo,
        diagnostic: audit.factory.clone(),
        unrecognized: audit.unrecognized.clone(),
        table_digest: factory::table_digest,
        refresh_gpu_fans: Box::new(move |store, fans| {
            refresh_gpu.borrow_mut().refresh_fans(store, fans)
        }),
        refresh_factory: if eligible {
            Some(refresh_factory)
        } else {
            None
        },
        observe_legacy,
        capture,
        remember_curve,
        observe_brightness: Box::new(move || lcd_read.borrow_mut().initial()),
        startup: None,
        read_tuning: tuning::reader(
            control,
            charge_nvram,
            live_limits,
            identity.cpu_name.clone(),
            audit.native.clone(),
        ),
        switches,
        initial_mode: initial_mode
            .filter(|_| eligible && (!base.mode_pending || base.mode_unknown())),
        trace: audit.native.clone(),
        current_mode: || read(ModeEvidence::KEYS).map(ModeEvidence),
        hal: &HAL,
        device_key,
        nvram_bytes: bytes,
        charge_nvram,
        // Never escalate a legacy or unverified controller on a later switch read.
        native_identity: if eligible { native_identity } else { |_| false },
        identity,
        control,

        device_state: openme_ipc::discrete_state,
        clock_report: audit.clock_recorder(),
        wake_clocks: || {
            // Reuse the foreground tuning probe, without caching a write grant.
            let _ = openrevo_readonly::gpu_capabilities::Capabilities::probe();
        },
        open_clocks: super::clocks::open,
        native_modes: eligible && !base.mode_unknown(),
        single_zone,
        no_ite,
        route: running,
        selected,
        current_route: gpu::current,
        tuning_route: Box::new(move || tuning_gpu.borrow().tuning_route()),
        unlock: Box::new(move |store, current, enable| {
            unlock.borrow_mut().set_unlock(store, current, enable)
        }),
        read_gpu: Box::new(move |store, cmd| {
            let mut gpu = gpu.borrow_mut();
            let result = gpu.take(store, cmd);
            if matches!(cmd, openme_protocol::Command::ReadGpu) {
                let mut t = gpu_trace.borrow_mut();
                t.last_gpu = gpu.last_probe.lock().ok().and_then(|v| *v);
                t.capabilities.gpu_switch = t.last_gpu.map_or(E::Missing, |v| v.cold);
            }
            result
        }),
        awake: openme_ipc::discrete_awake,
        graphics,
        tgp: limits.tgp,
        overlay: (overlay::current, overlay::set),
        brightness: Box::new(move |level| slot.borrow_mut().take(level)),
        rates,
        display_busy: Box::new(move || busy.borrow().busy() || gpu_busy.borrow().busy()),
        ac_online: online,
        battery_percent: Some(battery),
        thermal,
        icc: Box::new(icc::Controller::new(root)),
        color: Box::new(color::ColorEngine::default()),
    };
    *stage = Stage::Projection;
    base = projection::project(&base, facts)?;
    base.active_theme = store.persisted_active_theme();
    Ok((base, platform, facts))
}
#[cfg(test)]
mod tests {
    use super::*;
    use hardware_adapter::commands::Route;
    #[test]
    fn q63_declaration_excludes_native_even_when_native_would_fail() {
        assert_eq!(
            native_if_unmatched::<()>(true, || panic!("native EC probed")),
            Ok(None)
        );
        assert_eq!(native_if_unmatched(false, || Ok(42)), Ok(Some(42)));
        assert_eq!(
            native_if_unmatched::<()>(false, || Err("missing identity")),
            Err("missing identity")
        );
        let mut base = basic_panel();
        base.declarative = true;
        base.hardware = openme_protocol::HardwareControl::Unavailable;
        let s = projection::project(&base, Facts::default()).unwrap();
        assert!(s.valid() && s.mode_unknown() && s.mode_pending);
        assert_eq!(s.brightness, -1);
        assert_eq!(s.refresh, 0);
    }
    #[test]
    fn r26_unique_display_identity() {
        let mut id = gm();
        id.board_model = "YAOSHI Series-XxPTL5xx".into();
        id.system_product = "YAOSHI Series".into();
        let m = matched(&id, 26, model_engine::get_builtin_profiles()).expect("unique full board");
        assert_eq!(m.model_id, "XxPTL");
        assert!(m.factory_specs.is_none());
        assert!(fan_tables(Some(&m)).is_some());
        let profiles = || model_engine::get_builtin_profiles();
        assert_eq!(resolve(&id, 26, profiles()).0, ProfileMatch::BoardReference);
        assert!(matched(&id, 25, profiles()).is_none());
        assert_eq!(
            resolve(&id, 26, vec![m.clone(), m.clone()]).0,
            ProfileMatch::Ambiguous
        );
        id.board_model = "  yaoshi   SERIES-XxPTL5xx  ".into();
        assert_eq!(resolve(&id, 26, profiles()).0, ProfileMatch::BoardReference);
        for board in [
            "YAOSHI",
            "YAOSHI Series",
            "YAOSHI Series-XxPTL5xx-extra",
            "YAOSHI Series-X1PTL512",
        ] {
            id.board_model = board.into();
            assert!(matched(&id, 26, profiles()).is_none());
        }
    }
    fn gm() -> SystemInfoSnapshot {
        SystemInfoSnapshot {
            board_model: "gm6iq0c".into(),
            system_product: "JiguangX Series GM6IQ0C".into(),
            bios_version: "N.1.04MRO11".into(),
            cpu_name: "Intel(R) Core(TM) i7-14650HX".into(),
            os_caption: String::new(),
        }
    }
    #[test]
    fn r33_chain_zero_rpm_measures_after_identity_before_grant() {
        let id = gm();
        let c = [26, 7, 161, 148];
        for n in [79, 80, 180] {
            let size = stopped_size(Some(0), &id, c, || true, || Some(n)).unwrap();
            assert_eq!(
                hardware_adapter::board::family::accepts_presets(&id, c, size),
                n >= 80
            );
        }
        assert_eq!(stopped_size(Some(0), &id, c, || false, || panic!()), None);
        assert_eq!(
            stopped_size(Some(1), &id, c, || panic!(), || panic!()),
            None
        );
        assert_eq!(
            stopped_size(Some(0), &id, [0; 4], || panic!(), || panic!()),
            None
        );
    }
    #[test]
    fn v71_startup_decodes_clamp_independently_of_catalogue() {
        for (raw, n, slot) in [
            ([1, 16, 0, 0, 0, 0, 255, 32, 4, 0, 136], 2, false),
            ([1, 0, 0, 0, 0, 0, 65, 0, 4, 0, 8], 1, true),
            ([129, 16, 16, 131, 0, 0, 64, 0, 0, 0, 40], 2, true),
        ] {
            let image = ModeEvidence(raw);
            assert_eq!(startup_mode(image, true), InitialMode::Observed(n));
            assert_eq!(image.custom_slot(), slot);
        }
        assert_eq!(
            initial_mode_decision(None, true, || true, || panic!()).unwrap(),
            InitialMode::Restricted(ModeGap::Incomplete)
        );
        assert!(initial_mode_decision(None, true, || false, || panic!()).is_err());
        assert_eq!(stopped_topology(None), FanTopology::Unknown);
    }
    #[test]
    fn q64_rgb_requires_live_evidence_not_model_or_performance_grants() {
        for (name, project) in [("GM5HG7A", 25), ("JIAOLONG", 26), ("other-native", 17)] {
            let mut id = gm();
            id.board_model = name.into();
            id.system_product = name.into();
            let control = [project, 0, 0x80, 4];
            let mut s = base(1, 60);
            for bad in [
                [0, 1, 0, 0, 0, 0],
                [0, 0, 0, 0, 0, 255],
                [255, 0, 0, 0, 0, 0],
            ] {
                assert!(!keyboard(&mut s, &id, control, || true, || Some(bad)));
            }
            assert!(!keyboard(&mut s, &id, control, || false, || panic!()));
            assert!(keyboard(
                &mut s,
                &id,
                control,
                || true,
                || Some([0x50, 0, 50, 40, 40, 0])
            ));
            assert_eq!(s.light, 2);
            assert!(s.lighting.rgb() && s.book.turbo.is_none());
            for invalid in [
                [0, 0, 1, 4],
                [255, 0, 1, 4],
                [17, 4, 1, 4],
                [17, 0, 255, 4],
                [17, 0, 1, 255],
                [17, 0, 1, 0],
            ] {
                assert!(!rgb_supported(&id, invalid));
            }
            id.board_model.clear();
            assert!(!rgb_supported(&id, control));
        }
        for pnp in [
            "\0ACPI\\x\0\0",
            "USB\\VID_048D&MI_01&PID_600B\0\0",
            "ACPI\\a\0\0orphan\0\0",
        ] {
            assert!(!excludes_ite(&pnp.encode_utf16().collect::<Vec<_>>()));
        }
    }
    #[test]
    fn q64_independent_keyboard_bus_precedence() {
        let detect = |v: &str| classify_bus(&v.encode_utf16().collect::<Vec<_>>());
        assert_eq!(detect("usb\\vid_048d&pid_ce00\0\0"), KeyboardBus::FourZone);
        for (a, b) in [("CE00", "600B"), ("600B", "CE00")] {
            assert_eq!(
                detect(&format!("HID\\VID_048D&PID_{a}\0USB\\VID_048D&PID_{b}\0\0")),
                KeyboardBus::PerKey
            );
        }
        assert_eq!(classify_bus(&[0xd800, 0, 0]), KeyboardBus::Unknown);
    }
    #[test]
    fn single_zone_requires_absent_ite_verified_support_and_full_read() {
        let key = [16, 0, 0xa1, 0x94];
        let ids = |s: &str| excludes_ite(&format!("{s}\0\0").encode_utf16().collect::<Vec<_>>());
        assert!(ids("ACPI\\PNP0000"));
        assert!(!ids("usb\\vid_048d&pid_ce00&mi_02"));
        assert!(!ids("HID\\VID_048D&PID_600B"));
        assert!(!excludes_ite(&[0, 0]));
        let mut s = base(1, 60);
        for flags in [0, 16, 255] {
            assert!(!keyboard(
                &mut s,
                &gm(),
                [16, 0, 0xa1, flags],
                || panic!(),
                || panic!()
            ));
        }
        assert!(!keyboard(&mut s, &gm(), key, || false, || panic!()));
        assert!(!keyboard(&mut s, &gm(), key, || true, || None));
        assert!(!keyboard(
            &mut s,
            &gm(),
            key,
            || true,
            || Some([0, 0, 51, 0, 0, 0])
        ));
        assert_eq!(s.lighting.keyboard, KeyboardCapability::Unknown);
        assert!(keyboard(
            &mut s,
            &gm(),
            key,
            || true,
            || Some([0, 0, 0, 50, 50, 0])
        ));
        assert!(s.valid() && s.light == 1 && s.prefs.custom_rgb == Some(0x00ffff));
        assert_eq!(s.lighting.keyboard, KeyboardCapability::SingleZone);
        assert!(s.lighting.rainbow());
        assert!(ZoneId::ALL
            .into_iter()
            .all(|z| s.lighting.zone(z) == openme_model::ZoneSupport::Absent));
        assert!(s.book.turbo.is_none());
        assert!(Command::ReadTuning.candidate_for(&s) && Command::ReadTuning.apply(&s).is_ok());
        for cmd in [Command::ApplyTuning(Tuning::default()), Command::Mode(3)] {
            assert!(cmd.apply(&s).is_err() && !cmd.candidate_for(&s));
        }
        // Lighting and a detected GPU never grant native mode writes.
        for m in 0..3 {
            assert!(Command::Mode(m).apply(&s).is_err());
            assert!(!Command::Mode(m).candidate_for(&s));
        }
    }
    #[test]
    fn thermal_encoding_requires_verified_cpu() {
        for name in [
            "Intel Core i5-12500H",
            "13th Gen Intel(R) Core(TM) i7-13700HX",
            "Intel Core i9-13980HX",
            "Intel Core i7-14700HX",
        ] {
            assert_eq!(thermal(name, Some(5)), Some(Thermal::Offset(100)));
            for raw in [0, 31, 128, 255] {
                assert_eq!(thermal(name, Some(raw)), None);
            }
        }
        for name in [
            "Intel Core i7-13700K",
            "Intel Core i7-13700HX-extra",
            "Intel Core i7-13700",
            "Intel Core i9-11980HK",
            "AMD Intel Core i7-13700HX",
        ] {
            assert_eq!(thermal(name, Some(5)), None);
        }
        assert_eq!(
            thermal("Intel Core Ultra 9 285HX", Some(10)),
            Some(Thermal::Offset(105))
        );
        assert_eq!(
            thermal("Intel Core 7 250H", Some(8)),
            Some(Thermal::Offset(100))
        );
        assert_eq!(
            thermal("Intel(R) Core(TM) 3 100U", Some(8)),
            Some(Thermal::Offset(100))
        );
        for name in [
            "Intel Core Ultra 7 258V",
            "Intel Core Ultra 7 265H",
            "Intel Core Ultra 9 356H",
            "Intel Core 7 250HX",
        ] {
            assert_eq!(thermal(name, Some(8)), None);
        }
        assert_eq!(thermal("Intel 13900HX", Some(10)), None);
        assert_eq!(
            thermal("Intel Core i9-13900HX", Some(10)),
            Some(Thermal::Offset(100))
        );
        assert_eq!(
            thermal("Intel Core i7-14650HX", Some(1)),
            Some(Thermal::Offset(100))
        );
        assert_eq!(thermal("AMD Ryzen", Some(95)), Some(Thermal::Literal));
    }
    #[test]
    fn v71_modern_architecture_does_not_require_a_gpu_or_catalogue() {
        let c = [16, 0, 0xa1, 0x94];
        assert!(hardware_adapter::board::family::accepts_presets(
            &gm(),
            c,
            80
        ));
        assert!(!hardware_adapter::board::family::accepts_presets(
            &gm(),
            c,
            79
        ));
        assert!(hardware_adapter::board::family::modern_controller(&gm(), c));
    }
    #[test]
    fn v71_short_read_is_only_for_missing_legacy_images() {
        assert!(matches!(
            initial_mode_decision(None, false, || true, || Some([0, 0])),
            Ok(InitialMode::Observed(1))
        ));
        assert!(initial_mode_decision(None, false, || false, || panic!()).is_err());
        assert!(matches!(
            initial_mode_decision(None, true, || true, || panic!()),
            Ok(InitialMode::Restricted(ModeGap::Incomplete))
        ));
    }
    #[test]
    fn v71_s009_s010_presets_are_independent_of_mux_and_slot() {
        use openme_protocol::{Command, GpuStatus};
        for (_control, mode, rpm) in [
            (
                [26, 7, 161, 151],
                [1, 16, 0, 0, 0, 0, 255, 32, 4, 0, 136],
                [2439, 2138],
            ),
            (
                [16, 7, 161, 151],
                [1, 0, 0, 0, 0, 0, 65, 0, 4, 0, 8],
                [0, 54],
            ),
        ] {
            let evidence = ModeEvidence(mode);
            assert_eq!(
                evidence.startup(true),
                Some(if mode[6] == 255 { 2 } else { 1 })
            );
            let mut base = startup_mode(evidence, true).project(0);
            base.custom_slot = evidence.custom_slot();
            base.native_modes = true;
            base.toggle_caps = [true, true, true, true, true, true, false, true, true];
            base.brightness = 60;
            base.options.resident.live = true;
            for (selected, running, paths, panel) in [
                (Some(Route::Hybrid), Some(Route::Hybrid), Some(0), false),
                (Some(Route::Discrete), Some(Route::Hybrid), Some(0), false),
                (None, Some(Route::Hybrid), Some(0), false),
                (None, None, None, false),
                (None, None, None, true),
            ] {
                let s = projection::project(
                    &base,
                    Facts {
                        fans: Some(FanTopology::Dual),
                        battery: ChargeRoute::Confirmed,
                        selected,
                        running,
                        hot_paths: paths,
                        panel_only: panel,
                        ..Default::default()
                    },
                )
                .unwrap();
                assert!(s.valid() && s.tray_cpu_available());
                assert_eq!(s.tuning_read_only(), !evidence.custom_slot());
                for cmd in [
                    Command::ReadGpu,
                    Command::ReadTuning,
                    Command::ReadTuningAuto,
                    Command::Battery(80),
                    Command::Brightness(55),
                    Command::ReadIcc,
                ] {
                    assert!(cmd.candidate_for(&s), "{cmd:?}");
                }
                for i in [0, 1, 2, 3, 4, 5, 7, 8] {
                    assert!(Command::Toggle(i).candidate_for(&s));
                }
                for i in 0..3 {
                    assert!(!s.select_gpu(i).candidate_for(&s));
                    assert!(Command::Mode(i).candidate_for(&s));
                }
                assert!(!Command::Toggle(6).candidate_for(&s));
                let a = s.permission(Target::Full, Demand(Demand::ALL), 1);
                assert_eq!(a.sample_gpu, s.switching.status != GpuStatus::Unconfirmed);
                let mux = s.switching.status.confirmed();
                assert_eq!(a.fields.has(Demand::CPU_PL1), !mux);
                assert_eq!(a.fields.has(Demand::FACTORY), mux);
                assert!(a.fields.has(Demand::BATTERY));
                let values = openme_protocol::BoardValues {
                    rpm: rpm.map(Some),
                    ..Default::default()
                };
                assert_eq!(
                    openme_protocol::BoardFrame::project(&s, a, values)
                        .values
                        .rpm,
                    rpm.map(Some)
                );
                let mini = s.permission(Target::Mini, Demand(Demand::SECOND_FAN), 2);
                assert_eq!(mini.fields.0, Demand::SECOND_FAN);
                assert!(!mini.sample_gpu);
                let mut blocked = s.clone();
                blocked.hardware = openme_model::service::HardwareControl::Released;
                assert!(!blocked.tray_cpu_available());
            }
        }
    }
    #[test]
    fn r30_native_samples_preserve_independent_capabilities() {
        use openme_protocol::{Command, GpuStatus};
        for (board, product, cpu, support, mode, rpm, _pending) in [
            (
                "KUANGSHI-JIGUANG Series-X6xx55xW-B2",
                "JIGUANG Series",
                "i7-13700HX",
                148,
                [4, 0, 0, 0, 0, 0, 64, 0, 0, 8, 128],
                [3517, 3413],
                false,
            ),
            (
                "KUANGSHI-JIGUANG Series-X6xx55x1-B2",
                "JIGUANG Series",
                "i7-14650HX",
                148,
                [4, 16, 16, 0, 0, 0, 64, 0, 0, 0, 128],
                [2695, 2710],
                true,
            ),
            (
                "YAOSHI Series-X6AR55xY",
                "YAOSHI Series",
                "Ultra 7 255HX",
                151,
                [1, 16, 1, 0, 128, 0, 64, 0, 4, 0, 128],
                [1293, 1430],
                true,
            ),
        ] {
            let id = SystemInfoSnapshot {
                board_model: board.into(),
                system_product: product.into(),
                bios_version: "N.1".into(),
                cpu_name: format!("Intel(R) Core(TM) {cpu}"),
                os_caption: String::new(),
            };
            let control = [26, 7, 161, support];
            let image = ModeEvidence(mode);
            let mut s = startup_mode(image, true).project(0);
            s.custom_slot = image.custom_slot();
            s.native_modes = hardware_adapter::board::family::accepts_presets(&id, control, 180);
            let facts = Facts {
                panel_only: true,
                fans: Some(FanTopology::Dual),
                battery: ChargeRoute::Confirmed,
                ..Default::default()
            };
            let s = projection::project(&s, facts).unwrap();
            assert!(s.valid() && s.native_modes);
            assert_eq!(s.switching.status, GpuStatus::PanelOnly);
            assert!(!s.switching.status.confirmed() && !s.tuning_access().discrete);
            assert!(Command::ReadGpu.candidate_for(&s));
            assert!(Command::Battery(80).candidate_for(&s));
            for i in 0..3 {
                assert!(Command::Mode(i).candidate_for(&s));
                assert!(!s.select_gpu(i).candidate_for(&s));
            }
            let ack = s.permission(Target::Full, Demand(Demand::ALL), 1);
            assert!(ack.allow_gpu && ack.sample_gpu && !ack.fields.has(Demand::FACTORY));
            let data = openme_protocol::BoardValues {
                rpm: rpm.map(Some),
                ..Default::default()
            };
            assert_eq!(
                openme_protocol::BoardFrame::project(&s, ack, data)
                    .values
                    .rpm,
                rpm.map(Some)
            );
            let lost = s.gpu_observation(None).unwrap();
            assert_eq!(lost.switching.status, GpuStatus::Unconfirmed);
            assert!(
                !lost
                    .permission(Target::Full, Demand(Demand::ALL), 2)
                    .sample_gpu
            );
            assert!(projection::project(
                &s,
                Facts {
                    selected: Some(Route::Discrete),
                    ..facts
                }
            )
            .is_err());
        }
    }
    #[test]
    fn r30_native_rpm_survives_unknown_gpu_and_unlatched_mode() {
        for (fans, rpm) in [
            (FanTopology::Dual, [Some(2695), Some(2710)]),
            (FanTopology::Single, [Some(2695), None]),
            (FanTopology::Unknown, [None, None]),
        ] {
            let mut s = projection::project(
                &base(1, 0),
                Facts {
                    fans: Some(fans),
                    ..Default::default()
                },
            )
            .unwrap();
            s.mode = openme_model::MODE_UNKNOWN;
            s.mode_pending = true;
            s.native_modes = true;
            let ack = s.permission(Target::Full, Demand(Demand::ALL), 7);
            assert!(!ack.allow_gpu && !ack.sample_gpu);
            let frame = openme_protocol::BoardFrame::project(
                &s,
                ack,
                openme_protocol::BoardValues {
                    rpm: [Some(2695), Some(2710)],
                    ..Default::default()
                },
            );
            assert_eq!(frame.values.rpm, rpm);
        }
    }
    #[test]
    fn q54_absent_gpu_probe_must_not_abort_the_panel_or_grant_control() {
        let f = Facts {
            fans: Some(FanTopology::Dual),
            ..Default::default()
        };
        let s = projection::project(&base(1, 0), f).expect("GPU evidence should be optional");
        assert!(s.valid());
        assert!(!s.switching.status.confirmed());
        assert_eq!(s.switching.writable, 0);
        assert!(Command::ReadGpu.candidate_for(&s));
        let unresolved = s.gpu_observation(None).unwrap();
        assert!(!unresolved.switching.status.confirmed());
        let observed = unresolved.gpu_observation(Some((1, 1))).unwrap();
        assert!(observed.switching.status.confirmed());
        assert_eq!(observed.switching.writable, 0);
        assert!(observed.book.turbo.is_none());
        assert!(!s.tuning_access().discrete);
        assert!(!Command::Mode(1).candidate_for(&s));
        assert!(Command::Mode(1).apply(&s).is_err());
        let ack = s.permission(Target::Full, Demand(Demand::ALL), 1);
        assert!(!ack.allow_gpu && !ack.sample_gpu);
        assert_eq!(
            ack.fields.0,
            Demand::CPU_MINI
                | Demand::CPU_METRICS
                | Demand::BATTERY
                | Demand::SECOND_FAN
                | Demand::CPU_PL1
        );
        for bad in [
            Facts {
                selected: Some(Route::Hybrid),
                ..f
            },
            Facts { writable: 7, ..f },
            Facts {
                soft_hot: true,
                ..f
            },
        ] {
            assert!(projection::project(&base(1, 0), bad).is_err());
        }
        let lease = OperationLease {
            generation: SessionGeneration(2),
            serial: 44,
        };
        let bytes = Frame::new(
            lease,
            Attached {
                plugin: None,
                snapshot: s,
                wake_sequence: WakeSequence(1),
                target: Target::Full,
            },
        )
        .encode()
        .unwrap();
        Session::attach(&bytes, lease, SessionGeneration(1)).unwrap();
    }
    #[test]
    fn q54_no_fan_evidence_does_not_imply_single_or_dual() {
        for second in [None, Some(0), Some(20001)] {
            assert_eq!(fan_topology(second, false), FanTopology::Unknown);
        }
        assert_eq!(fan_topology(Some(500), false), FanTopology::Dual);
        assert_eq!(fan_topology(Some(0), true), FanTopology::Single);
        assert_eq!(fan_topology(None, true), FanTopology::Unknown);
        let f = Facts {
            selected: Some(Route::Hybrid),
            running: Some(Route::Hybrid),
            hot_paths: Some(0),
            ..Default::default()
        };
        let s = projection::project(&base(1, 0), f).expect("fan evidence should be optional");
        assert!(s.valid());
        assert_ne!(s.fans, FanTopology::Single);
        assert_ne!(s.fans, FanTopology::Dual);
        assert!(!Command::Mode(1).candidate_for(&s));
        let ack = s.permission(Target::Full, Demand(Demand::ALL), 1);
        assert!(!ack.fields.has(Demand::CPU_FAN | Demand::SECOND_FAN));
    }
    #[test]
    fn pure_observation_boundaries() {
        assert_eq!(mode([0xe1, 1]), Ok(0));
        assert_eq!(mode([0, 0]), Ok(1));
        assert_eq!(mode([16, 0]), Ok(2));
        assert!(mode([255, 0]).is_err());
        assert!(thermal("unknown", Some(90)).is_none() && fan_tables(None).is_none());
        let f = Facts {
            fans: Some(FanTopology::Dual),
            selected: Some(Route::Hybrid),
            running: Some(Route::Hybrid),
            hot_paths: Some(0),
            limits: limits(None),
            ..Default::default()
        };
        let s = projection::project(&base(1, 0), f).unwrap();
        assert!(s.valid() && s.book.turbo.is_none() && s.percent.is_none() && s.refresh == 0);
    }
}

#[test]
fn r33_chain_factory_accepts_only_consumed_trigger_and_returns_latest() {
    let initial = FactoryImage {
        mode: ModeEvidence([129, 16, 16, 131, 48, 0, 64, 8, 4, 0, 0]),
        limits: [60; 9],
        table: [1; 96],
    };
    let mut cleared = initial;
    cleared.mode.0[4] = 16;
    let pair = |a: FactoryImage, b: FactoryImage| {
        let mut images = [(a.mode, a), (b.mode, b)].into_iter();
        stable_factory(|| images.next(), || true, None)
    };
    let mut bounced = [(initial.mode, cleared), (initial.mode, cleared)].into_iter();
    assert!(stable_factory(|| bounced.next(), || true, None).is_none());
    assert!(pair(initial, cleared) == Some(cleared));
    assert!(pair(cleared, initial).is_none());
    for i in 0..11 {
        let mut changed = cleared;
        changed.mode.0[i] ^= 1;
        assert!(pair(initial, changed).is_none());
    }
    let mut changed = cleared;
    changed.table[1] ^= 1;
    assert!(pair(initial, changed).is_none());
}

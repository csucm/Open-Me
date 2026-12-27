//! Executed only by the admitted resident actor. Do not call the broad
//! inventory helper (GPU discovery), saved profile resolver or mock fallback.
use super::*;
use crate::audit::{Audit, ModeGap, Op, Status};
use hardware_adapter::{
    board::{charge_observation, gm6, rgb_supported, ModeEvidence},
    commands::Route,
    projection,
};
use openrevo_core::{driver::wmi_ec as ec, system::model_engine};
use windows::{core::HSTRING, Win32::System::Registry::*};
mod tuning;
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
fn matched(
    id: &SystemInfoSnapshot,
    project: u8,
    profiles: Vec<ModelProfile>,
) -> Option<ModelProfile> {
    let mut candidates = profiles.into_iter().filter(|p| {
        p.project_id == project
            && !p.is_inferred
            && !p.model_id.is_empty()
            && (p.model_id.eq_ignore_ascii_case(&id.board_model)
                || p.model_id.eq_ignore_ascii_case(&id.system_product))
    });
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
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
fn startup_mode(
    e: ModeEvidence,
    standard: bool,
    gm6_native: bool,
    second: impl FnOnce() -> Option<ModeEvidence>,
) -> InitialMode {
    if let Some(m) = e.startup(standard) {
        return InitialMode::Observed(m);
    }
    if standard
        && gm6_native
        && e.mixed_custom()
        && second().is_some_and(ModeEvidence::mixed_custom)
    {
        // Keep the custom exit protections. This is not an applied preset.
        return InitialMode::MixedCustom;
    }
    let [oem, clamp, index, ramp, _, _, custom, ..] = e.0;
    InitialMode::Restricted(ModeGap::ConflictingFlags {
        latched: oem & 1 != 0,
        custom: custom & 1 != 0,
        ramp: ramp & 128 != 0,
        index: index & 0x1e,
        clamp: clamp & 0xb0,
    })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InitialMode {
    Observed(usize),
    MixedCustom,
    Restricted(ModeGap),
}
impl InitialMode {
    fn project(self, refresh: u16) -> Snapshot {
        let mut s = base(
            match self {
                Self::Observed(n) => n,
                Self::MixedCustom => 3,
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
    gm6_native: bool,
    reread: impl FnOnce() -> Option<ModeEvidence>,
    legacy: impl FnOnce() -> Option<[u8; 2]>,
) -> Checked<InitialMode> {
    if !native() {
        return Err("EC identity changed during mode detection");
    }
    let decision = match image {
        Some(e) => startup_mode(e, standard, gm6_native, reread),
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
fn fan_table(m: Option<&ModelProfile>) -> Option<FanTableData> {
    m?.fan_tables.as_ref()?.turbo.clone().filter(|t| {
        t.cpu_duty[0] == 0
            && t.cpu_duty[15] > 0
            && t.cpu_duty
                .iter()
                .chain(t.gpu_duty.iter())
                .all(|v| *v <= t.max_duty)
    })
}
fn fan_topology(second: Option<u16>, factory: Option<&FanTableData>) -> FanTopology {
    if second.is_some_and(|n| (1..=20000).contains(&n))
        || factory.is_some_and(|t| t.gpu_duty[15] > 0)
    {
        FanTopology::Dual
    } else if factory.is_some_and(|t| t.gpu_duty == [0; 16]) && second == Some(0) {
        FanTopology::Single
    } else {
        FanTopology::Unknown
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
    if cpu.contains("AMD") && (60..=105).contains(&f) {
        return Some(Thermal::Literal);
    }
    // The frozen Intel SKU table explicitly documents these 105 °C parts.
    // No global TjMax helper: it also consults old per-user overrides.
    if cpu.contains("INTEL")
        && cpu.contains("ULTRA")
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
    // Intel ARK-verified mobile HX SKUs. Keep this list explicit because
    // generation inference and user overrides are unsafe for EC TCC writes.
    if cpu.contains("INTEL")
        && ["I9-12900HX", "I9-13900HX", "I7-14650HX", "I9-14900HX"]
            .iter()
            .any(|sku| cpu.split_whitespace().any(|word| word == *sku))
        && (1..=30).contains(&f)
    {
        return Some(Thermal::Offset(100));
    }
    None
}
fn standard(id: &str, project: u8, bytes: usize, dual: bool) -> bool {
    bytes >= 80
        && dual
        && match project {
            25 => matches!(id, "GM6IX9B" | "GM5HG7A"),
            24 => matches!(id, "PH4AQE3" | "PH4TUX1"),
            26 => id == "PH6TRX1",
            _ => false,
        }
}
fn grants(
    identity: &SystemInfoSnapshot,
    control: [u8; 4],
    model: Option<&str>,
    bytes: usize,
    fans: FanTopology,
) -> (bool, bool) {
    let dual = fans == FanTopology::Dual;
    let tuning = model.is_some_and(|m| standard(m, control[0], bytes, dual));
    (
        tuning || (gm6(identity, control) && bytes >= 80 && dual),
        tuning,
    )
}
// A profile is a comparison source, not a write permit. Match literal board
// names only. Product aliases and 'x' patterns do not identify a controller.
fn factory_probe(
    id: &SystemInfoSnapshot,
    control: [u8; 4],
    model: Option<&ModelProfile>,
    bytes: usize,
    fans: FanTopology,
) -> Option<[u8; 3]> {
    let m = model?;
    if bytes < 80
        || fans != FanTopology::Dual
        || m.is_inferred
        || m.project_id != control[0]
        || !matches!(control, [24..=26, 0, 0..=254, 0..=254])
        || m.model_id.is_empty()
        || !m.model_id.eq_ignore_ascii_case(&id.board_model)
        || id.system_product.is_empty()
        || id.cpu_name.is_empty()
        || id.bios_version.is_empty()
        || !matches!(m.pl1_default, 15..=254)
        || m.pl1_default > m.pl2_default
        || m.pl2_default > m.pl4_default
        || m.pl4_default >= 255
    {
        return None;
    }
    Some([
        m.pl1_default as u8,
        m.pl2_default as u8,
        m.pl4_default as u8,
    ])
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
    if !c.supported || !(c.name.contains("RTX 40") || c.name.contains("RTX 50")) {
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
        panel_mux: Default::default(),
        family_presets: false,
        mode_pending: false,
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
fn limits(ec: Option<[u8; 3]>, model: Option<&ModelProfile>) -> Limits {
    let spec = model.and_then(|m| m.factory_specs.as_ref());
    let mut limits = spec
        .map(|s| Limits::from_factory(s, None))
        .unwrap_or_default();
    // Board evidence must agree with the independent model contract.
    limits.turbo =
        ec.filter(|t| Some(*t) == limits.turbo && t[0] >= 15 && t[1] <= 235 && t[2] < 255);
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
fn observe_mode(
    id: &SystemInfoSnapshot,
    control: [u8; 4],
    standard: bool,
) -> Checked<(usize, bool)> {
    let before = read(ModeEvidence::KEYS).map(ModeEvidence);
    let legacy = || read([ec::ADDR_MODE_INDEX, ec::ADDR_TURBO_TRIGGER_1115]);
    let short = if before.is_none() && !standard {
        legacy()
    } else {
        None
    };
    let after = read(ModeEvidence::KEYS).map(ModeEvidence);
    if before != after || (before.is_none() && !standard && short != legacy()) {
        return Err("性能档读数不稳定");
    }
    match initial_mode_decision(
        before,
        standard,
        || still_native(control),
        standard && gm6(id, control),
        || after,
        || short,
    )? {
        InitialMode::Observed(n) => Ok((n, false)),
        InitialMode::MixedCustom => Ok((3, true)),
        InitialMode::Restricted(_) => Ok((openme_model::MODE_UNKNOWN, true)),
    }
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
    let model = matched(&identity, control[0], model_engine::get_builtin_profiles());
    let m = model.as_ref();
    let thermal = thermal(&identity.cpu_name, ec::wmi_read_ec(ec::ADDR_TURBO_TCC));
    let factory_modes = fan_tables(m);
    let factory = fan_table(m);
    let second = HAL.read_fan_rpm().ok().map(|r| r.1);
    let fans = fan_topology(second, factory.as_ref());
    *stage = Stage::Gpu;
    let mut charge_nvram = None;
    let (selected, running, bytes, caps) =
        match gpu
            .borrow_mut()
            .initial(&identity, control, fans, store, &mut charge_nvram)
        {
            Some((a, b, n, c)) => (Some(a), Some(b), n, c),
            None => (None, None, 0, GpuSwitch::default()),
        };
    let device_key = gpu.borrow().device_key()?;
    let raw =
        read([ec::ADDR_BATTERY_LIMIT_UP, ec::ADDR_BATTERY_PROTECTION_MODE]).map(|[up, mode]| {
            [
                up,
                read([ec::ADDR_BATTERY_LIMIT_DOWN]).map_or(255, |[v]| v),
                mode,
            ]
        });
    let support6 = read([0x078e]).map(|[v]| v).filter(|v| *v != 255);
    let route = hardware_adapter::board::family::classify(
        &identity,
        control,
        charge_nvram,
        native_identity(&identity) && still_native(control),
    );
    let (battery_cap, percent) = charge_observation(
        control,
        charge_nvram.unwrap_or_default(),
        route == ChargeRoute::Confirmed,
        raw,
        support6,
        store.has_battery_limit(&device_key, [control[2], control[3]]),
    );
    let battery_cap = if route == ChargeRoute::Confirmed {
        battery_cap
    } else {
        route
    };
    let gpu_busy = gpu.clone();
    let unlock = gpu.clone();
    let tuning_gpu = gpu.clone();
    *stage = Stage::Display;
    let (rates, initial) = rates::initial();
    let (mut standard_modes, mut standard_tuning) = grants(
        &identity,
        control,
        m.map(|p| p.model_id.as_str()),
        bytes,
        fans,
    );
    *stage = Stage::Identity;
    let eligible =
        hardware_adapter::board::family::accepts_presets(&identity, control, charge_nvram)
            && native_identity(&identity)
            && still_native(control);
    standard_modes &= eligible;
    standard_tuning &= standard_modes;
    let family_presets = eligible && !standard_modes;
    let initial_mode = read(ModeEvidence::KEYS).map(ModeEvidence);
    let factory_probe = if family_presets
        && factory_modes.is_some()
        && initial_mode.and_then(ModeEvidence::factory_index).is_some()
    {
        factory_probe(&identity, control, m, bytes, fans).filter(|_| native_identity(&identity))
    } else {
        None
    };
    let native_mode = standard_modes && still_native(control) && native_identity(&identity);
    let decision = initial_mode_decision(
        initial_mode,
        standard_modes || family_presets,
        || still_native(control),
        native_mode && gm6(&identity, control),
        || {
            read(ModeEvidence::KEYS)
                .map(ModeEvidence)
                .filter(|_| still_native(control))
        },
        || read([ec::ADDR_MODE_INDEX, ec::ADDR_TURBO_TRIGGER_1115]),
    )?;
    if let InitialMode::Restricted(cause) = decision {
        audit.record(
            Op::ModeUnknown {
                standard: standard_modes,
                cause,
            },
            Status::ReadOnly,
        );
    }
    *stage = Stage::Display;
    let mut base = decision.project(initial.hz);
    base.rates = initial.rates;
    let descriptor = initial.display;
    base.family_presets = family_presets;
    base.charge = ChargeState {
        route: battery_cap,
        support6_bit3: support6.map(|v| (v & 8 != 0).into()).unwrap_or_default(),
        nvram_modern: charge_nvram.map(|n| (n >= 80).into()).unwrap_or_default(),
        reached: raw
            .filter(|_| percent.is_some())
            .map(|v| (v[0] & 128 != 0).into())
            .unwrap_or_default(),
        ..Default::default()
    };
    // Capability and current mode are independent. Assembly restricts any
    // unresolved session before exposing the board to authenticated commands.
    base.display = descriptor;
    base.brightness = slot.borrow_mut().initial()?;
    let busy = slot.clone();
    let bus = keyboard_bus();
    audit.machine = super::machine(&identity, m.map(|p| p.model_id.as_str()));
    audit.machine.keyboard_bus = Some(bus);
    audit.machine.ec_features = Some(control);
    if let InitialMode::Restricted(cause) = decision {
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
    if factory_probe.is_some() {
        audit.record(Op::FactoryProfile, Status::ReadOnly);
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
    let mut limits = limits(
        read([ec::ADDR_TURBO_PL1, ec::ADDR_TURBO_PL2, ec::ADDR_TURBO_PL4]),
        m,
    );
    if !standard_tuning
        || factory.is_none()
        || (running != Some(Route::Integrated) && limits.tgp.is_none())
    {
        limits.turbo = None;
        limits.ceilings = None;
    }
    let facts = Facts {
        battery: battery_cap,
        charge: percent,
        fans: Some(fans),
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
    let platform = Platform {
        observe_mode,
        observe_brightness: Box::new(move || lcd_read.borrow_mut().initial()),
        startup: None,
        read_tuning: tuning::reader(
            control,
            charge_nvram.unwrap_or(bytes),
            identity.cpu_name.clone(),
            model,
        ),
        switches,
        initial_mode: initial_mode
            .filter(|_| native_mode && (!base.mode_pending || base.mode_unknown())),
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
        startup_4070: gpu::startup_4070,
        factory_modes,
        factory_probe,
        family_presets,
        standard_modes,
        standard_tuning,
        single_zone,
        no_ite,
        route: running,
        selected,
        current_route: gpu::current,
        tuning_route: Box::new(move || tuning_gpu.borrow().tuning_route()),
        unlock: Box::new(move |store, current, enable| {
            unlock.borrow_mut().set_unlock(store, current, enable)
        }),
        read_gpu: Box::new(move |store, cmd| gpu.borrow_mut().take(store, cmd)),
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
    fn q60_unrecognized_mode_does_not_abort_startup() {
        // A classic index with no OEM latch. 0.7.4 would display Performance.
        let image = ModeEvidence([0, 16, 16, 0, 0, 0, 64, 0, 0, 0, 0]);
        for standard in [false, true] {
            let result = initial_mode_decision(
                Some(image),
                standard,
                || true,
                false,
                || panic!("not mixed"),
                || panic!("no second interpretation"),
            );
            assert!(result.is_ok(), "startup aborted: {result:?}");
            let start = result.unwrap();
            assert!(matches!(
                start,
                InitialMode::Restricted(ModeGap::ConflictingFlags {
                    latched: false,
                    custom: false,
                    ramp: false,
                    index: 16,
                    clamp: 16
                })
            ));
            for fans in [FanTopology::Unknown, FanTopology::Single, FanTopology::Dual] {
                let s = projection::project(
                    &start.project(0),
                    Facts {
                        fans: Some(fans),
                        ..Default::default()
                    },
                )
                .unwrap();
                assert!(s.valid() && s.mode_pending && s.mode_unknown());
                assert!(s.custom.applied.is_none() && s.custom_targets == Default::default());
            }
        }
    }
    #[test]
    fn q49_restart_with_mixed_ec_flags_cannot_grant_or_invent_a_preset() {
        let e = ModeEvidence([0, 160, 16, 0, 0, 0, 65, 0, 0, 128, 64]);
        assert_eq!(e.startup(true), None);
        assert!(!e.classic_turbo());
        assert_eq!(
            startup_mode(e, true, true, || Some(e)),
            InitialMode::MixedCustom
        );
        let restricted = |m| matches!(m, InitialMode::Restricted(_));
        assert!(restricted(startup_mode(e, true, false, || Some(e))));
        assert!(restricted(startup_mode(e, true, true, || None)));
        let mut other = e;
        other.0[8] = 255;
        assert!(restricted(startup_mode(e, true, true, || Some(other))));
        assert!(restricted(startup_mode(other, true, true, || Some(other))));
        let normal = ModeEvidence([129, 16, 16, 131, 0, 0, 65, 8, 0, 128, 64]);
        assert_eq!(
            startup_mode(normal, true, true, || panic!()),
            InitialMode::Observed(3)
        );
        let mut snapshot = base(3, 60);
        snapshot.mode_pending = true;
        assert!(snapshot.valid());
        assert!(snapshot.custom.applied.is_none());
        let next = Command::Mode(1).apply(&snapshot).unwrap();
        assert!(!next.mode_pending);
        assert_eq!(next.mode, 1);
    }
    #[test]
    fn q74c_family_mode_does_not_borrow_fan_or_mux_grants() {
        let mut s = base(1, 0);
        s.family_presets = true;
        let mut s = hardware_adapter::projection::project(&s, Default::default()).unwrap();
        assert!(!s.switching.status.confirmed());
        assert_eq!(s.fans, FanTopology::Unknown);
        for n in 0..3 {
            let cmd = openme_protocol::Command::Mode(n);
            assert!(cmd.candidate_for(&s));
            let after = cmd.apply(&s).unwrap();
            assert_eq!(after.mode, n);
            assert_eq!(after.switching, s.switching);
            assert!(after.valid());
        }
        assert!(!openme_protocol::Command::Mode(3).candidate_for(&s));
        assert!(
            !openme_protocol::Command::Preference(openme_protocol::Preference::RestoreMode)
                .candidate_for(&s)
        );
        hardware_adapter::control::rgb::project_white(&mut s, 0x21).unwrap();
        assert!(s.valid());
        assert!(openme_protocol::Command::White(2).candidate_for(&s));
        assert!(!openme_protocol::Command::White(3).candidate_for(&s));
        assert_eq!(
            openme_protocol::Command::White(2).apply(&s).unwrap().light,
            2
        );
        s.mode = openme_model::MODE_UNKNOWN;
        s.mode_pending = true;
        assert!(!openme_protocol::Command::Mode(1).candidate_for(&s));
        s.mode = 0;
        s.mode_pending = false;
        s.hardware = openme_protocol::HardwareControl::Released;
        assert!(!openme_protocol::Command::Mode(1).candidate_for(&s));
    }
    #[test]
    fn modes_are_independent_of_custom_tuning() {
        use FanTopology::*;
        let key = [16, 0, 0xa1, 0x94];
        assert_eq!(grants(&gm(), key, None, 80, Dual), (true, false));
        for (id, p) in [
            ("GM6IX9B", 25),
            ("GM5HG7A", 25),
            ("PH4AQE3", 24),
            ("PH4TUX1", 24),
            ("PH6TRX1", 26),
        ] {
            assert_eq!(
                grants(&gm(), [p, 0, 0, 0], Some(id), 80, Dual),
                (true, true)
            );
        }
        for (k, n, f) in [
            (key, 79, Dual),
            (key, 80, Single),
            ([16, 1, 0, 4], 80, Dual),
            ([17, 0, 0, 4], 80, Dual),
        ] {
            assert_eq!(grants(&gm(), k, None, n, f), (false, false));
        }
        for product in [false, true] {
            let mut i = gm();
            if product {
                i.system_product.push('x');
            } else {
                i.board_model.push('x');
            }
            assert_eq!(grants(&i, key, None, 80, Dual), (false, false));
            // Performance grants cannot disable or authorize the keyboard.
            assert!(rgb_supported(&i, key));
        }
        assert_eq!(limits(Some([140, 165, 250]), None), Limits::default());
    }
    #[test]
    fn q64_factory_candidates_are_exact_profiles_with_independent_fan_checks() {
        let profiles = model_engine::get_builtin_profiles();
        let mut id = gm();
        id.board_model = "JIAOLONG".into();
        id.system_product = "JIAOLONG Series".into();
        let m = matched(&id, 26, profiles).unwrap();
        assert!(fan_tables(Some(&m)).is_some());
        let probe = |i, k, b, f| factory_probe(i, k, Some(&m), b, f);
        let dual = FanTopology::Dual;
        assert_eq!(probe(&id, [26, 0, 0, 4], 80, dual), Some([75, 85, 145]));
        assert_eq!(
            grants(&id, [26, 0, 0, 4], Some(&m.model_id), 80, dual),
            (false, false)
        );
        for k in [[25, 0, 0, 4], [26, 5, 0, 4], [26, 0, 0, 255]] {
            assert_eq!(probe(&id, k, 80, dual), None);
        }
        assert_eq!(probe(&id, [26, 0, 0, 4], 79, dual), None);
        assert_eq!(probe(&id, [26, 0, 0, 4], 80, FanTopology::Single), None);
        let mut alias = gm();
        alias.system_product = "JIAOLONG".into();
        assert_eq!(probe(&alias, [26, 0, 0, 4], 80, dual), None);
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
        for m in 0..3 {
            assert_eq!(Command::Mode(m).apply(&s).unwrap().mode, m);
        }
    }
    #[test]
    fn standard_requires_model_modern_firmware_and_topology() {
        assert!(standard("GM5HG7A", 25, 80, true));
        assert!(!standard("GM5HG7A", 25, 79, true));
        assert!(!standard("GM5HG7A", 26, 80, true));
        assert!(!standard("PH6PG7x", 26, 80, true));
        assert!(!standard("GM6IX9B", 25, 80, false));
        assert_eq!(
            thermal("Intel Core Ultra 9 285HX", Some(10)),
            Some(Thermal::Offset(105))
        );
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
    fn q58_startup_combines_gpu_fans_and_ec_before_projection() {
        use FanTopology::{Dual, Unknown};
        let latched = ModeEvidence([129, 0, 0, 131, 0, 0, 64, 0, 0, 128, 64]);
        let unlatched = ModeEvidence([0, 0, 16, 0, 0, 0, 64, 0, 0, 128, 64]);
        let custom = ModeEvidence([129, 16, 16, 131, 0, 0, 65, 8, 0, 128, 64]);
        let mixed = ModeEvidence([0, 160, 16, 0, 0, 0, 65, 0, 0, 128, 64]);
        for (bytes, fans, grant) in [
            (0, Dual, false),
            (0, Unknown, false),
            (80, Unknown, false),
            (80, Dual, true),
        ] {
            let (standard, tuning) = grants(&gm(), [16, 0, 0xa1, 0x94], None, bytes, fans);
            assert_eq!((standard, tuning), (grant, false));
            let decide = |image| {
                initial_mode_decision(
                    Some(image),
                    standard,
                    || true,
                    standard,
                    || Some(image),
                    || panic!("no fallback on contradictory image"),
                )
            };
            let observed = decide(latched).unwrap();
            assert_eq!(observed, InitialMode::Observed(1));
            let route = (bytes != 0).then_some(Route::Hybrid);
            let s = projection::project(
                &observed.project(0),
                Facts {
                    selected: route,
                    running: route,
                    hot_paths: route.map(|_| 0),
                    fans: Some(fans),
                    ..Default::default()
                },
            )
            .unwrap();
            assert!(s.valid() && s.switching.writable == 0 && s.book.turbo.is_none());
            if !grant {
                assert!(!Command::Mode(1).candidate_for(&s));
            }
            for (image, result) in [
                (unlatched, InitialMode::Observed(1)),
                (custom, InitialMode::Observed(3)),
                (mixed, InitialMode::MixedCustom),
            ] {
                let actual = decide(image).unwrap();
                if grant {
                    assert_eq!(actual, result);
                } else {
                    assert!(matches!(actual, InitialMode::Restricted(_)));
                }
            }
        }
    }
    #[test]
    fn q58_short_read_does_not_replace_required_or_changed_evidence() {
        let decide = |standard, short| {
            initial_mode_decision(
                None,
                standard,
                || true,
                false,
                || panic!(),
                || {
                    assert!(!standard);
                    short
                },
            )
        };
        assert_eq!(
            decide(true, Some([0, 0])),
            Ok(InitialMode::Restricted(ModeGap::Incomplete))
        );
        assert_eq!(decide(false, Some([0, 0])), Ok(InitialMode::Observed(1)));
        assert_eq!(
            decide(false, None),
            Ok(InitialMode::Restricted(ModeGap::LegacyUnreadable))
        );
        assert_eq!(
            decide(false, Some([255, 0])),
            Ok(InitialMode::Restricted(ModeGap::LegacyConflict))
        );
        assert!(
            initial_mode_decision(None, false, || false, false, || panic!(), || panic!()).is_err()
        );
        let mixed = ModeEvidence([0, 160, 16, 0, 0, 0, 65, 0, 0, 128, 64]);
        assert!(
            initial_mode_decision(Some(mixed), true, || false, true, || panic!(), || panic!())
                .is_err()
        );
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
            Demand::CPU_TEMP | Demand::CPU_METRICS | Demand::BATTERY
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
            assert_eq!(fan_topology(second, None), FanTopology::Unknown);
        }
        assert_eq!(fan_topology(Some(500), None), FanTopology::Dual);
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
        assert!(!grants(&gm(), [25, 0, 0, 0], Some("GM5HG7A"), 80, s.fans).0);
        assert!(!grants(&gm(), [25, 0, 0, 0], Some("GM5HG7A"), 0, FanTopology::Dual).0);
    }
    #[test]
    fn pure_observation_boundaries() {
        assert_eq!(mode([0xe1, 1]), Ok(0));
        assert_eq!(mode([0, 0]), Ok(1));
        assert_eq!(mode([16, 0]), Ok(2));
        assert!(mode([255, 0]).is_err());
        assert!(thermal("unknown", Some(90)).is_none() && fan_table(None).is_none());
        let f = Facts {
            fans: Some(FanTopology::Dual),
            selected: Some(Route::Hybrid),
            running: Some(Route::Hybrid),
            hot_paths: Some(0),
            limits: limits(None, None),
            ..Default::default()
        };
        let s = projection::project(&base(1, 0), f).unwrap();
        assert!(s.valid() && s.book.turbo.is_none() && s.percent.is_none() && s.refresh == 0);
    }
}

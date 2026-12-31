//! Raw observations remain separate from the v15 representation. Never
//! synthesize topology, TGP or a charge threshold to fill a mandatory field.
use crate::commands::Route;
use openme_model::{MonochromeLevels, ZoneSupport};
use openme_protocol::*;
use openrevo_core::system::model_engine::{FactorySpecs, LightingContract};

pub use openme_protocol::ChargeRoute as Battery;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Limits {
    pub turbo: Option<[u8; 3]>,
    pub ceilings: Option<[i32; 3]>,
    pub tgp: Option<(u16, u16)>,
}
impl Limits {
    pub fn from_factory(spec: &FactorySpecs, ceilings: Option<[i32; 3]>) -> Self {
        let p = &spec.turbo;
        let turbo = if p.pl1 > 0 && p.pl1 <= p.pl2 && p.pl2 <= p.pl4 && p.pl4 <= 255 {
            Some([p.pl1 as u8, p.pl2 as u8, p.pl4 as u8])
        } else {
            None
        };
        let tgp = (spec.base_tgp > 0 && spec.base_tgp <= 255 && spec.max_db <= 255)
            .then_some((spec.base_tgp, spec.max_db));
        Self {
            turbo,
            ceilings: ceilings.filter(|[a, b, c]| *a > 0 && a <= b && b <= c),
            tgp,
        }
    }
}

pub fn lighting(
    model: &LightingContract,
    maximum: Option<i32>,
    zones: [ZoneSupport; 3],
) -> Checked<LightingCapabilities> {
    use KeyboardCapability::*;
    let keyboard = match model.keyboard_type.as_str() {
        "4Zone" => FourZone,
        "SingleZone" => SingleZone,
        "PerKey" => PerKey,
        "White" | "MonochromeWhite" if maximum.is_some() => White,
        "None" => None,
        _ => Unknown,
    };
    let zone = |present, observed| {
        if present {
            observed
        } else {
            ZoneSupport::Absent
        }
    };
    let result = LightingCapabilities {
        keyboard,
        monochrome: maximum
            .filter(|_| keyboard == White)
            .map(|maximum| MonochromeLevels { maximum }),
        front: zone(model.has_coastline, zones[0]),
        hinge: zone(model.has_air_vent, zones[1]),
        logo: zone(model.has_logo, zones[2]),
    };
    result
        .valid()
        .then_some(result)
        .ok_or("invalid lighting evidence")
}

#[derive(Clone, Copy, Default)]
pub struct Facts {
    pub limits: Limits,
    pub battery: Battery,
    pub charge: Option<u8>,
    pub fans: Option<FanTopology>,
    pub panel_only: bool,
    pub selected: Option<Route>,
    pub running: Option<Route>,
    pub hot_paths: Option<u16>,
    pub writable: u8,
    pub igpu_lock: IgpuLock,
    pub soft_hot: bool,
    pub lights: Option<LightingCapabilities>,
}

/// The base supplies the rest of the authenticated state, not hardware defaults.
/// Retain Facts alongside it: v15 has no TGP or tri-state battery capability slot.
pub fn project(base: &Snapshot, f: Facts) -> Checked<Snapshot> {
    let mut s = base.clone();
    if s.declarative {
        s.native_modes = false;
        s.custom_slot = false;
    }
    s.fans = f.fans.unwrap_or(FanTopology::Unknown);
    if f.panel_only && (f.selected.is_some() || f.running.is_some() || f.hot_paths.is_some()) {
        return Err("panel observation cannot carry routes");
    }
    match (f.selected, f.running, f.hot_paths) {
        (Some(selected), Some(running), Some(paths)) => {
            s.gpu = selected as usize;
            s.prefs.running_gpu = running as usize;
            s.switching.paths = paths;
            s.switching.writable = f.writable;
            s.switching.igpu_lock = f.igpu_lock;
            s.switching.soft_hot = f.soft_hot;
        }
        (None, Some(running), Some(0))
            if f.writable == 0 && f.igpu_lock == IgpuLock::None && !f.soft_hot =>
        {
            s.gpu = running as usize;
            s.prefs.running_gpu = running as usize;
            s.switching = GpuSwitch {
                epoch: 1,
                status: GpuStatus::RunningOnly,
                ..Default::default()
            };
        }
        (None, None, None) if f.writable == 0 && f.igpu_lock == IgpuLock::None && !f.soft_hot => {
            // The v15 indices are inert until a fresh observation is confirmed.
            s.gpu = 0;
            s.prefs.running_gpu = 0;
            s.switching = GpuSwitch {
                epoch: 1,
                status: if f.panel_only {
                    GpuStatus::PanelOnly
                } else {
                    GpuStatus::Unconfirmed
                },
                ..Default::default()
            };
        }
        _ => return Err("inconsistent GPU evidence"),
    }
    if !s.switching.candidate_valid(s.gpu, s.prefs.running_gpu) {
        return Err("invalid GPU capability");
    }
    if s.panel_route
        .is_some_and(openme_protocol::PanelRoute::integrated)
    {
        s.switching = Default::default();
    }
    s.lighting = f.lights.unwrap_or_default();
    if s.declarative {
        let route = match s.charge.route {
            Battery::ExternalPlugin(slot) => Battery::ExternalPlugin(slot),
            Battery::LegacyBlocked => Battery::LegacyBlocked,
            _ => Battery::Unsupported,
        };
        s.charge = ChargeState::for_route(route);
    } else {
        s.charge.route = f.battery;
    }
    s.percent = f.charge.filter(|v| {
        matches!(v, 60 | 80 | 100) && !s.declarative && f.battery != Battery::Unsupported
    });
    s.book.turbo = f.limits.turbo.filter(|_| !s.tuning_read_only());
    if let Some(c) = f.limits.ceilings.filter(|_| s.book.turbo.is_some()) {
        s.book.ceilings = c;
    } else if base.book.turbo.is_some() || s.book.turbo.is_some() {
        return Err("power limits unknown");
    }
    if !s.valid() {
        return Err("hardware facts not representable by current protocol");
    }
    Ok(s)
}

#[test]
fn factory_lighting_and_locked_routes() {
    use openrevo_core::system::model_engine::PowerPreset;
    let preset = PowerPreset {
        pl1: 44,
        pl2: 63,
        pl4: 91,
        temp_offset: 0,
    };
    let mut spec = FactorySpecs {
        office: preset.clone(),
        balanced: preset.clone(),
        turbo: preset,
        base_tgp: 92,
        max_db: 18,
    };
    let limits = Limits::from_factory(&spec, Some([64, 88, 115]));
    assert_eq!(
        (limits.turbo, limits.tgp, limits.ceilings),
        (Some([44, 63, 91]), Some((92, 18)), Some([64, 88, 115]))
    );
    spec.turbo.pl2 = 0;
    spec.base_tgp = 0;
    assert_eq!(
        Limits::from_factory(&spec, Some([23, 0, 0])),
        Limits::default()
    );
    let model = LightingContract {
        keyboard_type: "MonochromeWhite".into(),
        backend: "EC".into(),
        target_pid: None,
        has_coastline: true,
        has_logo: false,
        has_air_vent: false,
    };
    let l = lighting(&model, Some(2), [ZoneSupport::Unknown; 3]).unwrap();
    assert!(l.white());
    assert_eq!(
        (l.front, l.hinge, l.logo),
        (
            ZoneSupport::Unknown,
            ZoneSupport::Absent,
            ZoneSupport::Absent
        )
    );
    assert_eq!(
        lighting(&model, None, [ZoneSupport::Unknown; 3])
            .unwrap()
            .keyboard,
        KeyboardCapability::Unknown
    );
    for mask in 0..=7 {
        let capability = GpuSwitch {
            writable: mask,
            igpu_lock: if mask == 6 {
                IgpuLock::Hard
            } else {
                IgpuLock::None
            },
            ..Default::default()
        };
        assert_eq!(capability.candidate_target(0), mask == 7);
        assert_eq!(capability.candidate_target(1), mask >= 6);
        assert_eq!(capability.candidate_target(2), mask >= 6);
    }
}

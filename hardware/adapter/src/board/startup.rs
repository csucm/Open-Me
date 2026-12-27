//! One read-only observation of an already active custom mode. No editor,
//! ownership of a previous GPU write, or restore authority is acquired here.
use super::{ec, fans, observed, FixedGpuState, ModeEvidence, Physical, Thermal};
use openme_core_domain::Settings;
use openme_model::{
    baseline::{GpuRange, LimitsSample},
    CustomTargets,
};
use openme_protocol::{GpuPower, Snapshot, Tuning};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Sample {
    cpu: Option<[u8; 4]>,
    gpu: Option<[u8; 4]>,
    factory: Option<[u8; 9]>,
    curve: Option<[u8; 96]>,
}

impl Sample {
    fn read(discrete: bool, curve: bool) -> Self {
        Self {
            cpu: observed([
                ec::ADDR_CUSTOM_PL1,
                ec::ADDR_CUSTOM_PL2,
                ec::ADDR_CUSTOM_PL4,
                ec::ADDR_CUSTOM_TCC,
            ]),
            gpu: discrete
                .then(|| {
                    observed([
                        ec::ADDR_DB_CTRL1,
                        ec::ADDR_TGP_OFFSET,
                        ec::ADDR_DB_FLAG1,
                        ec::ADDR_DB_WATTS1,
                    ])
                })
                .flatten(),
            factory: observed([
                ec::ADDR_TURBO_PL1,
                ec::ADDR_TURBO_PL2,
                ec::ADDR_TURBO_PL4,
                ec::ADDR_OFFICE_PL1,
                ec::ADDR_OFFICE_PL2,
                ec::ADDR_OFFICE_PL4,
                ec::ADDR_BALANCE_PL1,
                ec::ADDR_BALANCE_PL2,
                ec::ADDR_BALANCE_PL4,
            ]),
            curve: curve
                .then(|| observed(std::array::from_fn(|i| 3840 + i as u16)))
                .flatten(),
        }
    }
}

impl Physical {
    pub(super) fn live_targets(
        &self,
        s: &Snapshot,
        row: Option<&crate::storage::CustomRestore>,
        mode: Option<ModeEvidence>,
    ) -> (CustomTargets, bool) {
        let p = &self.platform;
        let Some(mode) = mode else {
            return (CustomTargets::default(), false);
        };
        if mode.startup(p.standard_modes) != Some(3) || !self.same() {
            return (CustomTargets::default(), false);
        }
        let device = if s.tuning_access().discrete && self.gpu_power_platform() {
            (p.device_state)()
                .map(|v| v.0)
                .filter(|_| (p.startup_4070)())
        } else {
            None
        };
        let curve = device.is_some() && self.compatible_fans() && mode.0[7] & 128 != 0;
        let read = || Sample::read(device.is_some(), curve);
        let a = read();
        let mut b = read();
        if !self.same() || (p.current_mode)().map(ModeEvidence::masks) != Some(mode.masks()) {
            return (CustomTargets::default(), false);
        }
        if device.is_some_and(|id| (p.device_state)().map(|v| v.0) != Some(id)) {
            b.gpu = None;
        }
        let live = targets(mode, a, b, p.thermal, self.store.committed().as_ref());
        let matched = a == b
            && row.is_some_and(|row| {
                let Some([pl1, pl2, pl4, tcc]) = a.cpu else {
                    return false;
                };
                let thermal = match row.thermal {
                    openme_protocol::CpuThermal::Keep => true,
                    openme_protocol::CpuThermal::Factory => {
                        p.thermal.is_some_and(|t| t.decode(tcc) == Ok(None))
                    }
                    openme_protocol::CpuThermal::Target(n) => {
                        p.thermal.is_some_and(|t| t.decode(tcc) == Ok(Some(n)))
                    }
                };
                let gpu = match row.gpu {
                    GpuPower::Keep => true,
                    GpuPower::Base => live.tgp == Some(115),
                    GpuPower::Dynamic(n) => {
                        live.tgp == Some(115 + u16::from(n)) && mode.0[1] & 16 == 0
                    }
                    GpuPower::Super => live.tgp == Some(140) && mode.0[1] & 16 != 0,
                };
                let mut t = row.tuning;
                t.custom_fans = row.curve;
                thermal
                    && gpu
                    && t.values[..3] == [pl1, pl2, pl4].map(i32::from)
                    && fans_match(mode, a, t)
            });
        (live, matched)
    }
}

fn targets(
    mode: ModeEvidence,
    a: Sample,
    b: Sample,
    thermal: Option<Thermal>,
    saved: Option<&Settings>,
) -> CustomTargets {
    let mut result = CustomTargets::default();
    if mode.startup(true) != Some(3) {
        return result;
    }
    if let Some([x, y, z, _]) = a.cpu.filter(|_| a.cpu == b.cpu) {
        if matches!(LimitsSample::classify([x, y, z]), LimitsSample::Observed(_)) {
            result.pl1 = Some(x);
        }
    }
    let applied = a
        .gpu
        .filter(|_| a.gpu == b.gpu)
        .and_then(FixedGpuState::decode)
        .and_then(FixedGpuState::applied_boost);
    let (power, boost) = match (mode.0[1] & 0x10 != 0, applied) {
        (false, Some(0)) => (GpuPower::Base, 0),
        (false, Some(w)) => (GpuPower::Dynamic(w), w),
        (true, Some(GpuPower::MAX_BOOST)) => (GpuPower::Super, GpuPower::MAX_BOOST),
        _ => return result,
    };
    result.tgp = Some(u16::from(GpuPower::FIXED_BASE) + u16::from(boost));
    if a == b && result.pl1.is_some() {
        result.matched_name =
            saved.and_then(|settings| match_name(settings, mode, a, thermal?, power));
    }
    result
}

fn match_name(
    settings: &Settings,
    mode: ModeEvidence,
    sample: Sample,
    thermal: Thermal,
    power: GpuPower,
) -> Option<String> {
    let [a, b, c, d, e, f, g, h, i] = sample.factory?;
    let gpu = GpuRange {
        floor: GpuPower::FIXED_BASE,
        base_max: GpuPower::FIXED_BASE,
        boost_max: GpuPower::MAX_BOOST,
        configurable_base: false,
        base: None,
        boost: None,
    };
    let mut book = settings.book.observed_catalogue(
        [a, b, c],
        LimitsSample::classify([d, e, f]),
        LimitsSample::classify([g, h, i]),
        gpu,
    )?;
    let [x, y, z, tcc] = sample.cpu?;
    let temp = thermal.decode(tcc).ok()?;
    let matches = |t: Tuning| {
        if t.values[..3] != [x, y, z].map(i32::from)
            || t.values[6..8] != [0, 0]
            || GpuPower::from_tuning(&t) != Some(power)
            || temp.map(i32::from) != t.temp_limit.then_some(t.values[3])
        {
            return false;
        }
        fans_match(mode, sample, t)
    };
    let mut name = None;
    for (item, &stored) in settings.book.items.iter().zip(&settings.presets) {
        book.active.clone_from(&item.id);
        if matches(book.project_saved(stored)) {
            if name.is_some() {
                return None;
            }
            name = Some(item.name.clone());
        }
    }
    name
}

fn fans_match(mode: ModeEvidence, sample: Sample, t: Tuning) -> bool {
    if mode.0[3]
        != (128
            | if t.smooth {
                (t.values[8] / 100) as u8
            } else {
                1
            })
        || t.custom_fans != (mode.0[7] & 128 != 0)
    {
        return false;
    }
    if !t.custom_fans {
        return true;
    }
    let mut table = [0; 96];
    for (points, row) in t.fans.iter().zip(table.chunks_exact_mut(48)) {
        if crate::session::curve(&crate::commands::curve(*points), row).is_err() {
            return false;
        }
    }
    sample.curve == Some(fans::encode(table))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUSTOM: ModeEvidence = ModeEvidence([129, 16, 16, 131, 0, 0, 65, 8, 0, 128, 64]);
    const BALANCE: Sample = Sample {
        cpu: Some([75, 75, 200, 133]),
        gpu: Some([7, 0, 255, 25]),
        factory: Some([140, 165, 250, 45, 45, 200, 75, 75, 200]),
        curve: None,
    };
    fn read(mode: ModeEvidence, a: Sample, b: Sample, saved: &Settings) -> CustomTargets {
        targets(mode, a, b, Some(Thermal::Offset(100)), Some(saved))
    }
    #[test]
    fn startup_custom_matches_only_a_unique_complete_preset() {
        let mut saved = Settings::default();
        let result = read(CUSTOM, BALANCE, BALANCE, &saved);
        assert_eq!((result.pl1, result.tgp), (Some(75), Some(140)));
        assert_eq!(result.matched_name.as_deref(), Some("均衡电竞"));
        let mut altered = BALANCE;
        altered.cpu = Some([75, 75, 200, 134]);
        assert_eq!(read(CUSTOM, altered, altered, &saved).matched_name, None);
        saved.book.project_turbo(Some([140, 165, 250]), None);
        let mut other = saved.presets[1];
        other.values = [75, 75, 200, 95, 115, 25, 0, 0, 300];
        other.temp_limit = true;
        other.custom_fans = false;
        other.smooth = true;
        other.turbo = true;
        other.boost = false;
        assert!(saved.book.create("重复方案", other));
        saved.presets.push(other);
        assert_eq!(read(CUSTOM, BALANCE, BALANCE, &saved).matched_name, None);
    }
    #[test]
    fn startup_custom_rejects_drift_and_never_infers_missing_watts() {
        let saved = Settings::default();
        let mut mode = CUSTOM;
        mode.0[6] = 64;
        assert_eq!(
            read(mode, BALANCE, BALANCE, &saved),
            CustomTargets::default()
        );
        for cpu in [
            None,
            Some([0; 4]),
            Some([80, 75, 200, 133]),
            Some([65, 75, 200, 133]),
        ] {
            let b = Sample { cpu, ..BALANCE };
            let v = read(CUSTOM, BALANCE, b, &saved);
            assert_eq!((v.pl1, v.tgp, v.matched_name), (None, Some(140), None));
        }
        for gpu in [
            None,
            Some([0; 4]),
            Some([0, 0, 255, 0]),
            Some([2, 0, 255, 25]),
            Some([7, 0, 255, 10]),
            Some([7, 1, 255, 25]),
        ] {
            let a = Sample { gpu, ..BALANCE };
            let v = read(CUSTOM, a, a, &saved);
            assert_eq!((v.pl1, v.tgp, v.matched_name), (Some(75), None, None));
        }
        mode = CUSTOM;
        mode.0[1] = 0;
        for gpu in [[0; 4], [0, 0, 255, 0], [2, 0, 255, 25]] {
            let a = Sample {
                gpu: Some(gpu),
                ..BALANCE
            };
            assert_eq!(read(mode, a, a, &saved).tgp, None);
        }
        for (gpu, watts) in [
            ([5, 0, 255, 0], 115),
            ([7, 0, 255, 15], 130),
            ([7, 0, 255, 25], 140),
        ] {
            let a = Sample {
                gpu: Some(gpu),
                ..BALANCE
            };
            let v = read(mode, a, a, &saved);
            assert_eq!((v.tgp, v.matched_name), (Some(watts), None));
        }
    }
}

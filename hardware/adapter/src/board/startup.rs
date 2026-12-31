//! One read-only observation of an already active custom mode. No editor,
//! ownership of a previous GPU write, or restore authority is acquired here.
use super::{ec, fans, observed, ModeEvidence, Physical, Thermal};
use crate::control::Bank;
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
        if mode.startup(p.native_modes) != Some(3) || !self.native_switch() {
            return (CustomTargets::default(), false);
        }
        // A name, EC image or cached measurement never grants GPU ownership.
        // Use the device already bound to this transaction, without waking it.
        let device = self
            .owned_gpu
            .get()
            .filter(|_| {
                s.tuning_access().discrete
                    && s.switching.status.confirmed()
                    && self.gpu_power_platform()
                    && (p.tuning_route)() == p.route
            })
            .and_then(|owner| Some((owner, (p.device_state)()?.0)));
        let firmware = self.firmware_fans();
        let curve = mode.0[7] & 128 != 0 && self.local_fan_bank();
        let read = || Sample::read(device.is_some(), curve);
        let a = read();
        let b = read();
        if !self.native_switch()
            || (p.current_mode)().map(ModeEvidence::masks) != Some(mode.masks())
        {
            return (CustomTargets::default(), false);
        }
        let power = device.and_then(|(owner, id)| {
            if !self.gpu_device(id, true) || (p.tuning_route)() != p.route {
                return None;
            }
            observed_power(owner, id, mode, a, b)
        });
        let live = targets(
            mode,
            a,
            b,
            p.thermal,
            self.store.committed().as_ref(),
            power,
            firmware,
        );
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
                let gpu = if row.gpu == GpuPower::Keep {
                    self.owned_gpu.get().is_none() && row.tuning.offsets().is_none()
                } else {
                    power == Some(row.gpu.as_ranged())
                        && row.gpu.matches_tuning(&row.tuning)
                        && device.is_some_and(|(owner, _)| owner.for_plan(row.gpu))
                };
                let mut t = row.tuning;
                t.custom_fans = row.curve;
                thermal
                    && gpu
                    && t.values[..3] == [pl1, pl2, pl4].map(i32::from)
                    && fans_match(mode, a, t, firmware)
            });
        (live, matched)
    }
}

fn observed_power(
    owner: crate::control::tuning::OwnedGpu,
    id: u64,
    mode: ModeEvidence,
    a: Sample,
    b: Sample,
) -> Option<GpuPower> {
    let image = a.gpu.filter(|_| a.gpu == b.gpu)?;
    owner.observed_plan(id, image, mode.0[1] & 16 != 0)
}

fn targets(
    mode: ModeEvidence,
    a: Sample,
    b: Sample,
    thermal: Option<Thermal>,
    saved: Option<&Settings>,
    power: Option<GpuPower>,
    firmware: bool,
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
    let Some(power) = power else { return result };
    result.tgp = power
        .target()
        .map(|(base, boost)| u16::from(base) + u16::from(boost));
    if a == b && result.pl1.is_some() {
        result.matched_name =
            saved.and_then(|settings| match_name(settings, mode, a, thermal?, power, firmware));
    }
    result
}

fn match_name(
    settings: &Settings,
    mode: ModeEvidence,
    sample: Sample,
    thermal: Thermal,
    power: GpuPower,
    firmware: bool,
) -> Option<String> {
    let [a, b, c, d, e, f, g, h, i] = sample.factory?;
    let [floor, base_max, boost_max] = power.envelope()?;
    let gpu = GpuRange {
        floor,
        base_max,
        boost_max,
        configurable_base: floor < base_max,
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
            || gpu.plan(&t) != Some(power)
            || temp.map(i32::from) != t.temp_limit.then_some(t.values[3])
        {
            return false;
        }
        fans_match(mode, sample, t, firmware)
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

fn fans_match(mode: ModeEvidence, sample: Sample, t: Tuning, firmware: bool) -> bool {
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
    let Ok(table) = crate::session::dual_curve(
        &crate::commands::curve(t.fans[0]),
        &crate::commands::curve(t.fans[1]),
    ) else {
        return false;
    };
    mode.0[8] == 4 && sample.curve == Some(table) && (!firmware || fans::ready(mode, &table))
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
    fn owner(range: [u8; 3], image: [u8; 4]) -> crate::control::tuning::OwnedGpu {
        serde_json::from_value(serde_json::json!({
            "id":1,"envelope":range,"original":[0,0,0,0],"last":image,"pending":image
        }))
        .unwrap()
    }
    fn read(mode: ModeEvidence, a: Sample, b: Sample, saved: &Settings) -> CustomTargets {
        let power = observed_power(
            owner([115, 115, 25], a.gpu.unwrap_or_default()),
            1,
            mode,
            a,
            b,
        );
        targets(
            mode,
            a,
            b,
            Some(Thermal::Offset(100)),
            Some(saved),
            power,
            false,
        )
    }
    #[test]
    fn r31_startup_power_requires_a_settled_owner_and_exact_split() {
        let image = [7, 50, 255, 15];
        let a = Sample {
            gpu: Some(image),
            ..BALANCE
        };
        let o = owner([50, 100, 15], image);
        let power = observed_power(o, 1, CUSTOM, a, a).unwrap();
        assert_eq!(power.target(), Some((100, 15)));
        assert_eq!(power.envelope(), Some([50, 100, 15]));
        let settings = Settings::default();
        let view = |plan| {
            targets(
                CUSTOM,
                a,
                a,
                Some(Thermal::Offset(100)),
                Some(&settings),
                plan,
                false,
            )
        };
        assert_eq!(view(Some(power)).tgp, Some(115));
        assert_eq!(view(Some(power)).matched_name.as_deref(), Some("均衡电竞"));
        assert_eq!(view(None).pl1, Some(75));
        assert_eq!(view(None).tgp, None);
        assert_eq!(view(None).matched_name, None);
        assert_eq!(observed_power(o, 2, CUSTOM, a, a), None);
        assert_eq!(observed_power(o, 1, CUSTOM, a, BALANCE), None);
        assert_eq!(
            observed_power(owner([50, 99, 15], image), 1, CUSTOM, a, a),
            None
        );
        assert_eq!(
            observed_power(owner([50, 100, 25], image), 1, CUSTOM, a, a),
            None
        );
        let same_total = GpuPower::Ranged {
            floor: 50,
            maximum: 100,
            allowance: 25,
            base: 90,
            boost: 25,
            super_perf: true,
        };
        assert!(!o.for_plan(same_total));
        let mut normal = CUSTOM;
        normal.0[1] &= !16;
        let dynamic = observed_power(o, 1, normal, a, a).unwrap();
        assert!(!dynamic.is_super());
        let mut saved = Tuning::preset(1);
        saved.values[4..8].copy_from_slice(&[100, 15, 0, 0]);
        saved.turbo = false;
        saved.boost = true;
        assert!(dynamic.matches_tuning(&saved) && !power.matches_tuning(&saved));
        assert!(o.retained_for(&saved));
        saved.values[4] -= 1;
        assert!(!o.retained_for(&saved));
        assert_ne!(dynamic, power);
        let drift = Sample {
            gpu: Some([7, 40, 255, 25]),
            ..a
        };
        assert_eq!(observed_power(o, 1, CUSTOM, drift, drift), None);
        let unlatched = Sample {
            gpu: Some([0, 0, 255, 0]),
            ..a
        };
        assert_eq!(observed_power(o, 1, CUSTOM, unlatched, unlatched), None);
    }
    #[test]
    fn r31_startup_curve_uses_the_confirmed_bank_encoding() {
        let mut mode = CUSTOM;
        mode.0[7] |= 128;
        mode.0[8] = 4;
        let mut t = Tuning::preset(2);
        t.fans = [[10, 20, 30, 40, 50, 60, 70, 100]; 2];
        t.custom_fans = true;
        t.smooth = true;
        t.values[8] = 300;
        let mut table = [0; 96];
        for (points, row) in t.fans.iter().zip(table.chunks_exact_mut(48)) {
            crate::session::curve(&crate::commands::curve(*points), row).unwrap();
        }
        let encoded = fans::encode(table);
        assert_ne!(encoded, table);
        assert_eq!(encoded[93..], [200; 3]);
        for firmware in [false, true] {
            let mut image = Sample {
                gpu: None,
                curve: Some(encoded),
                ..BALANCE
            };
            assert!(fans_match(mode, image, t, firmware));
            image.curve = Some(table);
            assert!(!fans_match(mode, image, t, firmware));
        }
        assert!(!fans_match(mode, BALANCE, t, false));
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

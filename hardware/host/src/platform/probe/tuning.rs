//! A read is a pair of complete, checked observations on the resident actor.
//! No polling, firmware mutation or persistent identifiers in the response.
use super::{ec, hal, online, read, still_native, thermal, ModelProfile, Thermal};
use hardware_adapter::board::FixedGpuState;
use openme_model::baseline::*;
use openrevo_readonly::gpu_capabilities::Capabilities;

#[derive(PartialEq, Eq)]
struct Sample {
    mode: [u8; 9],
    limits: [u8; 8],
    factory_limits: [u8; 6],
    gpu: [u8; 4],
    power: u8,
    fans: [u8; 96],
    ac: Option<bool>,
    indicators: [u8; 2],
}
fn capture() -> Option<Sample> {
    let mode = read([1857, 1990, 1798, 1989, 1873, 1963, 1115, 1927, 1895])?;
    let limits = read([
        ec::ADDR_CUSTOM_PL1,
        ec::ADDR_CUSTOM_PL2,
        ec::ADDR_CUSTOM_PL4,
        ec::ADDR_CUSTOM_TCC,
        ec::ADDR_TURBO_PL1,
        ec::ADDR_TURBO_PL2,
        ec::ADDR_TURBO_PL4,
        ec::ADDR_TURBO_TCC,
    ])?;
    let factory_limits = read([
        ec::ADDR_OFFICE_PL1,
        ec::ADDR_OFFICE_PL2,
        ec::ADDR_OFFICE_PL4,
        ec::ADDR_BALANCE_PL1,
        ec::ADDR_BALANCE_PL2,
        ec::ADDR_BALANCE_PL4,
    ])?;
    let gpu = read([1859, 1860, 1861, 1862])?;
    let [power] = read([1996])?;
    let fans = read(std::array::from_fn(|i| 3840 + i as u16))?;
    let indicators = read([1830, 1831])?;
    Some(Sample {
        mode,
        limits,
        factory_limits,
        gpu,
        power,
        fans,
        ac: online(),
        indicators,
    })
}

fn shape(table: &[u8; 96]) -> bool {
    table.chunks_exact(48).all(|row| {
        let (temps, duty) = row.split_at(32);
        duty[0] == 0
            && duty[15] > 0
            && duty.iter().all(|&d| d <= 200)
            && duty.windows(2).all(|p| p[0] <= p[1])
            && temps.chunks_exact(16).all(|t| {
                t.iter().any(|v| (1..=110).contains(v))
                    && t.iter().all(|&v| v <= 110 || v == 255)
                    && t.windows(2).all(|p| p[0] <= p[1])
            })
    })
}

pub(super) fn trusted(f: &super::FanTableData) -> bool {
    shape(&hardware_adapter::board::flatten(f))
        && f.cpu_duty
            .iter()
            .chain(&f.gpu_duty)
            .all(|&d| d <= f.max_duty)
}
impl Sample {
    fn evidence(&self, device: Option<u64>) -> hardware_adapter::board::Evidence {
        let [ap, latch, custom, isolated, clamp, index, silent, ramp, trigger] = self.mode;
        let [x, y] = self.indicators;
        hardware_adapter::board::Evidence {
            mode: super::ModeEvidence([
                ap, clamp, index, ramp, trigger, silent, custom, isolated, latch, x, y,
            ]),
            gpu: self.gpu,
            limits: self.limits,
            power: self.power,
            fans: self.fans,
            device,
        }
    }
}
fn tables(profile: Option<&ModelProfile>, current: &[u8; 96]) -> Tables {
    let Some(m) = profile.filter(|m| !m.is_inferred) else {
        return Tables::NoProfile;
    };
    let Some(t) = &m.fan_tables else {
        return Tables::MissingFactory;
    };
    let mut matched = false;
    for item in [&t.office, &t.balanced, &t.turbo] {
        let Some(f) = item else {
            return Tables::MissingFactory;
        };
        let bytes = hardware_adapter::board::flatten(f);
        if !trusted(f) {
            return Tables::MissingFactory;
        }
        matched |= bytes == *current;
    }
    if matched {
        Tables::MatchesFactory
    } else {
        Tables::ProfileOnly
    }
}

fn gpu_range([ctrl, off, flag, db]: [u8; 4], caps: Capabilities) -> Option<GpuRange> {
    if !caps.supported {
        return None;
    }
    let floor = u8::try_from(caps.floor_watts).ok()?;
    let base_max = u8::try_from(caps.base_max_watts).ok()?;
    let boost_max = u8::try_from(caps.boost_max_watts).ok()?;
    // The fixed-base contract has a stricter decoder than the generic
    // read-only range. Never infer applied watts from the handshake alone.
    if !caps.configurable_base
        && floor == GpuPower::FIXED_BASE
        && base_max == GpuPower::FIXED_BASE
        && boost_max == GpuPower::MAX_BOOST
    {
        let boost =
            FixedGpuState::decode([ctrl, off, flag, db]).and_then(FixedGpuState::applied_boost);
        return Some(GpuRange {
            floor,
            base_max,
            boost_max,
            configurable_base: false,
            base: boost.map(|_| base_max),
            boost,
        });
    }
    let known = flag == 255 && ctrl & 5 == 5;
    let base = if caps.configurable_base {
        floor.checked_add(off)
    } else {
        Some(base_max)
    };
    let boost = if ctrl & 2 == 0 {
        Some(0)
    } else {
        (5..=boost_max).contains(&db).then_some(db)
    };
    let range = GpuRange {
        floor,
        base_max,
        boost_max,
        configurable_base: caps.configurable_base,
        base: base.filter(|&v| known && v <= base_max),
        boost: boost.filter(|_| known),
    };
    range.valid().then_some(range)
}

fn observe(s: &Sample, cpu: &str, model: Option<&ModelProfile>, gpu: GpuSample) -> Observation {
    let [a, b, c, raw, x, y, z, factory] = s.limits;
    let [ap, latch, custom, isolated, clamp, index, silent, ramp, trigger] = s.mode;
    let supply = match s.ac {
        _ if s.power == 255 => Supply::Unknown,
        Some(false) => Supply::Battery,
        Some(true) if s.power & 0x3e == 0 || s.power & 1 != 0 => Supply::AcWithAdapterBit,
        Some(true) => Supply::AdapterUnconfirmed,
        None => Supply::Unknown,
    };
    let value = raw & 127;
    let temperature = match thermal(cpu, Some(factory)) {
        None => Temperature::Unverified,
        Some(_) if raw & 128 == 0 => Temperature::Disabled,
        Some(enc) => match enc {
            Thermal::Literal => Some(value),
            Thermal::Offset(max) => max.checked_sub(value).filter(|_| value <= 30),
        }
        .filter(|t| (80..=100).contains(t))
        .map_or(Temperature::Unverified, Temperature::Target),
    };
    let known = matches!(latch, 0 | 4)
        && matches!(custom, 64 | 65)
        && ap != 255
        && isolated != 255
        && clamp != 255
        && index != 255
        && trigger != 255
        && silent <= 1;
    let [o1, o2, o4, b1, b2, b4] = s.factory_limits;
    let state = Observation {
        gpu_power_ready: false,
        office: LimitsSample::classify([o1, o2, o4]),
        balance: LimitsSample::classify([b1, b2, b4]),
        custom: LimitsSample::classify([a, b, c]),
        turbo: LimitsSample::classify([x, y, z]),
        temperature,
        supply,
        fan_shape_valid: shape(&s.fans),
        tables: tables(model, &s.fans),
        gpu,
        custom_active: known.then_some(custom == 65),
        isolated: known.then_some(isolated & 128 != 0),
        forced: known.then_some(clamp & ec::FAN_BOOST_CLAMP_BIT != 0),
        ramp_ms: (known && ramp & 128 != 0 && ramp & 127 != 0)
            .then_some(u16::from(ramp & 127) * 100),
        standard: false,
        classic_turbo: known && s.evidence(None).mode.classic_turbo(),
        intel_offset: matches!(thermal(cpu, Some(factory)), Some(Thermal::Offset(_))),
        keep_safe: raw & 128 == 0,
        table_ready: known && latch == 4,
    };
    eprintln!(
        "tuning.read supply={supply:?} tables={:?} shape={} zero={} classic_turbo={}",
        state.tables,
        state.fan_shape_valid,
        state.custom == LimitsSample::Uninitialized,
        state.classic_turbo
    );
    state
}

#[derive(Default)]
struct CapabilityCache(Option<(u64, u64, Capabilities)>);
impl CapabilityCache {
    fn get(
        &mut self,
        device: u64,
        epoch: u64,
        force: bool,
        probe: impl FnOnce() -> Capabilities,
    ) -> (Capabilities, bool) {
        if let Some((id, version, c)) = &self.0 {
            if !force && (*id, *version) == (device, epoch) {
                return (c.clone(), false);
            }
        }
        let caps = probe();
        // A transient failed probe can retain only the editing limits for
        // this one adapter/epoch. Never present it as a successful probe.
        if caps.supported {
            self.0 = Some((device, epoch, caps.clone()));
        } else if !self
            .0
            .as_ref()
            .is_some_and(|(key, gen, _)| (*key, *gen) == (device, epoch))
        {
            self.0 = None;
        }
        (caps, true)
    }
}

fn sample(
    eligible: bool,
    discrete_allowed: bool,
    same: impl Fn() -> bool,
    take: impl Fn() -> Option<Sample>,
    power: impl Fn() -> Option<(u64, bool)>,
    probe: impl FnOnce() -> Capabilities,
    cache: &mut CapabilityCache,
    epoch: u64,
    force: bool,
    cpu: &str,
    profile: Option<&ModelProfile>,
) -> std::result::Result<Observation, ReadFailure> {
    use ReadFailure::*;
    if !eligible {
        return Err(Unsupported);
    }
    if !same() {
        return Err(Changed);
    }
    let initial = discrete_allowed.then(&power).flatten();
    let initial_d3 = matches!(initial, Some((_, false)));
    let mut observed_d0 = matches!(initial, Some((_, true)));
    let mut last_d0 = observed_d0;
    // A power transition is expected. Only adapter identity must remain stable.
    let mut check = || {
        if !same() {
            return Err(Changed);
        }
        if let Some((id, _)) = initial {
            let (key, awake) = power().ok_or(Changed)?;
            if key != id {
                return Err(Changed);
            }
            observed_d0 |= awake;
            last_d0 = awake;
        }
        Ok(())
    };
    // Only a foreground tuning request with an authorized, unique device
    // may load NVML. A D3 adapter can wake here. Recheck identity on both
    // sides, never retry or wake it just to paint a frame or save an edit.
    let (caps, probe_attempted) = if let Some((id, _)) = initial {
        check()?;
        let (caps, miss) = cache.get(id, epoch, force, probe);
        if miss {
            check()?;
        }
        (Some(caps), miss)
    } else {
        (None, false)
    };
    let first = take().ok_or(Incomplete)?;
    check()?;
    let second = take().ok_or(Incomplete)?;
    check()?;
    if first != second {
        return Err(Changed);
    }
    let caps_supported = caps.as_ref().is_some_and(|c| c.supported);
    eprintln!("tuning.read phase=probe probe_attempted={probe_attempted} initial_d3={initial_d3} caps_supported={caps_supported} observed_d0={observed_d0}");
    let range = caps.and_then(|c| gpu_range(first.gpu, c)).or_else(|| {
        let (id, _) = initial?;
        let (key, stamp, old) = cache.0.as_ref()?;
        if (*key, *stamp) != (id, epoch) {
            return None;
        }
        gpu_range(first.gpu, old.clone())
    });
    let gpu = match range {
        Some(g) if last_d0 && probe_attempted && caps_supported => GpuSample::Awake(g),
        Some(g) => GpuSample::Cached(GpuRange {
            base: None,
            boost: None,
            ..g
        }),
        None if initial_d3 && !last_d0 => GpuSample::Sleeping,
        None => GpuSample::Unavailable,
    };
    let mut obs = observe(&first, cpu, profile, gpu);
    // Only the fresh, identity-checked probe can yield Awake. The board
    // still verifies its platform, live adapter and EC state independently.
    obs.gpu_power_ready = obs.fixed_gpu()
        && FixedGpuState::decode(first.gpu).is_some()
        && cache.0.as_ref().is_some_and(|(id, version, caps)| {
            Some(*id) == initial.map(|v| v.0)
                && *version == epoch
                && caps
                    .name
                    .trim()
                    .eq_ignore_ascii_case("NVIDIA GeForce RTX 4070 Laptop GPU")
        });
    Ok(obs)
}

pub(super) fn reader(
    control: [u8; 4],
    bytes: usize,
    cpu: String,
    profile: Option<ModelProfile>,
) -> Box<dyn Fn(u64, bool, u64, bool) -> (TuningBaseline, Option<hardware_adapter::board::Evidence>)>
{
    // The reader is owned by one resident board session.
    let cache = std::cell::RefCell::new(CapabilityCache::default());
    Box::new(move |id, discrete_allowed, epoch, force| {
        let mut cache = cache.borrow_mut();
        let evidence = std::cell::Cell::new(None);
        // GPU D0/D3 transitions are normal. Bind the adapter identity only.
        let device = std::cell::Cell::new(None);
        let sample = sample(
            bytes >= 80
                && hal::platform_probe::needs_acpi_kernel_driver()
                && super::super::declared::native(&super::identity()),
            discrete_allowed,
            || still_native(control),
            || {
                let s = capture()?;
                evidence.set(Some(s.evidence(device.get())));
                Some(s)
            },
            || {
                let state = openme_ipc::discrete_state();
                device.set(state.map(|v| v.0));
                state
            },
            Capabilities::probe,
            &mut cache,
            epoch,
            force,
            &cpu,
            profile.as_ref(),
        );
        if !matches!(
            sample,
            Ok(Observation {
                gpu: GpuSample::Awake(_) | GpuSample::Cached(_),
                ..
            })
        ) {
            cache.0 = None;
        }
        if let Err(reason) = sample {
            eprintln!("tuning.read phase=unavailable reason={reason:?}");
        }
        let proof = evidence
            .take()
            .filter(|_| sample.is_ok() && (!discrete_allowed || device.get().is_some()));
        (
            TuningBaseline {
                id,
                sample,
                clock_khz: None,
                clock_managed: false,
            },
            proof,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    fn sample(
        eligible: bool,
        allowed: bool,
        same: impl Fn() -> bool,
        take: impl Fn() -> Option<Sample>,
        power: impl Fn() -> Option<(u64, bool)>,
        probe: impl FnOnce() -> Capabilities,
        cpu: &str,
        model: Option<&ModelProfile>,
    ) -> Result<Observation, ReadFailure> {
        super::sample(
            eligible,
            allowed,
            same,
            take,
            power,
            probe,
            &mut CapabilityCache::default(),
            0,
            false,
            cpu,
            model,
        )
    }
    #[test]
    fn automatic_probe_cache_is_bound_to_device_and_topology() {
        let mut cache = CapabilityCache::default();
        let count = Cell::new(0);
        for (device, epoch, force, expected) in [
            (7, 0, false, 1),
            (7, 0, false, 1),
            (7, 1, false, 2),
            (8, 1, false, 3),
            (8, 1, true, 4),
        ] {
            let s = super::sample(
                true,
                true,
                || true,
                fixture,
                || Some((device, true)),
                || {
                    count.set(count.get() + 1);
                    Capabilities::from_limits("RTX 40".into(), 80, 140)
                },
                &mut cache,
                epoch,
                force,
                "",
                None,
            )
            .unwrap();
            assert!(s.editor_gpu().is_some());
            assert_eq!(count.get(), expected);
        }
    }
    fn fixture() -> Option<Sample> {
        Some(Sample {
            mode: [0, 0, 64, 8, 0, 16, 0, 0, 0],
            factory_limits: [45, 45, 100, 75, 75, 125],
            limits: [0, 0, 0, 0, 130, 130, 200, 5],
            gpu: [5, 0, 255, 0],
            power: 0,
            ac: Some(true),
            fans: [0; 96],
            indicators: [0; 2],
        })
    }
    #[test]
    fn q40_guard_unlisted_seed_and_thermal_scope() {
        let mut raw = fixture().unwrap();
        raw.mode = [129, 0, 64, 8, 16, 16, 0, 131, 0];
        let mut obs = observe(&raw, "Intel Core i7-14650HX", None, GpuSample::Unavailable);
        obs.standard = true;
        assert!(obs.write_block(true, false).is_none());
        assert!(obs.write_block(true, true).is_some());
        obs.classic_turbo = false;
        assert!(obs.write_block(false, false).is_some());
        obs.custom = LimitsSample::Observed([50, 65, 100]);
        obs.temperature = Temperature::Unverified;
        assert!(obs.write_block(true, false).is_some());
        assert!(obs.write_block(false, false).is_none());
        obs.supply = Supply::Battery;
        assert!(obs.write_block(false, false).is_some());
        assert_eq!(thermal("Intel Core i7-14650HX-extra", Some(5)), None);
    }
    #[test]
    fn fixed_power_uses_the_same_ec_contract_on_hybrid_and_discrete() {
        use openme_model::{FanTopology, Tuning, TuningAccess};
        let mut draft = Tuning::preset(2);
        draft.turbo = true;
        draft.boost = false;
        for running in [1, 2] {
            let access = TuningAccess::new(false, running, FanTopology::Dual);
            for (image, ready, applied) in [
                ([0; 4], true, None),
                ([0, 0, 255, 0], true, None),
                ([2, 0, 255, 25], true, None),
                ([5, 0, 255, 0], true, Some(0)),
                ([7, 0, 255, 25], true, Some(25)),
                ([0, 0, 255, 25], false, None),
                ([135, 0, 255, 25], false, None),
                ([7, 1, 255, 25], false, None),
            ] {
                let awake = Cell::new(running == 2);
                let obs = sample(
                    true,
                    access.discrete,
                    || true,
                    || {
                        Some(Sample {
                            gpu: image,
                            ..fixture()?
                        })
                    },
                    || Some((7, awake.get())),
                    || {
                        awake.set(true);
                        Capabilities::from_limits(
                            "NVIDIA GeForce RTX 4070 Laptop GPU".into(),
                            115,
                            140,
                        )
                    },
                    "",
                    None,
                )
                .unwrap();
                assert_eq!(
                    obs.gpu_power_ready, ready,
                    "route={running} image={image:?}"
                );
                let range = obs.editor_gpu().unwrap();
                assert_eq!((range.base, range.boost), (applied.map(|_| 115), applied));
                assert_eq!(
                    obs.gpu_request(&draft),
                    Some(if ready {
                        GpuPower::Super
                    } else {
                        GpuPower::Keep
                    })
                );
            }
        }
    }
    #[test]
    fn idle_handshake_never_substitutes_for_fresh_capabilities_or_stable_reads() {
        for (name, floor, awake) in [
            ("RTX 40", 115, true),
            ("NVIDIA GeForce RTX 4070 Laptop GPU", 80, true),
            ("NVIDIA GeForce RTX 4070 Laptop GPU", 115, false),
        ] {
            let obs = sample(
                true,
                true,
                || true,
                || {
                    Some(Sample {
                        gpu: [0, 0, 255, 0],
                        ..fixture()?
                    })
                },
                || Some((7, awake)),
                || Capabilities::from_limits(name.into(), floor, 140),
                "",
                None,
            )
            .unwrap();
            assert!(!obs.gpu_power_ready);
        }
        let handshake = Cell::new(255);
        assert_eq!(
            sample(
                true,
                true,
                || true,
                || Some(Sample {
                    gpu: [0, 0, handshake.replace(0), 0],
                    ..fixture()?
                }),
                || Some((7, true)),
                || Capabilities::from_limits("NVIDIA GeForce RTX 4070 Laptop GPU".into(), 115, 140),
                "",
                None,
            ),
            Err(ReadFailure::Changed)
        );
    }
    #[test]
    fn q41_sleeping_editor_survives_apply_and_never_grants_cached_power() {
        let mut cache = CapabilityCache::default();
        let count = Cell::new(0);
        let d0 = Cell::new(false);
        let mut get = |id, epoch, force, wake, ok| {
            super::sample(
                true,
                true,
                || true,
                fixture,
                || Some((id, d0.get())),
                || {
                    count.set(count.get() + 1);
                    d0.set(wake);
                    if ok {
                        Capabilities::from_limits(
                            "NVIDIA GeForce RTX 4070 Laptop GPU".into(),
                            115,
                            140,
                        )
                    } else {
                        Capabilities::unknown("unavailable")
                    }
                },
                &mut cache,
                epoch,
                force,
                "",
                None,
            )
            .unwrap()
        };
        let first = get(7, 1, false, true, true);
        assert!(first.fixed_gpu());
        d0.set(false);
        let cached = get(7, 1, false, false, false);
        assert_eq!(count.get(), 1);
        let limits = cached.editor_gpu().unwrap();
        assert_eq!(
            (limits.floor, limits.boost_max, limits.base, limits.boost),
            (115, 25, None, None)
        );
        assert!(cached.cached_gpu() && !cached.fixed_gpu());
        let mut draft = openme_model::Tuning::preset(2);
        draft.boost = false;
        assert_eq!(cached.gpu_request(&draft), Some(GpuPower::Keep));
        assert!(cached.permits_draft(&draft, &draft));
        let fresh = get(7, 1, true, true, true);
        assert!(fresh.gpu_power_ready);
        assert!(cached.gpu_rebind_ok(fresh));
        assert!(!fresh.gpu_rebind_ok(cached));
        assert_eq!(fresh.gpu_request(&draft), Some(GpuPower::Super));
        d0.set(false);
        assert!(get(7, 1, false, false, false).cached_gpu());
        assert_eq!(count.get(), 2);
        assert!(get(7, 1, true, false, false).cached_gpu());
        assert_eq!(count.get(), 3);
        assert!(get(7, 2, false, false, false).editor_gpu().is_none());
        assert!(get(8, 2, false, false, true).cached_gpu());
        assert!(get(9, 2, true, false, false).editor_gpu().is_none());
        assert_eq!(count.get(), 6);
    }
    #[test]
    fn unlisted_zero_and_ineligible_or_unknown_gpu_never_probe() {
        for device in [None, Some((7, false))] {
            for cpu in ["Intel Core", "AMD"] {
                let s = sample(
                    true,
                    device.is_none(),
                    || true,
                    fixture,
                    || {
                        assert!(device.is_none());
                        device
                    },
                    || panic!("GPU access"),
                    cpu,
                    None,
                )
                .unwrap();
                assert_eq!(s.custom, LimitsSample::Uninitialized);
                assert_eq!(s.turbo, LimitsSample::Observed([130, 130, 200]));
                assert_eq!(s.temperature, Temperature::Unverified);
                assert_eq!(s.tables, Tables::NoProfile);
                assert_eq!(s.supply, Supply::AcWithAdapterBit);
                assert!(!s.fan_shape_valid);
                assert_eq!(s.isolated, Some(false));
                assert_eq!(s.gpu, GpuSample::Unavailable);
            }
        }
    }
    #[test]
    fn one_probe_precedes_both_reads_and_tolerates_same_adapter_power_transitions() {
        {
            let calls = Cell::new(0);
            let reads = Cell::new(0);
            let result = sample(
                true,
                true,
                || true,
                || {
                    assert_eq!(calls.get(), 1);
                    reads.set(reads.get() + 1);
                    fixture()
                },
                || Some((7, calls.get() == 0 || reads.get() > 0)),
                || {
                    calls.set(calls.get() + 1);
                    Capabilities::from_limits("RTX 40".into(), 80, 140)
                },
                "",
                None,
            )
            .unwrap();
            assert_eq!((calls.get(), reads.get()), (1, 2));
            assert!(matches!(
                result.gpu,
                GpuSample::Awake(GpuRange {
                    base_max: 115,
                    boost_max: 25,
                    ..
                })
            ));
        }
        let result = sample(
            true,
            true,
            || true,
            fixture,
            || Some((7, false)),
            || Capabilities::unknown(""),
            "",
            None,
        )
        .unwrap();
        assert_eq!(result.gpu, GpuSample::Sleeping);
    }
    #[test]
    fn require_stable_identity_and_two_complete_equal_ec_reads() {
        let live = || Some((1, true));
        assert_eq!(
            sample(
                false,
                true,
                || true,
                || panic!(),
                live,
                || panic!(),
                "",
                None
            ),
            Err(ReadFailure::Unsupported)
        );
        assert_eq!(
            sample(
                true,
                true,
                || false,
                || panic!(),
                live,
                || panic!(),
                "",
                None
            ),
            Err(ReadFailure::Changed)
        );
        assert_eq!(
            sample(
                true,
                false,
                || true,
                || None,
                || panic!(),
                || panic!(),
                "",
                None
            ),
            Err(ReadFailure::Incomplete)
        );
        for at in 1..=4 {
            for changed in [None, Some((2, false))] {
                let n = Cell::new(0);
                let attempted = Cell::new(false);
                assert_eq!(
                    sample(
                        true,
                        true,
                        || true,
                        fixture,
                        || {
                            let k = n.get();
                            n.set(k + 1);
                            if k == at {
                                changed
                            } else {
                                live()
                            }
                        },
                        || {
                            attempted.set(true);
                            Capabilities::unknown("")
                        },
                        "",
                        None
                    ),
                    Err(ReadFailure::Changed)
                );
                assert_eq!(attempted.get(), at != 1);
            }
        }
        let n = Cell::new(0);
        let take = || {
            let mut s = fixture()?;
            s.fans[80] = n.get();
            n.set(n.get() + 1);
            Some(s)
        };
        assert_eq!(
            sample(
                true,
                true,
                || true,
                take,
                live,
                || Capabilities::unknown(""),
                "",
                None
            ),
            Err(ReadFailure::Changed)
        );
    }
    #[test]
    fn tuning_ac_rule_is_not_adapter_authentication() {
        let mut s = fixture().unwrap();
        for (ac, byte, expected) in [
            (Some(true), 0, Supply::AcWithAdapterBit),
            (Some(true), 1, Supply::AcWithAdapterBit),
            (Some(true), 3, Supply::AcWithAdapterBit),
            (Some(true), 64, Supply::AcWithAdapterBit),
            (Some(true), 2, Supply::AdapterUnconfirmed),
            (Some(true), 32, Supply::AdapterUnconfirmed),
            (Some(true), 62, Supply::AdapterUnconfirmed),
            (Some(true), 255, Supply::Unknown),
            (None, 1, Supply::Unknown),
            (Some(false), 1, Supply::Battery),
            (Some(false), 255, Supply::Unknown),
        ] {
            s.ac = ac;
            s.power = byte;
            assert_eq!(observe(&s, "", None, GpuSample::Sleeping).supply, expected);
        }
    }
    #[test]
    fn cpu_encoding_table_shape_and_supply_are_independent() {
        let mut s = fixture().unwrap();
        s.power = 1;
        s.limits = [45, 65, 100, 128 | 90, 70, 90, 125, 95];
        for row in s.fans.chunks_exact_mut(48) {
            for i in 1..16 {
                row[i] = 25 + 5 * i as u8;
                row[i + 16] = row[i] - 5;
                row[i + 32] = 10 * i as u8;
            }
        }
        let a = observe(&s, "AMD", None, GpuSample::Unavailable);
        assert!(a.fan_shape_valid && a.temperature == Temperature::Target(90));
        assert_eq!(a.supply, Supply::AcWithAdapterBit);
        for target in [95, 96, 100, 101] {
            s.limits[3] = 128 | target;
            let t = observe(&s, "AMD", None, GpuSample::Unavailable).temperature;
            assert_eq!(
                t,
                if target <= 100 {
                    Temperature::Target(target)
                } else {
                    Temperature::Unverified
                }
            );
        }
        s.fans[91] = 255;
        s.limits[3] = 128 | 15;
        s.limits[7] = 5;
        let i = observe(&s, "INTEL ULTRA 285HX", None, GpuSample::Sleeping);
        assert!(!i.fan_shape_valid && i.temperature == Temperature::Target(90));
        assert_eq!(
            i.access(),
            [
                Access::ReadOnly,
                Access::ReadOnly,
                Access::Unavailable,
                Access::Unavailable
            ]
        );
    }
}

//! A read is a pair of complete, checked observations on the resident actor.
//! No polling, firmware mutation or persistent identifiers in the response.
use super::{ec, hal, online, read, still_native, thermal, Thermal};
use hardware_adapter::board::FixedGpuState;
use openme_model::baseline::*;
use openrevo_readonly::gpu_capabilities::Capabilities;

#[derive(PartialEq, Eq)]
struct Sample {
    mode: [u8; 9],
    limits: [u8; 7],
    turbo_tcc: Option<u8>,
    factory_limits: [u8; 6],
    gpu: Option<[u8; 4]>,
    power: u8,
    fans: Option<[u8; 96]>,
    ac: Option<bool>,
    indicators: [u8; 2],
}
use openme_protocol::diagnostics::{RangeSource, TuningPass};
type FactoryRead = [Option<[u8; 3]>; 3];

fn capture(pass: &mut TuningPass, display: &mut FactoryRead) -> Option<Sample> {
    let mode = read([1857, 1990, 1798, 1989, 1873, 1963, 1115, 1927, 1895]);
    let limits = read([
        ec::ADDR_CUSTOM_PL1,
        ec::ADDR_CUSTOM_PL2,
        ec::ADDR_CUSTOM_PL4,
        ec::ADDR_CUSTOM_TCC,
        ec::ADDR_TURBO_PL1,
        ec::ADDR_TURBO_PL2,
        ec::ADDR_TURBO_PL4,
    ]);
    pass.custom = limits.map(|v| [v[0], v[1], v[2], v[3]]);
    let turbo_tcc = read([ec::ADDR_TURBO_TCC]).map(|v| v[0]);
    pass.turbo_tcc = turbo_tcc;
    let factory_limits = read([
        ec::ADDR_OFFICE_PL1,
        ec::ADDR_OFFICE_PL2,
        ec::ADDR_OFFICE_PL4,
        ec::ADDR_BALANCE_PL1,
        ec::ADDR_BALANCE_PL2,
        ec::ADDR_BALANCE_PL4,
    ]);
    // Retain only actual batches. A failed mode read cannot decide whether
    // an independently read factory row is displayable.
    *display = [
        factory_limits.map(|v| [v[0], v[1], v[2]]),
        factory_limits.map(|v| [v[3], v[4], v[5]]),
        limits.map(|v| [v[4], v[5], v[6]]),
    ];
    let limits = limits?;
    let factory_limits = factory_limits?;
    pass.factory = Some([
        factory_limits[0],
        factory_limits[1],
        factory_limits[2],
        factory_limits[3],
        factory_limits[4],
        factory_limits[5],
        limits[4],
        limits[5],
        limits[6],
    ]);
    let mode = mode?;
    let gpu = read([1859, 1860, 1861, 1862]);
    pass.gpu_ec = gpu;
    let [power] = read([1996])?;
    let fans = read(std::array::from_fn(|i| 3840 + i as u16));
    pass.fan_shape = fans.as_ref().map(shape);
    let indicators = read([1830, 1831])?;
    Some(Sample {
        mode,
        limits,
        turbo_tcc,
        factory_limits,
        gpu,
        power,
        fans,
        ac: online(),
        indicators,
    })
}

pub(super) use hardware_adapter::board::factory_shape as shape;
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
            office_balance: self.factory_limits,
            turbo_tcc: self.turbo_tcc,
            power: self.power,
            fans: self.fans,
            device,
        }
    }
}
pub(super) fn generation(name: &str) -> Option<u8> {
    let s = name.trim().to_ascii_uppercase();
    let model = s
        .strip_prefix("NVIDIA GEFORCE RTX ")?
        .strip_suffix(" LAPTOP GPU")?;
    let sku = model.strip_suffix(" TI").unwrap_or(model);
    if sku.len() != 4 || !sku.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match &sku[..2] {
        "30" => Some(30),
        "40" => Some(40),
        "50" => Some(50),
        _ => None,
    }
}
fn range_sample(image: Option<[u8; 4]>, caps: Capabilities) -> Option<GpuRange> {
    if let Some(raw) = image {
        return gpu_range(raw, caps);
    }
    if !caps.supported {
        return None;
    }
    let g = GpuRange {
        floor: caps.floor_watts.try_into().ok()?,
        base_max: caps.base_max_watts.try_into().ok()?,
        boost_max: caps.boost_max_watts.try_into().ok()?,
        configurable_base: caps.configurable_base,
        base: None,
        boost: None,
    };
    g.valid().then_some(g)
}
fn gpu_range([ctrl, off, flag, db]: [u8; 4], caps: Capabilities) -> Option<GpuRange> {
    if !caps.supported {
        return None;
    }
    let floor = u8::try_from(caps.floor_watts).ok()?;
    let base_max = u8::try_from(caps.base_max_watts).ok()?;
    let boost_max = u8::try_from(caps.boost_max_watts).ok()?;
    let raw = [ctrl, off, flag, db];
    let applied = FixedGpuState::ranged(raw, [floor, base_max, boost_max])
        .and_then(FixedGpuState::applied_boost);
    let range = GpuRange {
        floor,
        base_max,
        boost_max,
        configurable_base: caps.configurable_base,
        base: applied.and_then(|_| floor.checked_add(off)),
        boost: applied,
    };
    range.valid().then_some(range)
}

fn display_limits([first, second]: [FactoryRead; 2], identity_ok: bool) -> FactoryRead {
    if !identity_ok {
        return [None; 3];
    }
    std::array::from_fn(|i| {
        first[i].filter(|&v| {
            second[i] == Some(v) && matches!(LimitsSample::factory(v), LimitsSample::Observed(_))
        })
    })
}

// The read-only page names these rows "factory". Do not give that label to
// a conflicting row or fill gaps with old values. Keep both raw passes in
// diagnostics. This comparison cannot grant writes or seed the editor.
fn consistent_rows(mut rows: FactoryRead, reference: Option<[u8; 9]>) -> FactoryRead {
    if let Some(bytes) = reference {
        for (row, prior) in rows.iter_mut().zip(bytes.chunks_exact(3)) {
            let prior = [prior[0], prior[1], prior[2]];
            if matches!(LimitsSample::factory(prior), LimitsSample::Observed(_))
                && *row != Some(prior)
            {
                *row = None;
            }
        }
    }
    rows
}

fn observe(s: &Sample, cpu: &str, gpu: GpuSample) -> Observation {
    let [a, b, c, raw, x, y, z] = s.limits;
    let [_, latch, custom, isolated, clamp, _, _, ramp, _] = s.mode;
    let supply = match s.ac {
        _ if s.power == 255 => Supply::Unknown,
        Some(false) if hardware_adapter::board::supply::consistent(false, s.power) => {
            Supply::Battery
        }
        Some(false) => Supply::Unknown,
        Some(true)
            if hardware_adapter::board::supply::permits_mode(3, false, s.ac, Some(s.power)) =>
        {
            Supply::AcWithAdapterBit
        }
        Some(true) => Supply::AdapterUnconfirmed,
        None => Supply::Unknown,
    };
    let value = raw & 127;
    let temperature = match thermal(cpu, s.turbo_tcc) {
        None => Temperature::Unverified,
        Some(_) if raw & 128 == 0 => Temperature::Disabled,
        Some(enc) => match enc {
            Thermal::Literal => Some(value),
            Thermal::Offset(max) => max.checked_sub(value).filter(|_| value <= 30),
        }
        .filter(|t| (80..=100).contains(t))
        .map_or(Temperature::Unverified, Temperature::Target),
    };
    let decoded = s.evidence(None).mode.startup(true);
    let known = decoded.is_some() && custom != 255;
    let [o1, o2, o4, b1, b2, b4] = s.factory_limits;
    let state = Observation {
        gpu_power_ready: false,
        gpu_needs_turbo: false,
        office: LimitsSample::factory([o1, o2, o4]),
        balance: LimitsSample::factory([b1, b2, b4]),
        custom: LimitsSample::classify([a, b, c]),
        turbo: LimitsSample::factory([x, y, z]),
        temperature,
        supply,
        fan_shape_valid: s.fans.as_ref().is_some_and(shape),
        tables: if s.fans.is_some() {
            Tables::NoProfile
        } else {
            Tables::MissingFactory
        },
        gpu,
        observed_mode: decoded.filter(|_| known),
        custom_active: known.then_some(decoded == Some(3)),
        isolated: known.then_some(isolated & 128 != 0),
        forced: known.then_some(clamp & ec::FAN_BOOST_CLAMP_BIT != 0),
        ramp_ms: (known && ramp & 128 != 0 && ramp & 127 != 0)
            .then_some(u16::from(ramp & 127) * 100),
        standard: false,
        classic_turbo: known && s.evidence(None).mode.classic_turbo(),
        thermal_verified: thermal(cpu, s.turbo_tcc).is_some(),
        keep_safe: raw & 128 == 0,
        table_ready: known && latch == 4 && s.fans.is_some(),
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
    // Discard only adapter-bound observations on a GPU identity change.
    // A motherboard change still invalidates the entire transaction.
    let gpu_lost = std::cell::Cell::new(false);
    let mut check = || {
        if !same() {
            return Err(Changed);
        }
        if let Some((id, _)) = initial.filter(|_| !gpu_lost.get()) {
            let Some((_, awake)) = power().filter(|(key, _)| *key == id) else {
                gpu_lost.set(true);
                return Ok(());
            };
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
        if gpu_lost.get() {
            (None, false)
        } else {
            let (caps, miss) = cache.get(id, epoch, force, probe);
            if miss {
                check()?;
            }
            (Some(caps), miss)
        }
    } else {
        (None, false)
    };
    let first = take();
    check()?;
    let second = take();
    check()?;
    let (Some(mut first), Some(mut second)) = (first, second) else {
        return Err(Incomplete);
    };
    if first.gpu != second.gpu {
        first.gpu = None;
        second.gpu = None;
    }
    if first.fans != second.fans {
        // A changing table cannot authorize a curve. It cannot invalidate
        // an independent, stable CPU image when isolation is off.
        first.fans = None;
        second.fans = None;
    }
    // Sample.mode has its own field order. Compare by register identity,
    // then adopt only the consumed pulse from the newer evidence.
    if !second
        .evidence(None)
        .mode
        .follows(first.evidence(None).mode)
    {
        return Err(Changed);
    }
    first.mode = second.mode;
    if first != second {
        return Err(Changed);
    }
    if gpu_lost.get() {
        cache.0 = None;
        return Ok(observe(&first, cpu, GpuSample::Unavailable));
    }
    let caps_supported = caps.as_ref().is_some_and(|c| c.supported);
    eprintln!("tuning.read phase=probe probe_attempted={probe_attempted} initial_d3={initial_d3} caps_supported={caps_supported} observed_d0={observed_d0}");
    let range = caps.and_then(|c| range_sample(first.gpu, c)).or_else(|| {
        let (id, _) = initial?;
        let (key, stamp, old) = cache.0.as_ref()?;
        if (*key, *stamp) != (id, epoch) {
            return None;
        }
        range_sample(first.gpu, old.clone())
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
    let mut obs = observe(&first, cpu, gpu);
    // Only the fresh, identity-checked probe can yield Awake. The board
    // still verifies its platform, live adapter and EC state independently.
    obs.gpu_power_ready = obs.writable_gpu()
        && obs.editor_gpu().zip(first.gpu).is_some_and(|(g, raw)| {
            FixedGpuState::ranged(raw, [g.floor, g.base_max, g.boost_max]).is_some()
        })
        && cache.0.as_ref().is_some_and(|(id, version, caps)| {
            Some(*id) == initial.map(|v| v.0)
                && *version == epoch
                && generation(&caps.name).is_some()
        });
    Ok(obs)
}

pub(super) fn reader(
    control: [u8; 4],
    bytes: Option<usize>,
    reference: Option<[u8; 9]>,
    cpu: String,
    trace: std::rc::Rc<std::cell::RefCell<openme_protocol::diagnostics::NativeReport>>,
) -> Box<dyn Fn(u64, bool, u64, bool) -> (TuningBaseline, Option<hardware_adapter::board::Evidence>)>
{
    // The reader is owned by one resident board session.
    let cache = std::cell::RefCell::new(CapabilityCache::default());
    Box::new(move |id, discrete_allowed, epoch, force| {
        let mut cache = cache.borrow_mut();
        let evidence = std::cell::Cell::new(None::<hardware_adapter::board::Evidence>);
        // GPU D0/D3 transitions are normal. Bind the adapter identity only.
        let device = std::cell::Cell::new(None);
        let passes = std::cell::RefCell::new([None, None]);
        let rows = std::cell::RefCell::new([[None; 3]; 2]);
        let identity_ok = std::cell::Cell::new(false);
        let sample = sample(
            !bytes.is_some_and(|n| n < 80)
                && hal::platform_probe::needs_acpi_kernel_driver()
                && super::super::declared::native(&super::identity()),
            discrete_allowed,
            || {
                let valid = still_native(control);
                identity_ok.set(valid);
                valid
            },
            || {
                let mut raw = TuningPass::default();
                let mut samples = passes.borrow_mut();
                let n = usize::from(samples[0].is_some());
                let result = capture(&mut raw, &mut rows.borrow_mut()[n]);
                samples[n] = Some(raw);
                let s = result?;
                let mut live = s.evidence(device.get());
                if evidence.get().is_some_and(|first| first.fans != live.fans) {
                    live.fans = None;
                }
                if evidence.get().is_some_and(|first| first.gpu != live.gpu) {
                    live.gpu = None;
                }
                evidence.set(Some(live));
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
        let proof = evidence.take().filter(|_| sample.is_ok()).map(|mut e| {
            if sample.is_ok_and(|s| matches!(s.gpu, GpuSample::Unavailable)) {
                e.device = None;
            }
            e
        });
        let mut report = trace.borrow_mut();
        let t = &mut report.tuning;
        t.generation = cache.0.as_ref().and_then(|(_, _, c)| generation(&c.name));
        t.nvml_range = sample.ok().and_then(Observation::editor_gpu);
        t.fresh =
            t.nvml_range.is_some() && sample.is_ok_and(|o| matches!(o.gpu, GpuSample::Awake(_)));
        t.passes = passes.into_inner();
        // Any failed identity check aborts sample() immediately. A partial
        // pair never yields Evidence, only matching rows for the UI.
        let factory_raw = consistent_rows(
            display_limits(rows.into_inner(), identity_ok.get()),
            reference,
        );
        t.range_source = t.nvml_range.map(|_| {
            if t.fresh {
                RangeSource::NvmlDerived
            } else {
                RangeSource::CachedNvmlDerived
            }
        });
        t.custom_pl = proof.map(|e| [e.limits[0], e.limits[1], e.limits[2]]);
        t.custom_tcc = proof.map(|e| e.limits[3]);
        t.turbo_tcc = proof.and_then(|e| e.turbo_tcc);
        t.gpu_ec = proof.and_then(|e| e.gpu);
        t.mode = proof.map(|e| e.mode.0);
        t.power = proof.map(|e| e.power);
        t.shape_valid = proof.and_then(|e| e.fans).as_ref().map(shape);
        t.isolated = proof.map(|e| e.mode.0[7]);
        t.latch = proof.map(|e| e.mode.0[8]);
        t.recovery_pinned = false;
        t.recovery_source = Default::default();
        if let Err(reason) = sample {
            use openme_protocol::diagnostics::Eligibility as E;
            let why = match reason {
                ReadFailure::Changed => E::Unstable,
                ReadFailure::Incomplete => E::Missing,
                ReadFailure::Unsupported => E::Unsupported,
            };
            let c = &mut report.capabilities;
            c.cpu_power = why;
            c.cpu_thermal = why;
            c.gpu_power = why;
            c.fan_curve = why;
        }
        (
            TuningBaseline {
                id,
                factory_raw,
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
            )
            .unwrap();
            assert!(s.editor_gpu().is_some());
            assert_eq!(count.get(), expected);
        }
    }
    #[test]
    fn r33_chain_tuning_pair_binds_mode_and_only_allows_trigger_consumption() {
        for (first, next, ok) in [
            (0x28, 8, true),
            (8, 0x28, false),
            (0x28, 0, false),
            (0, 1, false),
        ] {
            let pulse = Cell::new(first);
            let result = sample(
                true,
                false,
                || true,
                || {
                    let mut s = fixture()?;
                    s.mode[8] = pulse.replace(next);
                    s.limits[..3].copy_from_slice(&[45, 75, 100]);
                    Some(s)
                },
                || panic!(),
                || panic!(),
                "",
            );
            assert_eq!(result.is_ok(), ok);
            if let Ok(obs) = result {
                assert!(obs.direct_custom(1, false));
                assert!(!obs.direct_custom(0, false));
            }
        }
    }
    fn fixture() -> Option<Sample> {
        Some(Sample {
            mode: [0, 0, 64, 8, 0, 16, 0, 0, 0],
            factory_limits: [45, 45, 100, 75, 75, 125],
            limits: [0, 0, 0, 0, 130, 130, 200],
            turbo_tcc: Some(5),
            gpu: Some([5, 0, 255, 0]),
            power: 0,
            ac: Some(true),
            fans: Some([0; 96]),
            indicators: [0; 2],
        })
    }
    #[test]
    fn r32_factory_rows_do_not_mix_session_power_tables_or_normalize_pl4() {
        let raw = [35, 35, 65, 54, 54, 65, 80, 80, 80];
        let good = [Some([35, 35, 65]), Some([54, 54, 65]), Some([80, 80, 80])];
        let other = [
            Some([45, 45, 120]),
            Some([55, 55, 120]),
            Some([90, 90, 120]),
        ];
        assert_eq!(consistent_rows(good, Some(raw)), good);
        assert_eq!(consistent_rows(other, Some(raw)), [None; 3]);
        assert_eq!(consistent_rows(good, None), good);
        assert_eq!(consistent_rows([None; 3], Some(raw)), [None; 3]);
        assert_eq!(
            consistent_rows([good[0], other[1], Some([80, 80, 100])], Some(raw)),
            [good[0], None, None]
        );
    }
    #[test]
    fn r30_display_is_raw_and_independent_of_unknown_mode() {
        let pass = [Some([35, 35, 65]), Some([54, 54, 65]), Some([80, 80, 80])];
        let mut changed = pass;
        changed[0] = Some([36, 36, 65]);
        assert_eq!(
            display_limits([pass, changed], true),
            [None, pass[1], pass[2]]
        );
        changed[2] = None;
        assert_eq!(display_limits([pass, changed], true), [None, pass[1], None]);
        assert_eq!(display_limits([pass, pass], false), [None; 3]);
        assert_eq!(display_limits([pass, [None; 3]], true), [None; 3]);
        assert_eq!(display_limits([pass, pass], true), pass);
        let mut s = fixture().unwrap();
        s.mode = [1, 4, 65, 0, 0, 0, 0, 0, 0];
        s.turbo_tcc = Some(99);
        let o = observe(&s, "AMD Ryzen 9 7940HS", GpuSample::Unavailable);
        assert_eq!(o.isolated, Some(false));
        assert!(!o.classic_turbo);
        for (custom, fan) in [(255, 32), (255, 0), (64, 32)] {
            s.mode[2] = custom;
            s.mode[3] = fan;
            let o = observe(&s, "", GpuSample::Unavailable);
            assert_eq!(o.isolated, (custom != 255).then_some(false));
            assert!(o.reference().is_some() && !o.classic_turbo);
        }
    }
    #[test]
    fn r29_factory_cpu_is_independent_of_missing_fans_and_unverified_thermal() {
        let mut raw = fixture().unwrap();
        raw.mode = [129, 0, 64, 8, 16, 16, 0, 131, 0];
        raw.fans = None;
        raw.limits = [0, 0, 0, 0, 145, 155, 145];
        raw.turbo_tcc = None;
        let mut obs = observe(&raw, "Unknown", GpuSample::Unavailable);
        obs.standard = true;
        assert_eq!(obs.reference(), Some([145, 155, 175]));
        assert!(obs.write_block(false, false).is_none());
        assert!(obs.write_block(false, true).is_some());
        assert!(obs.write_block(true, false).is_some());
        assert!(!obs.temperature_writable());
        for bad in [
            [0, 155, 145],
            [155, 145, 145],
            [145, 255, 145],
            [145, 155, 255],
            [145, 155, 0],
        ] {
            assert_eq!(LimitsSample::factory(bad), LimitsSample::Invalid);
        }
    }
    #[test]
    fn q40_guard_unlisted_seed_and_thermal_scope() {
        let mut raw = fixture().unwrap();
        raw.mode = [129, 0, 64, 8, 16, 16, 0, 131, 0];
        let mut obs = observe(&raw, "Intel Core i7-14650HX", GpuSample::Unavailable);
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
                            gpu: Some(image),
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
                        GpuPower::Super.as_ranged()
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
            ("NVIDIA GeForce RTX 4070 Laptop GPU", 80, false),
            ("NVIDIA GeForce RTX 4070 Laptop GPU", 115, false),
        ] {
            let obs = sample(
                true,
                true,
                || true,
                || {
                    Some(Sample {
                        gpu: Some([0, 0, 255, 0]),
                        ..fixture()?
                    })
                },
                || Some((7, awake)),
                || Capabilities::from_limits(name.into(), floor, 140),
                "",
            )
            .unwrap();
            assert!(!obs.gpu_power_ready);
        }
        let handshake = Cell::new(255);
        let unstable = sample(
            true,
            true,
            || true,
            || {
                Some(Sample {
                    gpu: Some([0, 0, handshake.replace(0), 0]),
                    ..fixture()?
                })
            },
            || Some((7, true)),
            || Capabilities::from_limits("NVIDIA GeForce RTX 4070 Laptop GPU".into(), 115, 140),
            "",
        )
        .unwrap();
        assert!(!unstable.gpu_power_ready && unstable.reference().is_some());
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
            )
            .unwrap()
        };
        let first = get(7, 1, false, true, true);
        assert!(first.writable_gpu() && !first.editor_gpu().unwrap().configurable_base);
        d0.set(false);
        let cached = get(7, 1, false, false, false);
        assert_eq!(count.get(), 1);
        let limits = cached.editor_gpu().unwrap();
        assert_eq!(
            (limits.floor, limits.boost_max, limits.base, limits.boost),
            (115, 25, None, None)
        );
        assert!(cached.cached_gpu() && !cached.writable_gpu());
        let mut draft = openme_model::Tuning::preset(2);
        draft.boost = false;
        assert_eq!(cached.gpu_request(&draft), Some(GpuPower::Keep));
        assert!(cached.permits_draft(&draft, &draft));
        let fresh = get(7, 1, true, true, true);
        assert!(fresh.gpu_power_ready);
        assert!(cached.gpu_rebind_ok(fresh));
        assert!(!fresh.gpu_rebind_ok(cached));
        assert_eq!(fresh.gpu_request(&draft), Some(GpuPower::Super.as_ranged()));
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
        )
        .unwrap();
        assert_eq!(result.gpu, GpuSample::Sleeping);
    }
    #[test]
    fn require_stable_identity_and_two_complete_equal_ec_reads() {
        let live = || Some((1, true));
        assert_eq!(
            sample(false, true, || true, || panic!(), live, || panic!(), "",),
            Err(ReadFailure::Unsupported)
        );
        assert_eq!(
            sample(true, true, || false, || panic!(), live, || panic!(), "",),
            Err(ReadFailure::Changed)
        );
        assert_eq!(
            sample(true, false, || true, || None, || panic!(), || panic!(), "",),
            Err(ReadFailure::Incomplete)
        );
        for at in 1..=4 {
            for changed in [None, Some((2, false))] {
                let n = Cell::new(0);
                let attempted = Cell::new(false);
                let cpu = sample(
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
                )
                .unwrap();
                assert_eq!(cpu.gpu, GpuSample::Unavailable);
                assert!(!cpu.gpu_power_ready);
                assert!(cpu.reference().is_some());
                assert_eq!(attempted.get(), at != 1);
            }
        }
        let n = Cell::new(0);
        let take = || {
            let mut s = fixture()?;
            s.limits[0] = n.get();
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
            (Some(false), 1, Supply::Unknown),
            (Some(false), 0, Supply::Battery),
            (Some(false), 255, Supply::Unknown),
        ] {
            s.ac = ac;
            s.power = byte;
            assert_eq!(observe(&s, "", GpuSample::Sleeping).supply, expected);
        }
    }
    #[test]
    fn cpu_encoding_table_shape_and_supply_are_independent() {
        let mut s = fixture().unwrap();
        s.power = 1;
        s.limits = [45, 65, 100, 128 | 90, 70, 90, 125];
        s.turbo_tcc = Some(95);
        for row in s.fans.as_mut().unwrap().chunks_exact_mut(48) {
            for i in 1..16 {
                row[i] = 25 + 5 * i as u8;
                row[i + 16] = row[i] - 5;
                row[i + 32] = 10 * i as u8;
            }
        }
        let a = observe(&s, "AMD", GpuSample::Unavailable);
        assert!(a.temperature_writable());
        assert!(a.fan_shape_valid && a.temperature == Temperature::Target(90));
        assert_eq!(a.supply, Supply::AcWithAdapterBit);
        for target in [95, 96, 100, 101] {
            s.limits[3] = 128 | target;
            let t = observe(&s, "AMD", GpuSample::Unavailable).temperature;
            assert_eq!(
                t,
                if target <= 100 {
                    Temperature::Target(target)
                } else {
                    Temperature::Unverified
                }
            );
        }
        s.fans.as_mut().unwrap()[91] = 255;
        s.limits[3] = 128 | 15;
        s.turbo_tcc = Some(5);
        let i = observe(&s, "INTEL ULTRA 285HX", GpuSample::Sleeping);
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

#[test]
fn r29_mobile_gpu_generation_is_a_complete_model_token() {
    for (name, g) in [("3050", 30), ("4060", 40), ("5070 Ti", 50)] {
        assert_eq!(
            generation(&format!("NVIDIA GeForce RTX {name} Laptop GPU")),
            Some(g)
        );
    }
    for name in [
        "NVIDIA GeForce RTX 5070",
        "NVIDIA GeForce RTX 5070 TEST Laptop GPU",
        "NVIDIA GeForce RTX 6050 Laptop GPU",
    ] {
        assert_eq!(generation(name), None);
    }
}

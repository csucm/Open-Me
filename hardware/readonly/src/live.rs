use super::*;
use std::time::Duration;
pub const REFRESH: Duration = Duration::from_secs(6);
pub const EXPIRY: Duration = Duration::from_secs(14);

/// The caller supplies the *current* authoritative registration on every poll.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Grant {
    pub lease: OperationLease,
    pub plan: SamplingPlan,
    pub ack: PlanAck,
    pub confirmed_at: Duration,
}

#[derive(Default)]
pub struct Sampler {
    // Cache misses as well as hits for this validated sampling interval only.
    zone: Option<Option<u16>>,
    zone_at: Option<Duration>,
    probe_at: Option<Duration>,
    reuse_limits: bool,
    last: Option<Duration>,
    sample: Option<(Grant, usize, usize, u64, Duration, Samples)>,
}

enum Probe {
    Skipped,
    Attempted(Option<(String, i32, i32)>),
}
impl Sampler {
    fn poll(
        &mut self,
        s: &Snapshot,
        registration: Option<Grant>,
        g: Grant,
        now: Duration,
        cpu: impl FnOnce() -> native_metrics::CpuSample,
        gpu: impl FnOnce(GpuFields) -> native_metrics::GpuSample,
        limits: impl FnOnce() -> Probe,
    ) -> Checked<&Samples> {
        if self.last.is_some_and(|last| now < last) {
            self.sample = None;
            self.zone = None;
            self.probe_at = None;
            return Err("clock reversed");
        }
        self.last = Some(now);
        let active = registration.map(|a| (a.lease, a.plan));
        if now
            .checked_sub(g.confirmed_at)
            .is_none_or(|age| age >= EXPIRY)
            || registration != Some(g)
            || project(s, g.lease, active.map(|(l, p)| (l, p.id)), g.plan, g.ack).is_err()
        {
            self.sample = None;
            self.zone = None;
            self.probe_at = None;
            return Err("stale sampling grant");
        }
        let fresh = self
            .sample
            .as_ref()
            .is_some_and(|(prev, mode, running, epoch, at, _)| {
                prev.plan == g.plan
                    && prev.lease == g.lease
                    && prev.ack == g.ack
                    && *epoch == s.switching.epoch
                    && *mode == s.mode
                    && *running == s.prefs.running_gpu
                    && now == *at
            });
        if !fresh {
            if self
                .zone_at
                .is_none_or(|v| now.saturating_sub(v) >= REFRESH)
            {
                self.zone = None;
            }
            self.sample = None;
            // Live Capabilities::probe also opens NVML. A factory-only
            // request cannot authorize starting a GPU session.
            let data = dispatch(s, g.lease, active, g.plan, g.ack, cpu, gpu, || {
                if self.reuse_limits
                    || !g.ack.fields.has(Demand::GPU_FIELDS)
                    || self
                        .probe_at
                        .is_some_and(|v| now.saturating_sub(v) < REFRESH)
                {
                    return None;
                }
                match limits() {
                    Probe::Skipped => None,
                    Probe::Attempted(result) => {
                        self.probe_at = Some(now);
                        result
                    }
                }
            })?;
            self.sample = Some((g, s.mode, s.prefs.running_gpu, s.switching.epoch, now, data));
        }
        Ok(&self.sample.as_ref().unwrap().5)
    }
}

#[derive(Default, Clone, Copy)]
pub struct GpuPoll {
    pub device: Option<(u64, bool)>,
    pub metrics: bool,
    pub limits: bool,
}
impl GpuPoll {
    pub fn state(self) -> &'static str {
        match self.device {
            Some((_, true)) => "D0",
            Some((_, false)) => "D3",
            None => "Unknown",
        }
    }
}
#[derive(Default)]
pub struct LiveSource {
    sampler: Sampler,
    cpu: native_metrics::CpuReader,
    awake: Option<fn() -> Option<(u64, bool)>>,
    pub gpu_poll: GpuPoll,
}
impl LiveSource {
    pub fn gated(awake: fn() -> Option<(u64, bool)>) -> Self {
        Self {
            awake: Some(awake),
            ..Default::default()
        }
    }
    // Only carry rate limits across validated renewals of the same authority.
    pub fn renew(&mut self, keep_cpu: bool, thermal: bool, limits: bool) {
        let prev = std::mem::take(&mut self.sampler);
        if thermal {
            self.sampler.zone = prev.zone;
            self.sampler.zone_at = prev.zone_at;
        }
        if limits {
            self.sampler.probe_at = prev.probe_at;
        }
        if !keep_cpu {
            self.cpu = Default::default();
        }
    }
    pub fn reset_plan(&mut self, keep_cpu: bool) {
        self.reset_plan_with(keep_cpu, Default::default);
    }
    fn reset_plan_with(
        &mut self,
        keep_cpu: bool,
        new_cpu: impl FnOnce() -> native_metrics::CpuReader,
    ) {
        self.sampler = Sampler::default();
        if !keep_cpu {
            self.cpu = new_cpu();
        }
    }
    pub(super) fn zone(&mut self, read: impl FnOnce() -> Option<i32>) -> Option<u16> {
        if self.sampler.zone.is_none() {
            self.sampler.zone_at = self.sampler.last;
        }
        *self
            .sampler
            .zone
            .get_or_insert_with(|| read().filter(|n| (1..=124).contains(n)).map(|n| n as u16))
    }
    // A valid, device/lease scoped supplement suppresses probing. A cache
    // hit must not refresh either the observation time or the retry clock.
    pub(super) fn reuse_limits(&mut self, valid: bool) {
        self.sampler.reuse_limits = valid;
    }
    pub fn observed_limits(&self) -> Option<(u16, u16)> {
        let (a, b) = self.sampler.sample.as_ref()?.5.factory?;
        Some((a.try_into().ok()?, b.try_into().ok()?))
    }
    fn gpu_if_awake(
        awake: Option<fn() -> Option<(u64, bool)>>,
        poll: &mut GpuPoll,
        fields: GpuFields,
        read: impl FnOnce(GpuFields) -> native_metrics::GpuSample,
    ) -> native_metrics::GpuSample {
        poll.device = awake.and_then(|read| read());
        if poll.device.is_some_and(|(_, awake)| awake) {
            let data = read(fields);
            if awake.and_then(|read| read()) != poll.device {
                poll.device = None;
                return Default::default();
            }
            poll.metrics = true;
            data
        } else {
            Default::default()
        }
    }
    fn probe_if_awake(
        poll: &std::cell::Cell<GpuPoll>,
        awake: Option<fn() -> Option<(u64, bool)>>,
        probe: impl FnOnce() -> Option<(String, i32, i32)>,
    ) -> Probe {
        let mut v = poll.get();
        if !v.metrics
            || !matches!(v.device, Some((_, true)))
            || awake.and_then(|read| read()) != v.device
        {
            return Probe::Skipped;
        }
        v.limits = true;
        poll.set(v);
        Probe::Attempted(probe())
    }
    pub fn poll(
        &mut self,
        s: &Snapshot,
        active: Option<Grant>,
        grant: Grant,
        now: Duration,
    ) -> Checked<&Samples> {
        let poll = std::cell::Cell::new(GpuPoll::default());
        let result = self.sampler.poll(
            s,
            active,
            grant,
            now,
            || self.cpu.read(),
            |f| {
                let mut v = poll.get();
                let result =
                    Self::gpu_if_awake(self.awake, &mut v, f, native_metrics::read_gpu_fields);
                poll.set(v);
                result
            },
            || {
                Self::probe_if_awake(&poll, self.awake, || {
                    let c = Capabilities::probe();
                    if !c.supported {
                        return None;
                    }
                    Some((
                        c.name,
                        c.base_max_watts,
                        c.base_max_watts.checked_add(c.boost_max_watts)?,
                    ))
                })
            },
        );
        self.gpu_poll = poll.get();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openme_core_domain::SimHost;
    use openme_protocol::{SessionGeneration, Target};
    use std::cell::Cell;
    #[test]
    fn plan_reset_reuses_counter_only_and_discards_all_plan_samples() {
        let mut src = LiveSource::default();
        src.sampler.zone = Some(Some(45));
        src.sampler.last = Some(REFRESH);
        src.reset_plan_with(true, || panic!("renewal rebuilt CPU counter"));
        assert!(
            src.sampler.zone.is_none()
                && src.sampler.last.is_none()
                && src.sampler.sample.is_none()
        );
        let mut cold = false;
        src.reset_plan_with(false, || {
            cold = true;
            Default::default()
        });
        assert!(cold);
    }
    const LEASE: OperationLease = OperationLease {
        generation: SessionGeneration(1),
        serial: 2,
    };
    fn grant(s: &Snapshot, mask: u16) -> Grant {
        let ack = s.permission(Target::Full, Demand(mask), 1);
        Grant {
            lease: LEASE,
            plan: SamplingPlan {
                id: 1,
                previous: None,
                target: Target::Full,
                profile: s.profile,
                revision: s.revision,
                fields: ack.fields,
            },
            ack,
            confirmed_at: Duration::ZERO,
        }
    }
    #[test]
    fn throttle_expiry_and_rollback_gate_before_io() {
        let h = SimHost::isolated(0, LEASE).unwrap();
        let s = h.current();
        let g = grant(s, Demand::ALL);
        let count = Cell::new(0);
        let mut sampler = Sampler::default();
        let mut poll = |ms, request: Grant| {
            sampler
                .poll(
                    s,
                    Some(g),
                    request,
                    Duration::from_millis(ms),
                    || {
                        count.set(count.get() + 1);
                        Default::default()
                    },
                    |_| {
                        count.set(count.get() + 1);
                        Default::default()
                    },
                    || {
                        count.set(count.get() + 1);
                        Probe::Attempted(None)
                    },
                )
                .is_ok()
        };
        assert!(poll(0, g) && poll(0, g));
        assert_eq!(count.get(), 3);
        assert!(poll(985, g) && poll(1980, g) && poll(5999, g));
        assert_eq!(count.get(), 9);
        assert!(poll(6000, g) && poll(13999, g));
        assert_eq!(count.get(), 15);
        assert_eq!(count.get(), 15);
        assert!(!poll(14000, g) && !poll(1000, g));
        assert!(!poll(
            15000,
            Grant {
                confirmed_at: Duration::from_secs(15),
                ..g
            }
        ));
        assert!(!poll(
            15000,
            Grant {
                ack: PlanAck { id: 9, ..g.ack },
                confirmed_at: Duration::from_secs(15),
                ..g
            }
        ));
        assert_eq!(count.get(), 15);
    }
    #[test]
    fn first_delta_next_tick_and_no_probe_per_renewal() {
        let host = SimHost::isolated(0, LEASE).unwrap();
        let s = host.current();
        let mut g = grant(s, Demand::ALL);
        let mut source = LiveSource::default();
        let probes = Cell::new(0);
        let zones = Cell::new(0);
        let reads = Cell::new(0);
        for ms in [0, 981, 1983, 3012, 4015, 5050, 6020] {
            let now = Duration::from_millis(ms);
            source.renew(true, true, true);
            g.confirmed_at = now;
            let sample = source
                .sampler
                .poll(
                    s,
                    Some(g),
                    g,
                    now,
                    || {
                        let mut v = native_metrics::CpuSample::default();
                        if reads.get() > 0 {
                            v.usage = Some(37);
                        }
                        reads.set(reads.get() + 1);
                        v
                    },
                    |_| Default::default(),
                    || {
                        probes.set(probes.get() + 1);
                        Probe::Attempted(None)
                    },
                )
                .unwrap();
            assert_eq!(sample.cpu.as_ref().unwrap().usage, (ms != 0).then_some(37));
            source.zone(|| {
                zones.set(zones.get() + 1);
                Some(50)
            });
        }
        assert_eq!((reads.get(), probes.get(), zones.get()), (7, 2, 2));
    }
    #[test]
    fn cached_limits_do_not_reprobe_or_extend_the_retry_window() {
        let host = SimHost::isolated(0, LEASE).unwrap();
        let s = host.current();
        let g = grant(s, Demand::ALL);
        let mut source = LiveSource::default();
        let count = Cell::new(0);
        for (t, reuse) in [(0, false), (6, true), (7, false)] {
            source.reuse_limits(reuse);
            source
                .sampler
                .poll(
                    s,
                    Some(g),
                    g,
                    Duration::from_secs(t),
                    Default::default,
                    |_| Default::default(),
                    || {
                        count.set(count.get() + 1);
                        Probe::Attempted(None)
                    },
                )
                .unwrap();
        }
        assert_eq!(count.get(), 2);
        assert_eq!(source.sampler.probe_at, Some(Duration::from_secs(7)));
    }
    #[test]
    fn skipped_gate_preserves_next_d0_and_failed_attempt_throttles() {
        let h = SimHost::isolated(0, LEASE).unwrap();
        let s = h.current();
        let g = grant(s, Demand::ALL);
        let mut src = LiveSource::default();
        for (t, awake, second, expected) in [
            (0, false, 1, false),
            (1, true, 2, false),
            (2, true, 1, true),
            (3, true, 1, false),
            (8, true, 1, true),
        ] {
            let p = Cell::new(GpuPoll {
                device: Some((1, awake)),
                metrics: awake,
                limits: false,
            });
            let gate: fn() -> Option<(u64, bool)> = if second == 1 {
                || Some((1, true))
            } else {
                || Some((2, true))
            };
            src.sampler
                .poll(
                    s,
                    Some(g),
                    g,
                    Duration::from_secs(t),
                    Default::default,
                    |_| Default::default(),
                    || LiveSource::probe_if_awake(&p, Some(gate), || None),
                )
                .unwrap();
            assert_eq!(p.get().limits, expected);
            assert_eq!(src.sampler.probe_at.is_some(), t >= 2);
        }
        src.renew(true, true, false);
        assert!(src.sampler.probe_at.is_none());
    }
    #[test]
    fn r30_discard_metrics_on_device_drift_or_sleep() {
        thread_local! {static DEVICE: Cell<Option<(u64, bool)>> = const { Cell::new(None) };}
        let h = SimHost::isolated(0, LEASE).unwrap();
        let s = h.current();
        let g = grant(s, Demand::GPU_METRICS);
        let fields = project(s, LEASE, Some((LEASE, g.plan.id)), g.plan, g.ack)
            .unwrap()
            .gpu
            .unwrap();
        for next in [Some((1, false)), Some((2, true)), None] {
            DEVICE.set(Some((1, true)));
            let mut poll = GpuPoll::default();
            let v = LiveSource::gpu_if_awake(Some(|| DEVICE.get()), &mut poll, fields, |_| {
                DEVICE.set(next);
                native_metrics::GpuSample {
                    usage: Some(81),
                    ..Default::default()
                }
            });
            assert!(v.usage.is_none() && !poll.metrics && poll.device.is_none());
        }
    }
    #[test]
    fn gpu_name_never_opens_a_sleeping_or_unknown_adapter() {
        let h = SimHost::isolated(0, LEASE).unwrap();
        let s = h.current();
        let g = grant(s, Demand::GPU_METRICS);
        let fields = project(s, LEASE, Some((LEASE, g.plan.id)), g.plan, g.ack)
            .unwrap()
            .gpu
            .unwrap();
        for awake in [
            None,
            Some((|| Some((1, false))) as fn() -> Option<(u64, bool)>),
        ] {
            let v = LiveSource::gpu_if_awake(awake, &mut GpuPoll::default(), fields, |_| {
                panic!("GPU reader must remain closed")
            });
            assert!(v.adapter_name.is_none());
        }
        let v = LiveSource::gpu_if_awake(
            Some(|| Some((1, true))),
            &mut GpuPoll::default(),
            fields,
            |f| {
                assert!(f.name && f.utilization);
                native_metrics::GpuSample {
                    adapter_name: Some("GPU".into()),
                    ..Default::default()
                }
            },
        );
        assert_eq!(v.adapter_name.as_deref(), Some("GPU"));
    }
    #[test]
    fn no_discrete_callback_for_non_metric_routes() {
        for (host, mask) in [
            (SimHost::sleeping_discrete(LEASE).unwrap(), Demand::ALL),
            (SimHost::isolated(2, LEASE).unwrap(), Demand::ALL),
            (SimHost::isolated(0, LEASE).unwrap(), Demand::SECOND_FAN),
            (SimHost::isolated(0, LEASE).unwrap(), Demand::FACTORY),
            (
                SimHost::isolated(0, LEASE).unwrap(),
                Demand::ALL & !Demand::GPU_FIELDS,
            ),
        ] {
            let s = host.current();
            let g = grant(s, mask);
            let mut sampler = Sampler::default();
            let sample = sampler
                .poll(
                    s,
                    Some(g),
                    g,
                    Duration::ZERO,
                    Default::default,
                    |_| panic!("GPU opened"),
                    || panic!("NVML opened"),
                )
                .unwrap();
            assert!(sample.gpu.is_none());
        }
    }
}

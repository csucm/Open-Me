//! Read-only projection and demand-driven dispatch of a confirmed registration.
#![forbid(unsafe_code)]
pub mod consumer;
pub mod live;
use openme_protocol::{Checked, Demand, OperationLease, PlanAck, SamplingPlan, Snapshot};
use openrevo_readonly::{
    gpu_capabilities::Capabilities,
    native_metrics::{self, GpuFields},
};

// Compile-check the narrow upstream entry points without calling or exporting them.
const _: fn(GpuFields) -> native_metrics::GpuSample = native_metrics::read_gpu_fields;
const _: fn(&mut native_metrics::CpuReader) -> native_metrics::CpuSample =
    native_metrics::CpuReader::read;

pub struct Projection {
    fields: Demand,
    gpu: Option<GpuFields>,
    limits: bool,
}

pub fn project(
    s: &Snapshot,
    lease: OperationLease,
    active: Option<(OperationLease, u64)>,
    plan: SamplingPlan,
    ack: PlanAck,
) -> Checked<Projection> {
    if !s.valid()
        || lease.generation.0 == 0
        || lease.serial == 0
        || active != Some((lease, plan.id))
        || plan.id == 0
        || plan.previous.is_some_and(|n| n == 0 || n >= plan.id)
        || plan.revision != s.revision
        || plan.profile != s.profile
        || plan.fields.0 == 0
        || ack.fields != plan.fields
        || ack != s.permission(plan.target, plan.fields, plan.id)
    {
        return Err("inactive or mismatched sampling plan");
    }
    let fields = ack.fields;
    let discrete = ack.allow_gpu && ack.sample_gpu && s.discrete_telemetry();
    // Never call a GPU reader with empty fields: opening a session alone can wake a GPU.
    let metrics = fields.has(Demand::GPU_METRICS);
    let gpu = (discrete && fields.has(Demand::GPU_FIELDS)).then_some(GpuFields {
        temperature: fields.has(Demand::GPU_TEMP),
        utilization: metrics,
        clocks: metrics,
        memory: fields.has(Demand::VRAM),
        power: metrics,
        name: metrics,
    });
    Ok(Projection {
        fields,
        gpu,
        limits: discrete && s.tuning_access().discrete && fields.has(Demand::FACTORY),
    })
}

impl Projection {
    pub fn cpu_metrics(&self) -> bool {
        self.fields.has(Demand::CPU_METRICS)
    }
    pub fn fan_channels(&self) -> [bool; 2] {
        [
            self.fields.has(Demand::CPU_FAN),
            self.fields.has(Demand::SECOND_FAN),
        ]
    }
    pub fn discrete_metrics(&self) -> bool {
        self.gpu.is_some()
    }

    // Pure derivation from already supplied limits, never Capabilities::probe().
    pub fn factory_limits(&self, name: &str, default: i32, max: i32) -> Option<(i32, i32)> {
        if !self.limits {
            return None;
        }
        let c = Capabilities::from_limits(name.to_owned(), default, max);
        c.supported.then_some((c.base_max_watts, c.boost_max_watts))
    }
}

pub struct Samples {
    pub cpu: Option<native_metrics::CpuSample>,
    pub gpu: Option<native_metrics::GpuSample>,
    pub factory: Option<(i32, i32)>,
}

// Recheck the exact active plan immediately before dispatch. A previously
// returned Projection alone cannot dispatch, even with an unchanged id.
pub fn dispatch(
    s: &Snapshot,
    lease: OperationLease,
    active: Option<(OperationLease, SamplingPlan)>,
    plan: SamplingPlan,
    ack: PlanAck,
    cpu: impl FnOnce() -> native_metrics::CpuSample,
    gpu: impl FnOnce(GpuFields) -> native_metrics::GpuSample,
    limits: impl FnOnce() -> Option<(String, i32, i32)>,
) -> Checked<Samples> {
    if active != Some((lease, plan)) {
        return Err("registration changed");
    }
    let p = project(s, lease, active.map(|(l, a)| (l, a.id)), plan, ack)?;
    let cpu = p.cpu_metrics().then(cpu).map(consumer::cpu);
    let gpu = p.gpu.map(|fields| {
        let mut v = gpu(fields);
        // Discard unrequested values even if a reader returned a full sample.
        if !fields.name {
            v.adapter_name = None;
        }
        if !fields.temperature {
            v.temperature = None;
        }
        if !fields.utilization {
            v.usage = None;
        }
        if !fields.clocks {
            v.core_mhz = None;
            v.memory_mhz = None;
        }
        if !fields.memory {
            v.memory_total_bytes = None;
            v.memory_used_bytes = None;
        }
        if !fields.power {
            v.power_w = None;
        }
        consumer::gpu(v)
    });
    let factory = p
        .limits
        .then(limits)
        .flatten()
        .and_then(|(name, default, max)| p.factory_limits(&name, default, max));
    Ok(Samples { cpu, gpu, factory })
}

#[cfg(test)]
mod tests {
    use super::*;
    use openme_core_domain::SimHost;
    use openme_protocol::{FanTopology, Revision, SessionGeneration, Target};
    const LEASE: OperationLease = OperationLease {
        generation: SessionGeneration(1),
        serial: 2,
    };
    fn register(host: &mut SimHost, target: Target, mask: u16) -> (SamplingPlan, PlanAck) {
        let s = host.current();
        let fields = s.permission(target, Demand(mask), 1).fields;
        let p = SamplingPlan {
            id: 1,
            previous: None,
            target,
            fields,
            profile: s.profile,
            revision: s.revision,
        };
        (p, host.plan(LEASE, p).unwrap())
    }
    fn route(host: &mut SimHost, target: Target, mask: u16) -> Projection {
        let (plan, ack) = register(host, target, mask);
        project(host.current(), LEASE, Some((LEASE, 1)), plan, ack).unwrap()
    }
    #[test]
    fn sleep_integrated_and_fans_do_not_open_gpu() {
        for mut host in [
            SimHost::sleeping_discrete(LEASE).unwrap(),
            SimHost::isolated(2, LEASE).unwrap(),
        ] {
            let r = route(&mut host, Target::Full, Demand::ALL);
            assert_eq!(r.fan_channels(), [true, true]);
            assert!(r.cpu_metrics() && !r.discrete_metrics());
            assert_eq!(r.factory_limits("RTX 4060", 100, 115), None);
        }
        let mut host = SimHost::isolated(0, LEASE).unwrap();
        let r = route(&mut host, Target::Full, Demand::SECOND_FAN);
        assert_eq!(r.fan_channels(), [false, true]);
        assert!(!r.cpu_metrics() && !r.discrete_metrics());
    }
    #[test]
    fn temperature_memory_and_limits_are_independent() {
        for mask in [
            Demand::GPU_TEMP,
            Demand::GPU_METRICS,
            Demand::VRAM,
            Demand::FACTORY,
        ] {
            let mut host = SimHost::isolated(0, LEASE).unwrap();
            let r = route(&mut host, Target::Full, mask);
            if mask == Demand::FACTORY {
                assert!(!r.discrete_metrics());
                assert_eq!(r.factory_limits("RTX 4060", 100, 115), Some((100, 15)));
                assert_eq!(r.factory_limits("unknown", 100, 115), None);
            } else {
                let g = r.gpu.unwrap();
                assert_eq!(g.temperature, mask == Demand::GPU_TEMP);
                assert_eq!(g.memory, mask == Demand::VRAM);
                assert_eq!(
                    (g.clocks, g.utilization, g.power),
                    (
                        mask == Demand::GPU_METRICS,
                        mask == Demand::GPU_METRICS,
                        mask == Demand::GPU_METRICS
                    )
                );
                assert_eq!(g.name, mask == Demand::GPU_METRICS);
                assert!(!r.limits);
            }
        }
    }
    #[test]
    fn mini_and_single_fan_cannot_expand_the_grant() {
        let mut host = SimHost::isolated(0, LEASE).unwrap();
        let (p, a) = register(&mut host, Target::Mini, Demand::ALL);
        let r = project(host.current(), LEASE, Some((LEASE, 1)), p, a).unwrap();
        assert!(!r.limits && !r.cpu_metrics());
        assert!(r.gpu.is_none_or(|g| g.temperature
            && !g.clocks
            && !g.memory
            && !g.power
            && !g.utilization));
        let mut s = host.current().clone();
        s.fans = FanTopology::Single;
        let p = SamplingPlan {
            target: Target::Full,
            fields: Demand(Demand::SECOND_FAN),
            ..p
        };
        assert!(project(
            &s,
            LEASE,
            Some((LEASE, 1)),
            p,
            s.permission(p.target, p.fields, p.id)
        )
        .is_err());
    }
    #[test]
    fn stale_swapped_or_forged_ack_fails_closed() {
        let mut host = SimHost::isolated(0, LEASE).unwrap();
        let (p, a) = register(&mut host, Target::Full, Demand::GPU_TEMP);
        let valid = Some((LEASE, p.id));
        let check = |active, p, a| project(host.current(), LEASE, active, p, a).is_err();
        assert!(check(None, p, a));
        assert!(check(
            Some((OperationLease { serial: 9, ..LEASE }, 1)),
            p,
            a
        ));
        assert!(check(
            valid,
            SamplingPlan {
                revision: Revision(0),
                ..p
            },
            a
        ));
        assert!(check(valid, SamplingPlan { profile: 2, ..p }, a));
        assert!(check(
            valid,
            p,
            PlanAck {
                sample_gpu: false,
                ..a
            }
        ));
        assert!(check(valid, p, PlanAck { id: 2, ..a }));
    }

    fn counted(
        host: &SimHost,
        active: Option<(OperationLease, SamplingPlan)>,
        p: SamplingPlan,
        a: PlanAck,
        expected: [usize; 3],
    ) -> Checked<Samples> {
        let (mut cpu, mut gpu, mut factory) = (0, 0, 0);
        let result = dispatch(
            host.current(),
            LEASE,
            active,
            p,
            a,
            || {
                cpu += 1;
                native_metrics::CpuSample::default()
            },
            |fields| {
                gpu += 1;
                assert_eq!(fields.name, p.fields.has(Demand::GPU_METRICS));
                native_metrics::GpuSample {
                    temperature: Some(50),
                    usage: Some(80),
                    adapter_name: Some("  GPU\t 42\n ".into()),
                    ..Default::default()
                }
            },
            || {
                factory += 1;
                Some(("RTX 4060".into(), 100, 115))
            },
        );
        assert_eq!([cpu, gpu, factory], expected);
        result
    }

    #[test]
    fn dispatch_never_opens_unauthorized_readers() {
        for mut h in [
            SimHost::sleeping_discrete(LEASE).unwrap(),
            SimHost::isolated(2, LEASE).unwrap(),
        ] {
            let (p, a) = register(&mut h, Target::Full, Demand::ALL);
            counted(&h, Some((LEASE, p)), p, a, [1, 0, 0]).unwrap();
        }
        for (mask, calls) in [
            (Demand::FACTORY, [0, 0, 1]),
            (Demand::SECOND_FAN, [0, 0, 0]),
            (Demand::CPU_TEMP, [0, 0, 0]),
            (Demand::CPU_METRICS, [1, 0, 0]),
            (Demand::ALL & !Demand::GPU_FIELDS, [1, 0, 1]),
            (Demand::GPU_TEMP, [0, 1, 0]),
            (Demand::GPU_METRICS, [0, 1, 0]),
            (Demand::VRAM, [0, 1, 0]),
            (Demand::ALL, [1, 1, 1]),
        ] {
            let mut h = SimHost::isolated(0, LEASE).unwrap();
            let (p, a) = register(&mut h, Target::Full, mask);
            let samples = counted(&h, Some((LEASE, p)), p, a, calls).unwrap();
            assert_eq!(samples.factory, (calls[2] > 0).then_some((100, 15)));
            assert_eq!(samples.cpu.is_some(), calls[0] > 0);
            if let Some(g) = samples.gpu {
                assert_eq!(g.temperature, p.fields.has(Demand::GPU_TEMP).then_some(50));
                assert_eq!(g.usage, p.fields.has(Demand::GPU_METRICS).then_some(80));
                assert_eq!(
                    g.adapter_name.as_deref(),
                    p.fields.has(Demand::GPU_METRICS).then_some("GPU 42")
                );
            }
        }
    }

    #[test]
    fn stale_ack_and_same_id_field_substitution_do_no_work() {
        let mut h = SimHost::isolated(0, LEASE).unwrap();
        let (p, a) = register(&mut h, Target::Full, Demand::ALL);
        let active = Some((LEASE, p));
        for bad in [
            PlanAck { id: 2, ..a },
            PlanAck {
                allow_gpu: false,
                ..a
            },
            PlanAck {
                sample_gpu: false,
                ..a
            },
            PlanAck {
                fields: Demand(Demand::CPU_TEMP),
                ..a
            },
        ] {
            assert!(counted(&h, active, p, bad, [0; 3]).is_err());
        }
        for stale in [
            None,
            Some((OperationLease { serial: 3, ..LEASE }, p)),
            Some((
                LEASE,
                SamplingPlan {
                    fields: Demand(Demand::CPU_TEMP),
                    ..p
                },
            )),
        ] {
            assert!(counted(&h, stale, p, a, [0; 3]).is_err());
        }
        let stale = SamplingPlan {
            revision: Revision(0),
            ..p
        };
        assert!(counted(&h, Some((LEASE, stale)), stale, a, [0; 3]).is_err());
    }
}

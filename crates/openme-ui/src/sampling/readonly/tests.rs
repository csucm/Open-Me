use super::*;
use openme_core_domain::SimHost;
use openme_protocol::SessionGeneration;

const LEASE: OperationLease = OperationLease {
    generation: SessionGeneration(3),
    serial: 9,
};

fn snapshot() -> Snapshot {
    SimHost::isolated(0, LEASE).unwrap().current().clone()
}
fn factory(s: &Snapshot) -> PlanAck {
    s.permission(Target::Full, Demand(Demand::FACTORY), 1)
}
fn scope() -> Scope {
    let s = snapshot();
    Scope {
        lease: LEASE,
        grant: factory(&s),
        profile: 0,
        running_gpu: 1,
        epoch: 0,
        mode: s.mode,
    }
}

#[test]
fn factory_sampling_reads_no_other_fields_and_tracks_applied_mode() {
    let mut s = snapshot();
    let mut adapter = Adapter::default();
    let now = Instant::now();
    for (mode, pl1, tgp) in [(0, 28, 100), (1, 45, 115), (2, 75, 115)] {
        s.mode = mode;
        let mut d = adapter
            .read(&s, LEASE, Target::Full, factory(&s), 0, now, None)
            .unwrap();
        assert_eq!(d.factory.pl1, Some(pl1));
        assert_eq!(d.factory.tgp, Some(tgp));
        d.factory = Default::default();
        assert!(d == Readings::default());
    }
    s.mode = 3;
    assert_eq!(factory(&s).fields.0, 0);
    assert!(!factory(&s).sample_gpu);
}

#[test]
fn sleeping_and_single_gpu_never_acquire_discrete_capabilities() {
    let now = Instant::now();
    for host in [
        SimHost::sleeping_discrete(LEASE).unwrap(),
        SimHost::isolated(2, LEASE).unwrap(),
    ] {
        let s = host.current();
        let mut adapter = Adapter::default();
        let grant = factory(s);
        assert!(!grant.sample_gpu);
        let d = adapter
            .read(s, LEASE, Target::Full, grant, 0, now, None)
            .unwrap();
        assert_eq!(d.factory.pl1, Some(if s.profile == 2 { 32 } else { 45 }));
        assert_eq!(d.factory.tgp, None);
        assert!(adapter.last.unwrap().gpu.is_none());
        let spoof = PlanAck {
            sample_gpu: true,
            allow_gpu: true,
            ..grant
        };
        assert!(adapter
            .read(s, LEASE, Target::Full, spoof, 0, now, None)
            .is_none());
        assert!(adapter.last.is_none());
    }
}

#[test]
fn mini_unknown_bits_and_inconsistent_grants_are_rejected() {
    let s = snapshot();
    let ack = factory(&s);
    let now = Instant::now();
    let mut a = Adapter::default();
    assert!(a.read(&s, LEASE, Target::Mini, ack, 0, now, None).is_none());
    for bad in [
        PlanAck {
            fields: Demand(512),
            ..ack
        },
        PlanAck { id: 0, ..ack },
        PlanAck {
            allow_gpu: false,
            ..ack
        },
        PlanAck {
            sample_gpu: false,
            ..ack
        },
    ] {
        assert!(a.read(&s, LEASE, Target::Full, bad, 0, now, None).is_none());
    }
    let mini = s.permission(Target::Mini, Demand(u16::MAX), 9);
    assert!(!mini.fields.has(Demand::FACTORY));
    let d = a.read(&s, LEASE, Target::Mini, mini, 0, now, None).unwrap();
    assert!(d.factory == FactoryTargets::default() && a.last.is_none());
}

#[test]
fn throttle_failure_timeout_and_future_time_are_distinct() {
    let mut adapter = Adapter::default();
    let k = scope();
    let at = Instant::now();
    let fact = synthetic_power(k, at).unwrap();
    assert_eq!(adapter.targets(k, at, synthetic_power).pl1, Some(45));
    assert_eq!(
        adapter
            .targets(k, at + Duration::from_millis(5999), |_, _| panic!(
                "early read"
            ))
            .pl1,
        Some(45)
    );
    assert!(adapter.targets(k, at + REFRESH, |_, _| None) == FactoryTargets::default());
    assert!(adapter.last.is_none());
    assert_eq!(
        fact.project(k, at + EXPIRY - Duration::from_nanos(1)).pl1,
        Some(45)
    );
    for now in [
        at + EXPIRY,
        at + EXPIRY + REFRESH,
        at - Duration::from_nanos(1),
    ] {
        assert!(fact.project(k, now) == FactoryTargets::default());
    }
    assert!(adapter.targets(k, at + EXPIRY, |_, _| Some(fact)) == FactoryTargets::default());
}

#[test]
fn no_reuse_across_leases_plans_profiles_or_modes() {
    let k = scope();
    let now = Instant::now();
    let fact = synthetic_power(k, now).unwrap();
    for changed in [
        Scope {
            lease: OperationLease {
                generation: SessionGeneration(4),
                ..LEASE
            },
            ..k
        },
        Scope {
            lease: OperationLease {
                serial: 10,
                ..LEASE
            },
            ..k
        },
        Scope {
            grant: PlanAck { id: 2, ..k.grant },
            ..k
        },
        Scope { profile: 1, ..k },
        Scope { epoch: 1, ..k },
        Scope {
            running_gpu: 0,
            ..k
        },
        Scope { mode: 0, ..k },
    ] {
        assert!(fact.project(changed, now) == FactoryTargets::default());
        assert!(
            Adapter::default().targets(changed, now, |_, _| Some(fact))
                == FactoryTargets::default()
        );
    }
    for mode in [0, 1, 3, 4] {
        let bad = Fact {
            source_mode: mode,
            ..fact
        };
        assert!(bad.project(k, now) == FactoryTargets::default());
    }
}

#[test]
fn partial_readings_and_capability_bounds() {
    let k = scope();
    let now = Instant::now();
    let fact = synthetic_power(k, now).unwrap();
    for pl1 in [None, Some(0), Some(255)] {
        let d = Fact { pl1, ..fact }.project(k, now);
        assert_eq!((d.pl1, d.tgp), (None, Some(115)));
    }
    for gpu in [
        None,
        Some((0, 15)),
        Some((115, 0)),
        Some((255, 1)),
        Some((u16::MAX, 5)),
    ] {
        let d = Fact { gpu, ..fact }.project(k, now);
        assert_eq!((d.pl1, d.tgp), (Some(45), None));
    }
    for (default, max) in [(0, 115), (116, 115), (100, 256), (111, 115), (1, 1)] {
        assert_eq!(limits("RTX 40", default, max), None);
    }
    assert_eq!(limits("RTX 20", 100, 115), None);
    assert_eq!(limits("RTX 3050", 115, 115), Some((100, 15)));
    assert_eq!(limits("RTX 4080", 110, 115), Some((110, 5)));
    assert_eq!(limits("RTX 5090", 100, 140), Some((115, 25)));
}

#[test]
fn fan_only_grants_never_request_gpu_and_single_fan_masks_channel_two() {
    use openme_protocol::FanTopology;
    let both = Demand::CPU_FAN | Demand::SECOND_FAN;
    assert_eq!(Demand::SECOND_FAN & Demand::GPU_FIELDS, 0);
    for host in [
        SimHost::isolated(0, LEASE).unwrap(),
        SimHost::sleeping_discrete(LEASE).unwrap(),
        SimHost::isolated(2, LEASE).unwrap(),
    ] {
        let mut s = host.current().clone();
        assert_eq!(s.fans, FanTopology::Dual);
        for bits in [both, Demand::SECOND_FAN] {
            let grant = s.permission(Target::Full, Demand(bits), 1);
            assert_eq!(grant.fields.0, bits);
            assert!(!grant.sample_gpu);
            let mut r = Adapter::default()
                .read(&s, LEASE, Target::Full, grant, 1, Instant::now(), None)
                .unwrap();
            assert_eq!(r.rpm[0].is_some(), bits == both);
            assert!(r.rpm[1].is_some());
            r.rpm = [None; 2];
            assert!(r == Readings::default());
        }
        if s.prefs.running_gpu == 0 {
            let all = s.permission(Target::Full, Demand(Demand::ALL), 1);
            assert!(!all.sample_gpu && all.fields.has(Demand::SECOND_FAN));
            let r = Adapter::default()
                .read(&s, LEASE, Target::Full, all, 0, Instant::now(), None)
                .unwrap();
            assert!(r.rpm.iter().all(Option::is_some));
            if s.profile != 2 {
                assert!(!all.fields.has(Demand::GPU_FIELDS));
                assert_eq!(
                    (r.temp[1], r.mhz[1], r.mhz[2], r.usage[1], r.watts[1]),
                    (None, None, None, None, None)
                );
                assert!(r.memory == openme_ui_core::view::GpuMemory::Unavailable);
            }
            assert!(!s
                .permission(Target::Mini, Demand(Demand::ALL), 1)
                .fields
                .has(Demand::SECOND_FAN | Demand::GPU_FIELDS));
        }
        s.fans = FanTopology::Single;
        let one = s.permission(Target::Full, Demand(both), 2);
        assert_eq!(one.fields.0, Demand::CPU_FAN);
        let r = Adapter::default()
            .read(&s, LEASE, Target::Full, one, 0, Instant::now(), None)
            .unwrap();
        assert!(r.rpm[0].is_some() && r.rpm[1].is_none());
        assert!(!s
            .permission(Target::Mini, Demand(Demand::ALL), 2)
            .fields
            .has(Demand::SECOND_FAN));
        let stale = PlanAck {
            fields: Demand(both),
            ..one
        };
        assert!(Adapter::default()
            .read(&s, LEASE, Target::Full, stale, 0, Instant::now(), None)
            .is_none());
    }
}

#[test]
fn power_sources_change_with_model_and_missing_never_becomes_zero() {
    let now = Instant::now();
    let mut a = Adapter::default();
    for (profile, mode, pl1, tgp) in [
        (0, 1, Some(45), Some(115)),
        (1, 1, Some(52), Some(140)),
        (1, 0, Some(22), Some(115)),
        (2, 2, None, None),
    ] {
        let mut s = SimHost::isolated(profile, LEASE).unwrap().current().clone();
        s.mode = mode;
        let p = s.permission(Target::Full, Demand(Demand::ALL), 2);
        let d = a.read(&s, LEASE, Target::Full, p, 4, now, None).unwrap();
        assert_eq!((d.factory.pl1, d.factory.tgp), (pl1, tgp));
        assert_eq!(d.watts[0].is_some(), pl1.is_some());
        assert!(d.rpm.iter().all(Option::is_some));
        if profile == 1 && mode == 1 {
            assert_eq!(d.watts[1], d.usage[1].map(|u| u * 140 / 100));
        }
    }
}

use super::*;
use openme_core_domain::SimHost;
use openme_protocol::{SessionGeneration, Target};
const KEY: OperationLease = OperationLease {
    generation: SessionGeneration(7),
    serial: 1,
};
fn pair(profile: usize, mask: u16) -> (Snapshot, Grant, Supplement, Samples) {
    let s = SimHost::isolated(profile, KEY).unwrap().current().clone();
    let ack = s.permission(Target::Full, Demand(mask), 1);
    let plan = SamplingPlan {
        id: 1,
        previous: None,
        target: Target::Full,
        profile,
        revision: s.revision,
        fields: ack.fields,
    };
    let g = Grant {
        lease: KEY,
        plan,
        ack,
        confirmed_at: Duration::ZERO,
    };
    let m = GpuSample {
        temperature: Some(52),
        usage: Some(43),
        memory_used_bytes: Some(9_950_000_000),
        memory_total_bytes: Some(16_000_000_000),
        ..Default::default()
    };
    let e = Supplement {
        integrated_ready: false,
        grant: g,
        at: Duration::ZERO,
        epoch: s.switching.epoch,
        mode: s.mode,
        running: s.prefs.running_gpu,
        pl1: Some(41),
        cached_limits: Some((90, 15)),
        cpu_temp: Some(72),
        rpm: [Some(0), Some(2200)],
        battery: Some(0),
        plugged: Some(false),
        integrated: Some(m.clone()),
        reserved: Some(500_000_000),
    };
    let v = Samples {
        cpu: None,
        gpu: Some(m),
        factory: None,
    };
    (s, g, e, v)
}
#[test]
fn thermal_reference_needs_current_board_and_demand() {
    let (s, g, mut e, _) = pair(0, Demand::CPU_TEMP);
    let mut src = LiveSource::default();
    let never = || panic!("unexpected PDH read");
    let z = Duration::ZERO;
    let r = src
        .readings_with(&s, Some(g), g, z, Some(&e), never)
        .unwrap();
    assert_eq!((r.temp[0], r.cpu_temp_thermal_zone), (Some(72), false));
    e.cpu_temp = None;
    e.epoch += 1;
    assert_eq!(
        src.readings_with(&s, Some(g), g, z, Some(&e), never)
            .unwrap()
            .temp[0],
        None
    );
    e.epoch -= 1;
    let r = src
        .readings_with(&s, Some(g), g, z, Some(&e), || Some(48))
        .unwrap();
    assert_eq!((r.temp[0], r.cpu_temp_thermal_zone), (Some(48), true));
    assert_eq!(
        src.readings_with(&s, Some(g), g, z, Some(&e), never)
            .unwrap(),
        r
    );
    assert!(src.readings_with(&s, None, g, z, Some(&e), never).is_err());
    let renewed = src
        .readings_with(&s, Some(g), g, z, Some(&e), || Some(52))
        .unwrap();
    assert_eq!(renewed.temp[0], Some(52));
    let refreshed = src
        .readings_with(&s, Some(g), g, live::REFRESH, Some(&e), || None)
        .unwrap();
    assert_eq!(
        (refreshed.temp[0], refreshed.cpu_temp_thermal_zone),
        (None, false)
    );
    for val in [None, Some(0), Some(125)] {
        let mut live = LiveSource::default();
        let r = live
            .readings_with(&s, Some(g), g, z, Some(&e), || val)
            .unwrap();
        assert_eq!((r.temp[0], r.cpu_temp_thermal_zone), (None, false));
        assert_eq!(
            live.readings_with(&s, Some(g), g, z, Some(&e), never)
                .unwrap(),
            r
        );
    }
    assert!(src
        .readings_with(&s, Some(g), g, EXPIRY, Some(&e), never)
        .is_err());
    let (s, g, mut e, _) = pair(0, Demand::CPU_FAN);
    e.cpu_temp = None;
    assert_eq!(
        src.readings_with(&s, Some(g), g, EXPIRY, Some(&e), never)
            .err(),
        Some("stale sampling grant")
    );
    assert_eq!(
        LiveSource::default()
            .readings_with(&s, Some(g), g, z, Some(&e), never)
            .unwrap()
            .temp[0],
        None
    );
}
#[test]
fn r33_5060_factory_targets_follow_the_observed_limits_and_mode() {
    let (mut s, g, mut e, mut v) = pair(0, Demand::FACTORY);
    let projection = crate::project(&s, KEY, Some((KEY, g.plan.id)), g.plan, g.ack).unwrap();
    v.factory = projection.factory_limits("NVIDIA GeForce RTX 5060 Laptop GPU", 50, 115);
    assert_eq!(v.factory, Some((100, 15)));
    e.cached_limits = None;
    e.pl1 = Some(145);
    for (mode, watts) in [(0, 100), (1, 115), (2, 115)] {
        s.mode = mode;
        e.mode = mode;
        let r = project_ui(&s, g, Duration::ZERO, &v, Some(&e));
        assert_eq!((r.pl1, r.tgp), (Some(145), Some(watts)));
    }
    v.factory = None;
    let r = project_ui(&s, g, Duration::ZERO, &v, Some(&e));
    assert_eq!((r.pl1, r.tgp), (Some(145), None));
}
#[test]
fn independent_targets_and_epoch_scope() {
    let (mut s, g, mut e, v) = pair(0, Demand::FACTORY);
    let read = |s: &Snapshot, e: &Supplement| {
        let r = project_ui(s, g, Duration::ZERO, &v, Some(e));
        (r.pl1, r.tgp)
    };
    assert_eq!(read(&s, &e), (Some(41), Some(105)));
    e.pl1 = None;
    assert_eq!(read(&s, &e), (None, Some(105)));
    s.mode = 0;
    assert_eq!(read(&s, &e), (None, None));
    e.mode = 0;
    assert_eq!(read(&s, &e), (None, Some(90)));
    e.pl1 = Some(45);
    e.cached_limits = None;
    assert_eq!(read(&s, &e), (Some(45), None));
    e.epoch += 1;
    assert_eq!(read(&s, &e), (None, None));
}
#[test]
fn integrated_memory_and_fan_two_are_independent() {
    let (s, g, e, v) = pair(2, Demand::SECOND_FAN);
    assert_eq!(
        project_ui(&s, g, Duration::ZERO, &v, Some(&e)),
        Readings {
            rpm: [None, Some(2200)],
            ..Default::default()
        }
    );
    let (s, g, mut e, v) = pair(2, Demand::ALL);
    let r = project_ui(&s, g, Duration::ZERO, &v, Some(&e));
    assert_eq!(
        r.memory,
        Memory {
            shared: true,
            used: Some(9_950_000_000),
            limit: Some(16_000_000_000),
            reserved: Some(500_000_000)
        }
    );
    assert_eq!(
        (r.rpm, r.pl1, r.tgp, r.battery),
        ([Some(0), Some(2200)], Some(41), None, Some(0))
    );
    e.integrated.as_mut().unwrap().memory_used_bytes = Some(u64::MAX);
    assert_eq!(
        project_ui(&s, g, Duration::ZERO, &v, Some(&e)).memory.used,
        None
    );
    assert_eq!(project_ui(&s, g, EXPIRY, &v, Some(&e)), Readings::default());
}
#[test]
fn invalid_and_unauthorized_fields_never_reach_views() {
    let (s, g, _, mut v) = pair(0, Demand::GPU_METRICS | Demand::CPU_METRICS);
    v.cpu = Some(CpuSample {
        mhz: Some(u32::MAX),
        usage: Some(101),
        power_w: Some(f32::NAN),
        power_estimated: true,
    });
    let m = v.gpu.as_mut().unwrap();
    m.usage = Some(102);
    m.power_w = Some(-1.0);
    assert_eq!(
        project_ui(&s, g, Duration::ZERO, &v, None),
        Readings::default()
    );
}

#[test]
fn adapter_names_require_authorized_metrics_and_current_source() {
    assert_eq!(clean_model(" \0\t\n "), None);
    assert_eq!(clean_model(&"界".repeat(100)).unwrap().chars().count(), 96);
    for profile in [0, 2] {
        for field in [Demand::GPU_METRICS, Demand::GPU_TEMP, Demand::VRAM] {
            let (s, g, mut e, mut v) = pair(profile, field);
            v.gpu.as_mut().unwrap().adapter_name = Some("  RTX\t 4060\n".into());
            e.integrated.as_mut().unwrap().adapter_name = Some("  Iris\u{2028} Xe ".into());
            let name = project_ui(&s, g, Duration::ZERO, &v, Some(&e)).adapter_name;
            assert_eq!(
                name.as_deref(),
                (field == Demand::GPU_METRICS).then_some(if profile == 2 {
                    "Iris Xe"
                } else {
                    "RTX 4060"
                })
            );
            let mut denied = g;
            denied.ack.allow_gpu = false;
            e.grant = denied;
            assert!(project_ui(&s, denied, Duration::ZERO, &v, Some(&e))
                .adapter_name
                .is_none());
            if profile == 2 {
                e.grant = g;
                assert!(project_ui(&s, g, EXPIRY, &v, Some(&e))
                    .adapter_name
                    .is_none());
            }
        }
    }
}

#[test]
fn r26_integrated_requires_current_core_frame() {
    let (mut s, mut g, mut e, v) = pair(0, Demand::ALL);
    s.panel_route = Some(openme_protocol::PanelRoute::External);
    s.panel_read.display = openme_protocol::DisplayTopology::Integrated;
    g.ack = s.permission(Target::Full, Demand(Demand::ALL), 1);
    e.grant = g;
    assert!(g.ack.allow_gpu && !g.ack.sample_gpu);
    assert_eq!(
        project_ui(&s, g, Duration::ZERO, &v, Some(&e)).usage[1],
        None
    );
    e.integrated_ready = true;
    assert_eq!(
        project_ui(&s, g, Duration::ZERO, &v, Some(&e)).usage[1],
        Some(43)
    );
    assert_eq!(project_ui(&s, g, EXPIRY, &v, Some(&e)).usage[1], None);
    s.panel_read.display = openme_protocol::DisplayTopology::Unconfirmed;
    assert_eq!(
        project_ui(&s, g, Duration::ZERO, &v, Some(&e)).usage[1],
        None
    );
}

#[test]
fn r30_panel_only_metrics_with_zero_factory_authority() {
    let (mut s, mut g, mut e, v) = pair(0, Demand::ALL);
    s.gpu = 0;
    s.prefs.running_gpu = 0;
    s.switching = openme_protocol::GpuSwitch {
        status: openme_protocol::GpuStatus::PanelOnly,
        epoch: 3,
        ..Default::default()
    };
    g.ack = s.permission(Target::Full, Demand(Demand::ALL), 1);
    g.plan.fields = g.ack.fields;
    e.grant = g;
    e.running = 0;
    e.epoch = 3;
    let projection = project(&s, KEY, Some((KEY, 1)), g.plan, g.ack).unwrap();
    assert!(projection.discrete_metrics() && !projection.limits);
    let r = project_ui(&s, g, Duration::ZERO, &v, Some(&e));
    assert_eq!(r.temp[1], Some(52));
    assert_eq!(r.usage[1], Some(43));
    assert_eq!(r.rpm, [Some(0), Some(2200)]);
    assert!(!g.ack.fields.has(Demand::FACTORY));
    assert_eq!((r.pl1, r.tgp), (Some(41), None));
    s.withdraw_panel_telemetry().unwrap();
    assert!(project(&s, KEY, Some((KEY, 1)), g.plan, g.ack).is_err());
}

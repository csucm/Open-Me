use super::*;
use crate::HardwareAdapter;
use openme_core_domain::{Backend, SimHost};
use openme_protocol::{OperationLease, Persistence, Request, RequestId, SessionGeneration};

fn snapshot(profile: usize) -> Snapshot {
    SimHost::isolated(
        profile,
        OperationLease {
            generation: SessionGeneration(1),
            serial: 1,
        },
    )
    .unwrap()
    .current()
    .clone()
}

fn confirmed(gpu_readback: Option<u8>) -> ResultFacts {
    ResultFacts {
        settlement: 1,
        device: 4,
        persistence: Persistence {
            state: 1,
            target: None,
            write_attempted: None,
        },
        readback_observed: None,
        gpu_readback,
        error: None,
        warning: None,
        tuning: None,
    }
}

#[test]
fn q69_charge_confirmed_checks_only_permit_a_valid_observation_delta() {
    use openme_protocol::{ChargePhase, ChargeRoute, Signal};
    let mut base = snapshot(0);
    base.charge.nvram_modern = Signal::On;
    base.charge.support6_bit3 = Signal::On;
    let facts = confirmed(None);
    for n in [60, 80, 100] {
        let cmd = Command::Battery(n);
        let check = |s: &Snapshot| {
            check_confirmed(&base, &cmd, s, Outcome::ReadbackConfirmed, Some(&facts))
        };
        let mut read = cmd.apply(&base).unwrap();
        read.charge.gate_active = Signal::Off;
        read.charge.reached = Signal::Off;
        read.charge.override_owned = Signal::Off;
        check(&read).unwrap();
        for mutate in [
            (|s: &mut Snapshot| s.percent = Some(if s.percent == Some(60) { 80 } else { 60 }))
                as fn(&mut Snapshot),
            |s| s.revision.0 += 1,
            |s| s.low = !s.low,
            |s| s.charge.route = ChargeRoute::Pending,
            |s| s.charge.nvram_modern = Signal::Unknown,
            |s| s.charge.phase = ChargePhase::Observed,
            |s| s.charge.phase = ChargePhase::Failed,
            |s| s.charge.phase = ChargePhase::RolledBack,
        ] {
            let mut bad = read.clone();
            mutate(&mut bad);
            assert!(check(&bad).is_err());
        }
    }
}

#[test]
fn battery_white_and_gpu_require_evidence() {
    let s = snapshot(0);
    for (n, mode) in [
        (60, BatteryHealthMode::Station),
        (80, BatteryHealthMode::Balance),
        (100, BatteryHealthMode::LongLife),
    ] {
        let cmd = Command::Battery(n);
        assert!(matches!(map(&s,&cmd),Ok(Intent::Battery(m)) if m==mode));
        let actual = cmd.apply(&s).unwrap();
        let check = |f: &ResultFacts| {
            check_confirmed(&s, &cmd, &actual, Outcome::ReadbackConfirmed, Some(f))
        };
        let mut f = confirmed(None);
        check(&f).unwrap();
        f.persistence = Persistence {
            state: 4,
            target: Some(1),
            write_attempted: Some(true),
        };
        check(&f).unwrap(); // device readback independent of preference write failure
        f.device = 3;
        assert!(check(&f).is_err());
        assert!(check_confirmed(
            &s,
            &cmd,
            &s,
            Outcome::ReadbackConfirmed,
            Some(&confirmed(None))
        )
        .is_err());
    }
    assert!(map(&s, &Command::Battery(61)).is_err());
    let white = snapshot(1);
    assert!(matches!(
        map(&white, &Command::White(2)),
        Ok(Intent::White(2))
    ));
    assert!(map(&white, &Command::White(-1)).is_err());
    let cmd = Command::White(2);
    let actual = cmd.apply(&white).unwrap();
    let mut f = confirmed(None);
    f.device = 3;
    f.readback_observed = Some(1);
    assert!(check_confirmed(&white, &cmd, &actual, Outcome::CommandSent, Some(&f)).is_err());
    assert!(check_confirmed(&white, &cmd, &actual, Outcome::ReadbackConfirmed, None).is_err());
    for cmd in [Command::ReadGpu, s.select_gpu(0), s.select_gpu(2)] {
        let actual = cmd.apply(&s).unwrap();
        let kind = if matches!(map(&s, &cmd), Ok(Intent::Gpu { hot: true, .. })) {
            2
        } else {
            1
        };
        for v in [None, Some(1), Some(2)] {
            assert_eq!(
                check_confirmed(
                    &s,
                    &cmd,
                    &actual,
                    Outcome::ReadbackConfirmed,
                    Some(&confirmed(v))
                )
                .is_ok(),
                v == Some(kind)
            );
        }
    }
    assert!(map(&s, &s.select_gpu(3)).is_err());
    let mut stale = s.select_gpu(0);
    if let Command::Gpu { epoch, .. } = &mut stale {
        *epoch += 1;
    }
    assert!(map(&s, &stale).is_err());
    assert!(map(&snapshot(2), &Command::ReadGpu).is_err());
}

#[test]
fn gpu_requires_live_status() {
    let mut status = GpuModeHardwareStatus {
        current_mode: "hybrid".into(),
        raw_value: 0,
        platform: String::new(),
        cpu_name: String::new(),
        hardware_read: false,
        error: None,
    };
    assert!(Route::observed(&status).is_err());
    status.hardware_read = true;
    assert_eq!(Route::observed(&status), Ok(Route::Hybrid));
    status.error = Some("failed".into());
    assert!(Route::observed(&status).is_err());
    status.error = None;
    status.current_mode = "unknown".into();
    assert!(Route::observed(&status).is_err());
}

fn refresh(s: &Snapshot) -> Command {
    Command::BeginRefresh {
        display: s.display.clone(),
        expected_hz: s.refresh,
        target_hz: if s.refresh == 60 { 165 } else { 60 },
    }
}

#[test]
fn internal_monitor_and_profile_conversion() {
    let s = snapshot(0);
    let intent = map(&s, &refresh(&s)).unwrap();
    let mut monitor = DisplayMonitor {
        device_name: "fixture".into(),
        friendly_name: String::new(),
        is_primary: true,
        is_internal: true,
        width: 1920,
        height: 1080,
        current_hz: s.refresh.into(),
        supported_rates: vec![60, 165],
    };
    assert_eq!(
        intent.refresh_device(std::slice::from_ref(&monitor)),
        Ok("fixture")
    );
    assert!(intent
        .refresh_device(&[monitor.clone(), monitor.clone()])
        .is_err());
    monitor.current_hz = 144;
    assert!(intent.refresh_device(&[monitor]).is_err());
    let t = s.book.saved;
    let Intent::Tuning { profile: p, .. } = map(&s, &Command::ApplyTuning(t)).unwrap() else {
        panic!()
    };
    assert_eq!(
        [
            p.cpu_pl1_watts.into(),
            p.cpu_pl2_watts.into(),
            p.cpu_pl4_watts.into(),
            p.cpu_temp_target.into(),
            p.gpu_ctgp_watts.into(),
            p.gpu_db_watts.into(),
            p.gpu_core_offset_mhz,
            p.gpu_mem_offset_mhz,
            p.fan_ramp_speed_ms.into()
        ],
        t.values
    );
    for (curve, duties) in [p.cpu_fan_curve, p.gpu_fan_curve].iter().zip(t.fans) {
        assert_eq!(curve.len(), 8);
        for (i, v) in curve.iter().enumerate() {
            assert_eq!(
                (i32::from(v.temp), v.duty),
                (openme_model::TEMPS[i], duties[i])
            );
        }
    }
    let mut bad = t;
    bad.values[2] = i32::MAX;
    assert!(map(&s, &Command::ApplyTuning(bad)).is_err());
    for (effect, code) in [(Effect::Off, 0), (Effect::Static, 1), (Effect::Rainbow, 2)] {
        assert!(
            matches!(map(&s,&Command::Lighting(effect)),Ok(Intent::KeyboardEffect(n)) if n==code)
        );
    }
}

#[test]
fn all_mapped_requests_remain_inert_without_session() {
    let s = snapshot(0);
    for cmd in [
        Command::Mode(1),
        Command::Battery(60),
        Command::ReadGpu,
        s.select_gpu(2),
        Command::ApplyTuning(s.book.saved),
        Command::White(1),
        Command::Lighting(Effect::Static),
        Command::RgbLevel(1),
        refresh(&s),
    ] {
        let mut base = snapshot(usize::from(matches!(cmd, Command::White(_))));
        let before = base.clone();
        let r = Request {
            revision: base.revision,
            request_id: RequestId(1),
            command: cmd,
        };
        assert_eq!(
            HardwareAdapter::default().execute(r, &mut base).err(),
            Some("device session not authorized")
        );
        assert_eq!(base, before);
    }
}

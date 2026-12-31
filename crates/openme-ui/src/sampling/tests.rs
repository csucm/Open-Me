use super::*;

#[test]
fn ec_fields_drive_renewals_and_modal_ticks_never_repeat_a_frame() {
    for field in [Demand::CPU_TEMP, Demand::CPU_FAN, Demand::SECOND_FAN] {
        assert!(fan_tick(Demand(field)));
    }
    assert!(!fan_tick(Demand(Demand::BATTERY)));
}

#[cfg(feature = "candidate")]
#[test]
fn consumed_board_grant_is_only_fresh_for_the_first_read() {
    let mut c = Clock {
        lease: OperationLease {
            generation: openme_protocol::SessionGeneration(1),
            serial: 2,
        },
        target: Target::Full,
        profile: 0,
        running_gpu: 0,
        gpu_epoch: 1,
        fans: openme_protocol::FanTopology::Unknown,
        factory_mode: None,
        grant: PlanAck {
            id: 7,
            fields: Demand(Demand::CPU_TEMP | Demand::CPU_FAN),
            allow_gpu: false,
            sample_gpu: false,
        },
    };
    assert!(board_is_fresh(c, None));
    assert!(!board_is_fresh(c, Some(7)));
    assert!(board_is_fresh(c, Some(6)));
    c.grant.fields = Demand(Demand::BATTERY);
    assert!(board_is_fresh(c, Some(7)));
    c.grant.allow_gpu = true;
    c.grant.fields = Demand(Demand::VRAM);
    assert!(!board_is_fresh(c, Some(7)));
    c.grant.sample_gpu = true;
    assert!(board_is_fresh(c, Some(7)));
}
#[test]
fn r26_hold_shared_data_only_until_the_next_board_reply() {
    let mut state = State::default();
    state.shared_gpu = true;
    let mut first = Readings::default();
    first.temp[1] = Some(44);
    first.usage[1] = Some(19);
    first.mhz[1] = Some(1000);
    first.models[1] = Some("Integrated".into());
    first.memory = view::GpuMemory::Shared {
        used: Some(250),
        limit: Some(500),
        reserved: None,
    };
    let fields = Demand(Demand::GPU_FIELDS);
    publish_reading(&mut state, fields, 1, first.clone(), true);
    publish_reading(&mut state, fields, 2, Readings::default(), false);
    assert!(first == state.readings);
    publish_reading(&mut state, fields, 3, Readings::default(), true);
    assert!(state.readings == Readings::default());
}

#[test]
fn rebinding_uses_the_remaining_period_including_overdue_pulses() {
    let now = Instant::now();
    for (ms, expected) in [(0, 1000), (250, 750), (999, 1), (1001, 1)] {
        assert_eq!(
            remaining_ms(now, now + Duration::from_millis(ms), 1000),
            expected
        );
    }
}

#[test]
fn changed_factory_mode_reads_immediately_without_advancing_a_recent_slot() {
    assert!(factory_refresh(Some(1), Some(2)));
    assert!(factory_refresh(None, Some(0)));
    assert!(!factory_refresh(Some(1), Some(1)));
    assert!(factory_refresh(Some(1), None));
    assert!(!factory_refresh(None, None));
    let start = Instant::now();
    let (initial, _) = Cadence::next(None, start, true).unwrap();
    let (again, advance) =
        Cadence::next(Some(initial), start + Duration::from_millis(749), true).unwrap();
    assert_eq!(advance, 0);
    assert_eq!(again.slot_started, start);
    assert_eq!(
        Cadence::next(Some(initial), start + Duration::from_millis(750), true)
            .unwrap()
            .1,
        1
    );
}

#[test]
fn delayed_board_tick_uses_real_elapsed_time_without_filling_gaps() {
    let start = Instant::now();
    let prior = Cadence::next(None, start, true).unwrap().0;
    for (ms, advance) in [(1100, 1), (1749, 1), (1750, 2), (2900, 3)] {
        let now = start + Duration::from_millis(ms);
        let (next, steps) = Cadence::next(Some(prior), now, false).unwrap();
        assert_eq!(steps, advance);
        assert_eq!(next.last_read, now);
        assert!(Cadence::next(Some(next), now, false).is_none());
    }
}

#[test]
fn regular_samples_reuse_one_background_reader_and_expire_at_the_original_deadline() {
    use openme_protocol::{BoardFrame, BoardValues, SessionGeneration};
    use std::sync::Mutex;
    static READER: Mutex<Option<std::thread::ThreadId>> = Mutex::new(None);
    fn asleep() -> Option<(u64, bool)> {
        let id = std::thread::current().id();
        let mut reader = READER.lock().unwrap();
        assert_eq!(*reader.get_or_insert(id), id);
        Some((42, false))
    }

    let lease = OperationLease {
        generation: SessionGeneration(1),
        serial: 1,
    };
    let core = openme_core_domain::SimHost::isolated(0, lease).unwrap();
    let s = core.current();
    let target = Target::Full;
    let grant = s.permission(target, Demand(Demand::GPU_METRICS | Demand::CPU_FAN), 1);
    let plan = SamplingPlan {
        id: 1,
        previous: None,
        target,
        fields: grant.fields,
        profile: s.profile,
        revision: s.revision,
    };
    let c = Clock {
        lease,
        target,
        profile: s.profile,
        running_gpu: s.prefs.running_gpu,
        gpu_epoch: s.switching.epoch,
        fans: s.fans,
        factory_mode: None,
        grant,
    };
    let frame = BoardFrame::project(
        s,
        grant,
        BoardValues {
            rpm: [Some(2190), None],
            ..Default::default()
        },
    );
    let mut sampler = MockSampler::default();
    let at = Instant::now();
    sampler.adapter.install(s, lease, plan, frame, at).unwrap();
    sampler.adapter.mock_gate(asleep);
    sampler.clock = Some(c);
    assert!(!sampler.defer_board_tick(at));
    let mut state = State::default();
    for tick in 1..=2 {
        let slot = Slot {
            cadence: Cadence::next(None, at, true).unwrap().0,
            advance: 1,
            tick,
            first: false,
            fresh_board: tick == 1,
        };
        sampler.launch(c, s, slot).unwrap();
        assert!(sampler.sample_handle().is_some());
        assert!(sampler.launch(c, s, slot).is_err());
        assert!(sampler.defer_board_tick(at + Duration::from_millis(499)));
        assert!(!sampler.fan_due);
        for ms in [1000, 1020] {
            assert!(sampler.defer_board_tick(at + Duration::from_millis(ms)));
            assert!(sampler.fan_due);
        }
        assert!(std::mem::take(&mut sampler.fan_due));
        let mut f = sampler.flight.take().unwrap();
        let begin = Instant::now();
        while !f.done() && begin.elapsed() < Duration::from_secs(3) {
            std::thread::yield_now();
        }
        assert!(f.accepts(Some(c), s, Instant::now()));
        assert!(!f.accepts(None, s, at));
        assert!(!f.accepts(Some(c), s, at + restricted_readonly::live::EXPIRY));
        assert!(!f.accepts(
            Some(Clock {
                gpu_epoch: c.gpu_epoch + 1,
                ..c
            }),
            s,
            at
        ));
        let mut newer = s.clone();
        newer.revision.0 += 1;
        assert!(!f.accepts(Some(c), &newer, at));
        assert!(f.keep_history(&newer, at));
        assert!(!f.keep_history(&newer, at + restricted_readonly::live::EXPIRY));
        newer.switching.epoch += 1;
        assert!(!f.keep_history(&newer, at));
        let result = f.collect(&mut sampler.adapter).unwrap();
        assert_eq!(result.rpm[0], slot.fresh_board.then_some(2190));
        publish_reading(&mut state, grant.fields, tick, result, slot.fresh_board);
        assert_eq!(state.readings.rpm[0], Some(2190));
    }
    assert_ne!(READER.lock().unwrap().unwrap(), std::thread::current().id());
    sampler.shutdown();
    assert!(sampler.worker.is_none() && sampler.sample_handle().is_none());
}

#[test]
fn moving_and_sizing_defer_busy_ui_without_dispatching_io_or_paint() {
    let hwnd = HWND(std::ptr::dangling_mut());
    for pulse in [shell::ModalPulse::Moving, shell::ModalPulse::Sizing] {
        let gate = Gate {
            period_ms: 1000,
            hwnd,
            timer: FIRST_TIMER,
            check_from: Instant::now() - Duration::from_secs(2),
            short: false,
            pending: false,
        };
        GATE.set(Some(gate));
        let prior = CONFLICTS.get();
        APP.with(|cell| {
            let _busy = cell.borrow_mut();
            assert!(unsafe { sync_timer(hwnd, pulse) });
        });
        assert_eq!(CONFLICTS.get(), prior + 1);
        assert!(GATE.take().unwrap().pending);
    }
    CONFLICTS.take();
    CHECKS.take();
}

fn custom_after_turbo(turbo: &openme_protocol::Snapshot) -> openme_protocol::Snapshot {
    use openme_protocol::{CpuFans, CpuThermal, GpuPower};
    Command::ApplyCpuFans {
        active: turbo.book.active.clone(),
        baseline_id: 1,
        pl1: 45,
        pl2: 65,
        pl4: 130,
        thermal: CpuThermal::Keep,
        fans: CpuFans::KeepFactory,
        gpu_power: GpuPower::Keep,
        offsets: None,
        ramp_smooth: false,
        ramp_ms: 1000,
    }
    .apply(turbo)
    .unwrap()
}

#[test]
fn custom_round_trip_preserves_five_graphs_but_renews_board_permission() {
    use openme_protocol::{BoardFrame, SessionGeneration};
    let lease = OperationLease {
        generation: SessionGeneration(1),
        serial: 1,
    };
    let core = openme_core_domain::SimHost::isolated(0, lease).unwrap();
    let balanced = Command::Mode(1).apply(core.current()).unwrap();
    let turbo = Command::PrepareCustomTurbo.apply(&balanced).unwrap();
    let custom = custom_after_turbo(&turbo);
    let back = Command::Mode(1).apply(&custom).unwrap();
    let mut state = State::default();
    state.readings.watts = [Some(36), Some(58)];
    state.readings.memory = view::GpuMemory::Measured { used: 2, limit: 8 };
    state.readings.rpm = [Some(1900), Some(2300)];
    state.trends.push(1, &state.readings);
    state.trends.push(2, &state.readings);
    let history = state.trends.clone();
    let cards = state.readings.clone();
    let mut ad = Adapter::default();
    let now = Instant::now();
    let mut previous: Option<PlanAck> = None;
    for (index, s) in [&balanced, &turbo, &custom, &back].into_iter().enumerate() {
        let (target, fields) = session_fields(s).unwrap();
        let id = index as u64 + 1;
        let grant = s.permission(target, fields, id);
        assert_eq!(fields.has(Demand::FACTORY), s.mode != 3);
        if let Some(old) = previous {
            let current = s.permission(target, fields, old.id);
            assert!(same_metrics(old, current));
            assert!(!same_metrics(
                old,
                PlanAck {
                    sample_gpu: !current.sample_gpu,
                    ..current
                }
            ));
            assert!(!same_metrics(
                old,
                PlanAck {
                    fields: Demand(fields.0 & !Demand::VRAM),
                    ..current
                }
            ));
            assert!(ad.continuity(s, lease, target, old, now));
            assert!(!ad.valid_frame(s) && ad.renew(s, now));
            ad.clear_old_mode(s.mode, &mut state.readings);
            ad.retain(&mut state.readings, fields, now);
            state.trends.retain(fields);
            assert!(state.readings == cards && state.trends == history);
        }
        let plan = SamplingPlan {
            id,
            previous: previous.map(|a| a.id),
            target,
            fields,
            profile: s.profile,
            revision: s.revision,
        };
        ad.install(
            s,
            lease,
            plan,
            BoardFrame::project(s, grant, Default::default()),
            now,
        )
        .unwrap();
        assert!(ad.valid_frame(s));
        if s.mode < 3 {
            state.readings.factory.pl1 = Some(60);
        }
        previous = Some(grant);
    }
}

#[test]
fn in_flight_mode_change_keeps_history_but_not_old_factory_or_late_data() {
    use openme_protocol::{BoardFrame, BoardValues, SessionGeneration};
    let lease = OperationLease {
        generation: SessionGeneration(1),
        serial: 1,
    };
    let core = openme_core_domain::SimHost::isolated(0, lease).unwrap();
    let old = Command::Mode(1).apply(core.current()).unwrap();
    let turbo = Command::Mode(2).apply(&old).unwrap();
    let custom = custom_after_turbo(&turbo);
    // Without GPU metrics, dropping FACTORY also revokes sample_gpu.
    // A full panel keeps GPU metrics enabled across the mode change.
    let fans_only = Demand(Demand::CPU_FAN | Demand::SECOND_FAN | Demand::FACTORY);
    let fields = Demand(fans_only.0 | Demand::GPU_METRICS);
    let start = Instant::now();
    let cadence = Cadence::next(None, start, true).unwrap().0;
    let launch =
        |sampler: &mut MockSampler, s: &openme_protocol::Snapshot, id: u64, fields: Demand| {
            let target = Target::Full;
            let grant = s.permission(target, fields, id);
            let plan = SamplingPlan {
                id,
                previous: (id > 1).then_some(id - 1),
                target,
                fields: grant.fields,
                profile: s.profile,
                revision: s.revision,
            };
            let frame = BoardFrame::project(
                s,
                grant,
                BoardValues {
                    rpm: [Some(2000 + id as u16), Some(2400)],
                    pl1: Some(60),
                    ..Default::default()
                },
            );
            sampler
                .adapter
                .install(s, lease, plan, frame, Instant::now())
                .unwrap();
            sampler.adapter.mock_gate(|| Some((42, false)));
            let clock = Clock {
                lease,
                target,
                profile: s.profile,
                running_gpu: s.prefs.running_gpu,
                gpu_epoch: s.switching.epoch,
                fans: s.fans,
                factory_mode: grant.fields.has(Demand::FACTORY).then_some(s.mode),
                grant,
            };
            sampler.clock = Some(clock);
            let slot = Slot {
                cadence,
                advance: 1,
                tick: id,
                first: false,
                fresh_board: true,
            };
            sampler.launch(clock, s, slot).unwrap();
            clock
        };
    let finish = |sampler: &mut MockSampler| {
        let mut flight = sampler.flight.take().unwrap();
        let begin = Instant::now();
        while !flight.done() {
            assert!(begin.elapsed() < Duration::from_secs(3));
            std::thread::yield_now();
        }
        flight
    };
    for case in [
        "renew", "custom", "lost_gpu", "topology", "expired", "revoked",
    ] {
        let new = if matches!(case, "custom" | "lost_gpu") {
            &custom
        } else {
            &turbo
        };
        let fields = if case == "lost_gpu" {
            fans_only
        } else {
            fields
        };
        let mut sampler = MockSampler::default();
        let mut state = State::default();
        sampler.cadence = Some(cadence);
        state.readings.rpm = [Some(1900), Some(2300)];
        state.readings.factory.pl1 = Some(45);
        state.trends.push(0, &state.readings);
        let history = state.trends.clone();
        let c = launch(&mut sampler, &old, 1, fields);
        let deadline = sampler.flight.as_ref().unwrap().expires;
        let mut next = new.clone();
        if case == "topology" {
            next.switching.epoch += 1;
        }
        let now = if case == "expired" {
            deadline
        } else {
            Instant::now()
        };
        let grant = next.permission(c.target, fields, c.grant.id);
        assert_eq!(same_metrics(c.grant, grant), case != "lost_gpu");
        let same = case != "revoked" && same_metrics(c.grant, grant);
        let view = sampler.review_flight(&mut state, &next, same, now);
        let mut late = finish(&mut sampler);
        assert!(!late.matches(Some(c), old.revision));
        assert!(!late.accepts(Some(c), &next, now));
        if !matches!(case, "renew" | "custom") {
            assert_eq!(view, FlightView::Revoked);
            assert!(state.trends == Default::default() && state.readings == Default::default());
            assert!(sampler.cadence.is_none());
            continue;
        }
        assert_eq!(view, FlightView::Renew);
        assert!(state.trends == history && sampler.clock == Some(c));
        assert_eq!(sampler.cadence.unwrap().last_read, start);
        assert_eq!(state.readings.rpm, [Some(1900), Some(2300)]);
        assert!(state.readings.factory == Default::default());
        assert!(late.recover(&mut sampler.adapter, new, Instant::now()));
        assert_eq!(sampler.adapter.expires_at(), Some(deadline));
        let renewed = launch(&mut sampler, new, 2, fields);
        assert_eq!(
            sampler.review_flight(&mut state, new, true, Instant::now()),
            FlightView::Current
        );
        assert_eq!(state.readings.rpm[0], Some(1900));
        assert_eq!(sampler.held_until, Some(deadline));
        let mut current = finish(&mut sampler);
        assert!(current.accepts(Some(renewed), new, Instant::now()));
        let result = current.collect(&mut sampler.adapter).unwrap();
        publish_reading(&mut state, renewed.grant.fields, 2, result, true);
        assert_eq!(state.readings.rpm[0], Some(2002));
        assert!(state.trends != history);
    }
}

#[test]
fn q72_relative_slots_and_period_change() {
    for p in [500u32, 1000, 2000, 5000] {
        let t = Instant::now();
        let first = Cadence::at(None, t, true, p).unwrap().0;
        let steps = |ms: u32, renew| {
            Cadence::at(Some(first), t + Duration::from_millis(ms.into()), renew, p).map(|v| v.1)
        };
        assert_eq!(steps(p / 2 - 1, false), None);
        assert_eq!(steps(p / 2, false), Some(1));
        assert_eq!(steps(3 * p / 4 - 1, true), Some(0));
        assert_eq!(steps(3 * p / 4, true), Some(1));
        assert_eq!(steps(7 * p / 4 - 1, false), Some(1));
        assert_eq!(steps(7 * p / 4, false), Some(2));
        assert_eq!(steps(3 * p, false), Some(3));
        let mut prior = first;
        for tick in 1..=65 {
            let (next, advance) = Cadence::at(
                Some(prior),
                t + Duration::from_millis(u64::from(p) * tick),
                false,
                p,
            )
            .unwrap();
            assert_eq!(advance, 1);
            prior = next;
        }
        assert_eq!(
            Cadence::at(
                Some(first),
                t + Duration::from_secs(5),
                false,
                if p == 500 { 1000 } else { 500 }
            )
            .unwrap()
            .1,
            1
        );
    }
}

#[test]
fn q72_same_window_rebind_rejects_old_timer() {
    let hwnd = HWND::default();
    let old = Gate {
        hwnd,
        timer: FIRST_TIMER,
        period_ms: 5000,
        check_from: Instant::now(),
        short: false,
        pending: true,
    };
    assert!(old.reusable(hwnd, 5000, false));
    assert!(!old.reusable(hwnd, 500, false));
    assert!(old.reusable(hwnd, 500, true));
    let new = Gate {
        timer: old.timer + 1,
        period_ms: 500,
        pending: false,
        ..old
    };
    assert!(new.accepts(hwnd, new.timer));
    assert!(!new.accepts(hwnd, old.timer));
}

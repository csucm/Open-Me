//! Contract examples use only typed in-memory frames and the isolated state machine.
use super::*;
use serde::Serialize;
const KEY: OperationLease = OperationLease {
    generation: SessionGeneration(1),
    serial: 42,
};
fn pair(profile: usize, resources: bool) -> Client<SimHost> {
    let mut h = SimHost::isolated(profile, KEY).unwrap();
    if resources {
        h.boundary(RESOURCES_TAG);
    }
    let bytes = h.attached(Target::Full, WakeSequence(1)).unwrap();
    let s = Session::attach(&bytes, KEY, SessionGeneration(0)).unwrap();
    Client::new(s, h)
}
fn frame<T: Serialize>(t: T) -> Vec<u8> {
    Frame::new(KEY, t).encode().unwrap()
}
fn receipt(cmd: Command, mutate: impl FnOnce(&mut Receipt)) -> Checked<Receipt> {
    let mut c = pair(usize::from(matches!(cmd, Command::White(_))), false);
    let bytes = c.session.request(cmd).unwrap();
    let raw = c.transport_mut().exchange(&bytes).unwrap();
    let mut r = Frame::<Receipt>::decode(&raw, KEY, REPLY_LIMIT)
        .unwrap()
        .payload;
    mutate(&mut r);
    c.session.settle(&frame(r))
}
#[test]
fn tuning_read_roundtrips_without_accepting_foreign_deltas() {
    assert!(receipt(Command::ReadTuning, |_| {})
        .unwrap()
        .tuning
        .unwrap()
        .valid());
    assert!(receipt(Command::ReadTuning, |r| r.tuning = None).is_err());
    assert!(receipt(Command::ReadTuning, |r| r.tuning.as_mut().unwrap().id += 1).is_err());
    assert!(
        receipt(Command::ReadTuning, |r| r.snapshot.as_mut().unwrap().low ^=
            true)
        .is_err()
    );
    assert!(receipt(Command::ReadTuning, |r| {
        r.tuning = None;
        r.outcome = Outcome::Rejected;
    })
    .is_err());
    assert!(receipt(Command::Brightness(55), |r| r.tuning = Some(
        openme_protocol::TuningBaseline::simulated(r.request_id.0, None)
    ))
    .is_err());
}
#[test]
fn p01_attached_generation_wake() {
    let c = pair(0, false);
    assert_eq!(c.session.lease(), KEY);
    assert_eq!(c.session.sequence(), WakeSequence(1));
    let bytes = Wire::Attached(
        Frame::<Attached>::decode(
            &SimHost::isolated(0, KEY)
                .unwrap()
                .attached(Target::Full, WakeSequence(1))
                .unwrap(),
            KEY,
            REPLY_LIMIT,
        )
        .unwrap()
        .payload,
    )
    .bytes(KEY)
    .unwrap();
    assert!(Wire::parse(&bytes, KEY, REPLY_LIMIT).is_ok());
}
#[test]
fn p02_battery_80_confirmed_na() {
    let mut c = pair(0, false);
    let r = c.send(Command::Battery(80)).unwrap();
    let f = r.result_facts.unwrap();
    assert_eq!(
        (r.outcome, f.settlement, f.device, f.persistence.state),
        (Outcome::ReadbackConfirmed, 1, 4, 1)
    );
    assert_eq!(c.session.snapshot().percent, Some(80));
}
#[test]
fn p03_same_revision_settles() {
    let mut c = pair(0, false);
    let req = c.session.request(Command::Battery(60)).unwrap();
    let bytes = c.transport_mut().exchange(&req).unwrap();
    let snap = frame(c.transport_mut().current());
    c.session.adopt(&snap).unwrap();
    c.session.settle(&bytes).unwrap();
    assert_eq!(c.session.snapshot().revision, Revision(2));
    let req = c.session.request(Command::Battery(100)).unwrap();
    let bytes = c.transport_mut().exchange(&req).unwrap();
    let mut r = Frame::<Receipt>::decode(&bytes, KEY, REPLY_LIMIT)
        .unwrap()
        .payload;
    c.session.adopt(&frame(r.snapshot.take().unwrap())).unwrap();
    c.session.settle(&frame(r)).unwrap();
    assert_eq!(c.session.snapshot().percent, Some(100));
}
#[test]
fn n01_version_profile_lease() {
    for i in 0..5 {
        let mut f = Frame::new(KEY, Wire::Hello);
        match i {
            0 => f.frontend_contract = 24,
            1 => f.device_protocol = 16,
            2 => f.profile.clear(),
            3 => f.session_generation.0 += 1,
            _ => f.operation_lease.serial += 1,
        }
        assert!(Wire::parse(&f.encode().unwrap(), KEY, REQUEST_LIMIT).is_err());
    }
}
#[test]
fn n02_nonmonotonic_replay() {
    let mut c = pair(0, false);
    assert!(c.session.wake(KEY, WakeSequence(1), Target::Mini).is_err());
    assert!(c.session.adopt(&frame(c.session.snapshot())).is_err());
    let req = c.session.request(Command::Battery(60)).unwrap();
    let bytes = c.transport_mut().exchange(&req).unwrap();
    assert!(c.transport_mut().exchange(&req).is_err());
    c.session.settle(&bytes).unwrap();
    assert!(c.session.settle(&bytes).is_err());
}
#[test]
fn n03_shape_duplicate_nullable() {
    let c = pair(0, false);
    let src = serde_json::to_string(c.session.snapshot()).unwrap();
    let decode = |v: &str| serde_json::from_str::<Snapshot>(&src.replace("\"Percent\":80,", v));
    for v in [
        "",
        "\"Percent\":80,\"Percent\":60,",
        "\"Percent\":\"60\",",
        "\"Percent\":80,\"Extra\":0,",
        "\"Percent\":0,",
        "\"Percent\":null,\"Refresh\":null,",
    ] {
        assert!(decode(v).is_err());
    }
    assert!(
        serde_json::from_str::<Snapshot>(&src.replace("\"Refresh\":165", "\"Refresh\":null"))
            .is_err()
    );
    assert_eq!(decode("\"Percent\":null,").unwrap().percent, None);
    for v in [60, 80, 100] {
        assert_eq!(
            decode(&format!("\"Percent\":{v},")).unwrap().percent,
            Some(v)
        );
    }
}
#[test]
fn n04_enum_command_role() {
    for i in 1..=10u8 {
        assert_eq!(
            serde_json::to_vec(&Outcome::try_from(i).unwrap()).unwrap(),
            i.to_string().as_bytes()
        );
    }
    for v in ["0", "11", "\"Applied\""] {
        assert!(serde_json::from_str::<Outcome>(v).is_err());
    }
    assert!(serde_json::from_str::<Command>("\"Bogus\"").is_err());
    for code in [
        Outcome::Detached,
        Outcome::TrialStarted,
        Outcome::ConfigurationSaved,
    ] {
        assert!(receipt(Command::Brightness(20), |r| r.outcome = code).is_err());
    }
}
#[test]
fn n05_ranges_tiles_keyboard() {
    let mut c = pair(1, false);
    for cmd in [
        Command::Battery(61),
        Command::Brightness(9),
        Command::Brightness(101),
        Command::White(4),
        Command::RgbLevel(1),
    ] {
        assert!(c.session.request(cmd).is_err());
    }
    assert!(serde_json::from_str::<TileOrder>(r#"["cpu","cpu"]"#).is_err());
    let mut s = c.session.snapshot().clone();
    s.rainbow = true;
    assert!(!s.valid());
}
#[test]
fn n06_limits_depth() {
    for n in [REQUEST_LIMIT, REPLY_LIMIT] {
        assert!(length(((n + 1) as u32).to_le_bytes(), n).is_err());
        assert!(Frame::<Wire>::decode(&vec![b' '; n + 1], KEY, n).is_err());
    }
    assert_eq!(
        Frame::<Wire>::decode(b"[[[[[[[[[[[[[", KEY, REQUEST_LIMIT).err(),
        Some("frame depth")
    );
}
#[test]
fn n07_facts_scope_target_save() {
    for cmd in [
        Command::Battery(60),
        Command::ReadGpu,
        Command::Gpu {
            target: 0,
            expected: 1,
            running: 1,
            epoch: 0,
        },
        Command::White(2),
    ] {
        receipt(cmd.clone(), |_| {}).unwrap();
        assert!(receipt(cmd, |r| r.result_facts = None).is_err());
    }
    assert!(receipt(Command::RgbLevel(2), |r| r.result_facts =
        sim::simulated_facts(&Command::White(2)))
    .is_err());
    for (state, target, write_attempted) in [
        (3, Some(2), None),
        (3, Some(1), Some(true)),
        (4, Some(1), None),
        (1, Some(1), None),
    ] {
        assert!(receipt(Command::Battery(60), |r| r
            .result_facts
            .as_mut()
            .unwrap()
            .persistence = Persistence {
            state,
            target,
            write_attempted
        })
        .is_err());
    }
    receipt(Command::Battery(60), |r| {
        let f = r.result_facts.as_mut().unwrap();
        f.persistence = Persistence {
            state: 4,
            target: Some(1),
            write_attempted: Some(false),
        };
        f.warning = Some("未保存".into());
        r.message = f.warning.clone();
    })
    .unwrap();
    receipt(Command::White(2), |r| {
        let f = r.result_facts.as_mut().unwrap();
        f.device = 5;
        f.persistence.state = 2;
        f.error = Some("拒绝".into());
        f.warning = Some("告警".into());
        r.message = f.error.clone();
        r.outcome = Outcome::Rejected;
        r.snapshot = None;
    })
    .unwrap();
    assert!(receipt(Command::White(2), |r| r.outcome = Outcome::Applied).is_err());
}
#[test]
fn n08_gpu_stage_readback() {
    // A raw mismatched observation is a byte, not an admissible white setting.
    receipt(Command::White(2), |r| {
        r.outcome = Outcome::CommandSent;
        r.snapshot = None;
        let f = r.result_facts.as_mut().unwrap();
        f.device = 3;
        f.readback_observed = Some(255);
    })
    .unwrap();
    receipt(
        Command::Gpu {
            expected: 1,
            running: 1,
            epoch: 0,
            target: 0,
        },
        |r| {
            r.outcome = Outcome::Applied;
            r.snapshot = None;
            let f = r.result_facts.as_mut().unwrap();
            f.device = 2;
            f.gpu_readback = None;
        },
    )
    .unwrap();
    for (settlement, code) in [
        (5, Outcome::Busy),
        (6, Outcome::Busy),
        (7, Outcome::Unknown),
    ] {
        receipt(Command::Battery(60), |r| {
            r.outcome = code;
            r.snapshot = None;
            let f = r.result_facts.as_mut().unwrap();
            f.settlement = settlement;
            f.device = 6;
            f.persistence.state = 5;
        })
        .unwrap();
    }
    receipt(
        Command::Gpu {
            expected: 1,
            running: 1,
            epoch: 0,
            target: 0,
        },
        |r| {
            r.outcome = Outcome::Unknown;
            let f = r.result_facts.as_mut().unwrap();
            f.persistence = Persistence {
                state: 4,
                target: Some(3),
                write_attempted: Some(true),
            };
            f.warning = Some("偏好未保存".into());
            r.message = f.warning.clone();
        },
    )
    .unwrap();
    assert!(receipt(Command::Battery(60), |r| r
        .result_facts
        .as_mut()
        .unwrap()
        .gpu_readback = Some(1))
    .is_err());
    assert!(receipt(Command::ReadGpu, |r| r
        .result_facts
        .as_mut()
        .unwrap()
        .gpu_readback = Some(2))
    .is_err());
    assert!(receipt(Command::White(2), |r| r
        .result_facts
        .as_mut()
        .unwrap()
        .readback_observed = Some(1))
    .is_err());
}
#[test]
fn n09_text_utf16_priority() {
    for v in ["\0".into(), "😀".repeat(513), " ".into()] {
        assert!(receipt(Command::Battery(60), |r| {
            r.result_facts.as_mut().unwrap().warning = Some(v.clone());
            r.message = Some(v);
        })
        .is_err());
    }
    assert!(receipt(Command::White(2), |r| r.message = Some("伪造".into())).is_err());
    assert_eq!(bounded_text(&"😀".repeat(513)).encode_utf16().count(), 1024);
}
#[test]
fn n11_detach_generation_trial_return() {
    let begin = Command::BeginRefresh {
        display: PANEL.into(),
        expected_hz: 165,
        target_hz: 60,
    };
    let mut c = pair(0, true);
    for exit in [false, true] {
        c.send(begin.clone()).unwrap();
        let ret = c.session.begin_return(exit, None).unwrap();
        c.transport_mut()
            .expire_at(std::time::Instant::now() + std::time::Duration::from_secs(16))
            .unwrap();
        let ack = c.transport_mut().accept_return(KEY, ret, exit).unwrap();
        c.session.returned(ack).unwrap();
        assert_eq!(c.session.snapshot().refresh, 165);
        assert_eq!(
            c.session.snapshot().last_trial.unwrap().1,
            TrialEnd::Expired
        );
        if exit {
            c.session.wake(KEY, WakeSequence(2), Target::Mini).unwrap();
        }
        let plugin = c.transport_mut().renew_plugin().unwrap();
        assert!(c.session.reacquire(None).is_err());
        c.session.reacquire(plugin).unwrap();
    }
    let mut c = pair(0, true);
    let wrong = OperationLease {
        generation: SessionGeneration(2),
        serial: 43,
    };
    assert!(c
        .session
        .wake(wrong, WakeSequence(2), Target::Mini)
        .is_err());
    let plan = SamplingPlan {
        id: 1,
        previous: None,
        target: Target::Full,
        profile: 0,
        revision: Revision(1),
        fields: Demand(Demand::BATTERY),
    };
    c.transport_mut().plan(KEY, plan).unwrap();
    c.session.replace_sampling(KEY, None, 1).unwrap();
    c.send(begin.clone()).unwrap();
    assert!(c.session.request(begin.clone()).is_err());
    let t = c.session.trial().unwrap().clone();
    let mut bad = t.clone();
    bad.id += 1;
    assert!(c.session.request(bad.finish(true)).is_err());
    bad = t.clone();
    bad.display.clear();
    assert!(c.session.request(bad.finish(true)).is_err());
    assert!(c
        .transport_mut()
        .expire_at(std::time::Instant::now() + std::time::Duration::from_secs(16))
        .unwrap());
    assert_eq!(c.send(t.finish(true)).unwrap().outcome, Outcome::Rejected);
    assert_eq!(c.session.snapshot().refresh, 165);
    assert!(c.session.request(t.finish(false)).is_err());
    c.send(begin.clone()).unwrap();
    let r = c
        .session
        .begin_return(true, Some(TileOrder::try_from(vec![]).unwrap()))
        .unwrap();
    for i in 0..5 {
        let mut bad = r.clone();
        match i {
            0 => bad.release.stopped_sampling = None,
            1 => bad.release.return_trial = None,
            2 => bad.release.revoke_plugin = None,
            3 => bad.release.unknown = Some(RequestId(1)),
            _ => bad.last = RequestId(0),
        }
        assert!(c.transport_mut().accept_return(KEY, bad, true).is_err());
    }
    let ack = c
        .transport_mut()
        .accept_return(KEY, r.clone(), true)
        .unwrap();
    let original = Wire::Draining(ack).bytes(KEY).unwrap();
    let Wire::Draining(mut ack) = Wire::parse(&original, KEY, REPLY_LIMIT).unwrap() else {
        panic!()
    };
    assert!(c
        .transport_mut()
        .accept_return(KEY, r.clone(), true)
        .is_err());
    ack.returned.release.draft = None;
    assert!(c.session.returned(ack).is_err());
    assert!(c.session.finish_exit().is_err());
    let Wire::Draining(ack) = Wire::parse(&original, KEY, REPLY_LIMIT).unwrap() else {
        panic!()
    };
    c.session.returned(ack).unwrap();
    c.session.finish_exit().unwrap();
    assert!(c.session.request(begin.clone()).is_err());
    let mut c = pair(0, false);
    c.send(begin.clone()).unwrap();
    let t = c.session.trial().unwrap().clone();
    c.send(t.finish(false)).unwrap();
    c.send(begin.clone()).unwrap();
    let t = c.session.trial().unwrap().clone();
    c.send(t.finish(true)).unwrap();
    assert_eq!(c.session.snapshot().refresh, 60);
    let mut c = pair(0, true);
    c.send(begin).unwrap();
    let req = c
        .session
        .request(c.session.trial().unwrap().finish(true))
        .unwrap();
    assert!(c.session.begin_return(true, None).is_err());
    assert_eq!(c.session.disconnect().unknown, Some(RequestId(2)));
    c.transport_mut().rotate(wrong).unwrap();
    assert_eq!(c.transport_mut().current().refresh, 165);
    assert!(c.transport_mut().exchange(&req).is_err());
    assert!(c.session.request(Command::ReadGpu).is_err());
}
#[test]
fn n12_retired_op37_dual_role() {
    for v in [r#"{"Switch":37}"#, r#"{"op":37}"#] {
        assert!(serde_json::from_str::<Command>(v).is_err());
    }
    let mut f = Frame::new(KEY, Wire::Hello);
    f.profile = "dual-role manifest".into();
    assert!(Wire::parse(&f.encode().unwrap(), KEY, REQUEST_LIMIT).is_err());
}

#[test]
fn drain_wake_resume_and_second_exit() {
    let mut c = pair(0, true);
    let next = WakeSequence(2);
    let r = c
        .session
        .begin_return(true, Some(TileOrder::try_from(vec![]).unwrap()))
        .unwrap();
    let Wire::Drain(r) =
        Wire::parse(&Wire::Drain(r).bytes(KEY).unwrap(), KEY, REQUEST_LIMIT).unwrap()
    else {
        panic!()
    };
    assert!(r.release.draft.as_ref().unwrap().is_empty());
    assert_eq!(r.release.revoke_plugin, Some(1));
    let ack = c.transport_mut().accept_return(KEY, r, true).unwrap();
    let wake = Wire::Wake {
        sequence: next,
        target: Target::Mini,
    }
    .bytes(KEY)
    .unwrap();
    assert!(c.session.wake(KEY, next, Target::Mini).is_err());
    c.session.returned(ack).unwrap();
    let plugin = c.transport_mut().renew_plugin().unwrap();
    let resume = Wire::Resume(next, plugin).bytes(KEY).unwrap();
    let Wire::Wake { sequence, target } = Wire::parse(&wake, KEY, REPLY_LIMIT).unwrap() else {
        panic!()
    };
    let Wire::Resume(seq, token) = Wire::parse(&resume, KEY, REPLY_LIMIT).unwrap() else {
        panic!()
    };
    let draining = c.session.sequence();
    let mut seen = draining;
    seen.observe(sequence).unwrap();
    assert!(seen.observe(sequence).is_err());
    assert!(seen.observe(draining).is_err());
    assert!(seq.resumes(seen, draining));
    assert!(!draining.resumes(seen, draining));
    assert!(!WakeSequence(3).resumes(seen, draining));
    c.session.wake(KEY, sequence, target).unwrap();
    assert!(c.session.reacquire(Some(1)).is_err());
    c.session.reacquire(token).unwrap();
    for seq in [next, WakeSequence(1)] {
        assert!(c.session.wake(KEY, seq, Target::Full).is_err());
    }
    assert_eq!(c.session.target(), Target::Mini);
    let r = c.session.begin_return(true, None).unwrap();
    assert_eq!(r.release.revoke_plugin, Some(2));
    assert!(r.release.draft.is_none());
    let ack = c.transport_mut().accept_return(KEY, r, true).unwrap();
    c.session.returned(ack).unwrap();
    c.session.finish_exit().unwrap();
    assert!(c.session.wake(KEY, WakeSequence(3), Target::Full).is_err());
    assert!(c.session.request(Command::ReadGpu).is_err());
}

#[test]
fn stale_generation_and_late_receipt_after_revocation() {
    let mut c = pair(0, false);
    let req = c.session.request(Command::Brightness(74)).unwrap();
    let reply = c.transport_mut().exchange(&req).unwrap();
    c.session.disconnect();
    assert!(c.session.settle(&reply).is_err());
    let new = OperationLease {
        generation: SessionGeneration(2),
        serial: 43,
    };
    c.transport_mut().rotate(new).unwrap();
    assert!(c.transport_mut().exchange(&req).is_err());
    assert!(Wire::parse(&Wire::Hello.bytes(KEY).unwrap(), new, REQUEST_LIMIT).is_err());
}

#[test]
fn accepted_transaction_settles_despite_stop_and_does_not_replay() {
    struct StopDuring(admission::Admission);
    impl Backend for StopDuring {
        fn execute(&mut self, r: Request, s: &mut Snapshot) -> Checked<Receipt> {
            self.0.stop();
            assert!(self.0.reserve().is_err());
            assert!(self.0.resume().is_err());
            *s = r.command.apply(s)?;
            Ok(Receipt {
                tuning: None,
                icc_catalog: None,
                request_id: r.request_id,
                outcome: Outcome::ReadbackConfirmed,
                trial: None,
                message: None,
                result_facts: None,
                snapshot: Some(s.clone()),
            })
        }
    }
    let snapshot = SimHost::isolated(0, KEY).unwrap().current().clone();
    let mut core = Core::new(KEY, snapshot, StopDuring(Default::default())).unwrap();
    core.backend.0 = core.admission();
    let req = |id| Request {
        request_id: RequestId(id),
        revision: Revision(1),
        command: Command::Brightness(39),
    };
    let first = core.enqueue(KEY, req(1)).unwrap();
    let cancelled = core.enqueue(KEY, req(2)).unwrap();
    drop(cancelled);
    let stale = core.enqueue(KEY, req(3)).unwrap();
    let r = core.execute(first).unwrap();
    assert_eq!(r.snapshot.unwrap().brightness, 39);
    assert_eq!(core.last_id(), RequestId(1));
    assert!(core.execute(stale).is_err());
    core.admission().resume().unwrap();
    assert!(core.enqueue(KEY, req(1)).is_err());
    assert_eq!(core.current().revision, Revision(2));
}
#[test]
fn single_owner_drain_resume_revoke_rotation() {
    let mut c = pair(0, true);
    let q = |id| Request {
        request_id: RequestId(id),
        revision: Revision(1),
        command: Command::Brightness(40),
    };
    let stale = c.transport_mut().enqueue(KEY, q(1)).unwrap();
    for n in [1, 2] {
        let s = WakeSequence(n);
        let r = c.session.begin_return(true, None).unwrap();
        let Wire::Draining(ack) = c.transport_mut().dispatch(KEY, s, Wire::Drain(r)).unwrap()
        else {
            panic!()
        };
        c.session.returned(ack).unwrap();
        assert!(c
            .transport_mut()
            .dispatch(KEY, s, Wire::Request(q(1)))
            .is_err());
        let next = WakeSequence(2);
        let reply = c
            .transport_mut()
            .dispatch(KEY, next, Wire::CommitExit(s))
            .unwrap();
        if n == 1 {
            let Wire::Resume(w, token) = reply else {
                panic!()
            };
            c.session.wake(KEY, w, Target::Mini).unwrap();
            c.session.reacquire(token).unwrap();
        } else {
            assert!(matches!(reply, Wire::ExitAck(_, Outcome::Detached)));
            c.session.finish_exit().unwrap();
        }
    }
    let new = OperationLease {
        generation: SessionGeneration(2),
        serial: 43,
    };
    c.transport_mut().rotate(new).unwrap();
    assert!(c.transport_mut().execute(stale).is_err());
    assert!(c
        .transport_mut()
        .dispatch(KEY, WakeSequence(3), Wire::Request(q(1)))
        .is_err());
    assert!(c
        .transport_mut()
        .dispatch(new, WakeSequence(3), Wire::Request(q(1)))
        .is_ok());
}
fn fetch(c: &mut Client<SimHost>) -> PageData {
    let k = c.session.request_page(PageKind::Tuning, 0).unwrap();
    let msg = c
        .transport_mut()
        .dispatch(KEY, WakeSequence(1), Wire::PageRequest(k))
        .unwrap();
    let Wire::PageData(data) = Wire::parse(&msg.bytes(KEY).unwrap(), KEY, REPLY_LIMIT).unwrap()
    else {
        panic!()
    };
    data
}
#[test]
fn page_release_is_needed_only_for_owned_resources() {
    let mut c = pair(0, false);
    assert!(!c.session.holds_page());
    assert!(pair(0, true).session.holds_page());
    let data = fetch(&mut c);
    assert!(c.session.holds_page());
    c.session.receive_page(KEY, data).unwrap();
    assert!(c.session.holds_page());
    let r = c.session.begin_return(false, None).unwrap();
    let Wire::Released(ack, plugin) = c
        .transport_mut()
        .dispatch(KEY, WakeSequence(1), Wire::ReleasePage(r))
        .unwrap()
    else {
        panic!()
    };
    c.session.returned(ack).unwrap();
    c.session.reacquire(plugin).unwrap();
    assert!(!c.session.holds_page());
    assert!(receipt(Command::ReadTuningAuto, |_| {})
        .unwrap()
        .tuning
        .unwrap()
        .valid());
    assert!(receipt(Command::ReadTuningAuto, |r| r.tuning = None).is_err());
}
#[test]
fn lightweight_selection_and_loaded_catalogue_survive_edits() {
    let mut c = pair(0, false);
    assert_eq!(c.session.snapshot().book.items.len(), 1);
    assert!(!c.session.snapshot().book.valid());
    let data = fetch(&mut c);
    c.session.receive_page(KEY, data).unwrap();
    let original = c.session.snapshot().book.clone();
    assert!(original.valid());
    for edit in [
        TuneEdit::Create("我的方案".into(), original.saved),
        TuneEdit::Rename("修改方案".into()),
        TuneEdit::Select(original.active.clone()),
    ] {
        let active = c.session.snapshot().book.active.clone();
        let cmd = Command::Manage { active, edit };
        c.send(cmd).unwrap();
        let expected = c.transport_mut().current().book.clone();
        assert_eq!(c.session.snapshot().book, expected);
    }
    c.send(Command::Brightness(70)).unwrap();
    assert_eq!(
        c.session.snapshot().book.items.len(),
        original.items.len() + 1
    );
    let r = c.session.begin_return(false, None).unwrap();
    assert_eq!(c.session.snapshot().book.items.len(), 1);
    let ack = c.transport_mut().accept_return(KEY, r, false).unwrap();
    c.session.returned(ack).unwrap();
    let data = fetch(&mut c);
    assert_eq!(data.request.page_generation, 2);
    c.session.receive_page(KEY, data).unwrap();
    assert_eq!(
        c.session.snapshot().book.items.last().unwrap().name,
        "修改方案"
    );
}
#[test]
fn page_rejects_obsolete_or_unsolicited_data() {
    for i in 0..9 {
        let mut c = pair(0, false);
        let mut data = fetch(&mut c);
        let mut lease = KEY;
        match i {
            0 => data.request.lease.serial += 1,
            1 => data.request.base_revision.0 += 1,
            2 => data.request.page_generation += 1,
            3 => data.request.request_id.0 += 1,
            4 => {
                c.session.begin_return(false, None).unwrap();
            }
            5 => {
                c.session.disconnect();
            }
            6 => lease.generation.0 += 1,
            7 => data.payload = PagePayload::Update(UpdateView::default()),
            _ => {
                let mut s = c.session.snapshot().clone();
                s.revision.0 += 1;
                c.session.adopt(&frame(s)).unwrap();
            }
        }
        assert!(c.session.receive_page(lease, data).is_err());
    }
    let mut c = pair(0, false);
    let data = fetch(&mut c);
    assert!(c
        .transport_mut()
        .dispatch(KEY, WakeSequence(1), Wire::PageRequest(data.request))
        .is_err());
    c.session.receive_page(KEY, data).unwrap();
}

#[test]
fn chunks_are_contiguous_and_revision_bound() {
    let kind = PageKind::Diagnostics;
    let mut c = pair(0, false);
    assert!(c.session.request_page(kind, 1).is_err());
    for part in 0..2 {
        let request = c.session.request_page(kind, part).unwrap();
        let payload = PagePayload::Diagnostics {
            text: "bounded sample".into(),
            more: true,
        };
        c.session
            .receive_page(KEY, PageData { request, payload })
            .unwrap();
        assert!(c.session.request_page(kind, part + 2).is_err());
        assert!(c.session.request_page(PageKind::Plugins, part + 1).is_err());
    }
    let mut s = c.session.snapshot().clone();
    s.revision.0 += 1;
    c.session.adopt(&frame(s)).unwrap();
    assert!(c.session.request_page(kind, 2).is_err());
    assert!(c.session.request_page(kind, 0).is_ok());
}
#[test]
fn same_revision_catalogue_receipt_and_resumed_full_page() {
    let mut c = pair(0, true);
    let data = fetch(&mut c);
    c.session.receive_page(KEY, data).unwrap();
    let active = c.session.snapshot().book.active.clone();
    let req = c
        .session
        .request(Command::Manage {
            active,
            edit: TuneEdit::Rename("方案甲".into()),
        })
        .unwrap();
    let reply = c.transport_mut().exchange(&req).unwrap();
    let snap = frame(c.transport_mut().current());
    c.session.adopt(&snap).unwrap();
    c.session.settle(&reply).unwrap();
    assert!(c.session.snapshot().book.valid());
    let r = c.session.begin_return(true, None).unwrap();
    let Wire::Draining(ack) = c
        .transport_mut()
        .dispatch(KEY, WakeSequence(1), Wire::Drain(r))
        .unwrap()
    else {
        panic!()
    };
    c.session.returned(ack).unwrap();
    let Wire::Resume(seq, plugin) = c
        .transport_mut()
        .dispatch(KEY, WakeSequence(2), Wire::CommitExit(WakeSequence(1)))
        .unwrap()
    else {
        panic!()
    };
    c.session.wake(KEY, seq, Target::Full).unwrap();
    c.session.reacquire(plugin).unwrap();
    assert!(!c.session.snapshot().book.valid());
    let r = c.session.request_page(PageKind::Tuning, 0).unwrap();
    let Wire::PageData(data) = c
        .transport_mut()
        .dispatch(KEY, seq, Wire::PageRequest(r))
        .unwrap()
    else {
        panic!()
    };
    c.session.receive_page(KEY, data).unwrap();
    assert!(c.session.snapshot().book.valid());
    assert_eq!(c.session.snapshot().book.current().name, "方案甲");
    c.transport_mut().revoke().unwrap();
    let r = c.session.request_page(PageKind::Tuning, 0).unwrap();
    assert!(c
        .transport_mut()
        .dispatch(KEY, seq, Wire::PageRequest(r))
        .is_err());
}

#[test]
fn execution_rechecks_revision_and_lease_before_effects() {
    let mut h = SimHost::isolated(0, KEY).unwrap();
    let r = |id| Request {
        request_id: RequestId(id),
        revision: Revision(1),
        command: Command::Brightness(40 + id as i32),
    };
    let first = h.enqueue(KEY, r(1)).unwrap();
    let stale = h.enqueue(KEY, r(2)).unwrap();
    assert!(h
        .enqueue(OperationLease { serial: 9, ..KEY }, r(3))
        .is_err());
    h.execute(first).unwrap();
    assert!(h.execute(stale).is_err());
    assert_eq!(h.current().brightness, 41);
    assert_eq!(h.last_id(), RequestId(1));
}

#[test]
fn uncommitted_limit_is_not_retried_by_an_unrelated_save() {
    struct Once(std::rc::Rc<std::cell::RefCell<Vec<Settings>>>);
    impl ConfigStore for Once {
        fn save(&mut self, value: &Settings) -> Result<(), SaveError> {
            let mut attempts = self.0.borrow_mut();
            attempts.push(value.clone());
            if attempts.len() == 1 {
                Err(SaveError::Write)
            } else {
                Ok(())
            }
        }
    }
    let observed = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let mut c = pair(0, false);
    c.transport_mut()
        .install_store(Box::new(Once(observed.clone())), None)
        .unwrap();
    let r = c.send(Command::Battery(60)).unwrap();
    assert_eq!(r.result_facts.unwrap().persistence.state, 4);
    let layout = TileOrder::try_from(vec![TileId::Cpu]).unwrap();
    assert_eq!(
        c.send(Command::Layout(layout.clone())).unwrap().outcome,
        Outcome::ConfigurationSaved
    );
    let log = observed.borrow();
    assert_eq!(log.len(), 2);
    assert_eq!((log[0].battery_limit, log[1].battery_limit), (60, 80));
    assert_eq!(log[1].tiles, layout);
    assert_eq!(c.session.snapshot().percent, Some(60));
}

#[test]
fn mini_save_requires_exact_layout_source_and_receipt() {
    use openme_model::mini::*;
    let c = pair(0, false);
    let initial = c.session.snapshot();
    let mut layout = MiniLayoutV1::default();
    layout.top.clear();
    layout.quick = [None; 6];
    let cmd = Command::SaveMini {
        layout: layout.clone(),
        replace: None,
    };
    assert!(receipt(cmd.clone(), |_| {}).is_ok());
    for bad in [
        Outcome::Applied,
        Outcome::ReadbackConfirmed,
        Outcome::CommandSent,
        Outcome::ConfigurationSaveFailed,
    ] {
        assert!(receipt(cmd.clone(), |r| r.outcome = bad).is_err());
    }
    assert!(receipt(cmd.clone(), |r| r
        .snapshot
        .as_mut()
        .unwrap()
        .mini
        .effective = MiniLayoutV1::default())
    .is_err());
    let mut other = pair(0, false);
    assert!(other
        .session
        .adopt(&frame(cmd.apply(initial).unwrap()))
        .is_err());
    for bad in [
        MiniLayoutV1 {
            version: 2,
            ..layout.clone()
        },
        MiniLayoutV1 {
            top: vec![MiniCard::Gpu; 2],
            ..layout.clone()
        },
        MiniLayoutV1 {
            top: vec![MiniCard::Battery; 7],
            ..layout.clone()
        },
        MiniLayoutV1 {
            quick: [Some(QuickAction::Osd); 6],
            ..layout.clone()
        },
    ] {
        assert!(Command::SaveMini {
            layout: bad,
            replace: None
        }
        .apply(initial)
        .is_err());
    }
    let mut s = initial.clone();
    s.mini = project_layout(LayoutExample::Invalid.bytes());
    assert!(cmd.apply(&s).is_err());
    for n in [1, 2, 3] {
        let op = Command::SaveMini {
            layout: layout.clone(),
            replace: Some(n),
        };
        assert_eq!(op.apply(&s).is_ok(), n == 2);
        assert!(op.apply(initial).is_err());
    }
}
#[test]
fn factory_plan_is_full_only_and_retains_cpu_without_discrete_permission() {
    for mut host in [
        SimHost::isolated(0, KEY).unwrap(),
        SimHost::sleeping_discrete(KEY).unwrap(),
        SimHost::isolated(2, KEY).unwrap(),
    ] {
        let snap = host.current();
        let discrete = snap.prefs.running_gpu != 0;
        let plan = SamplingPlan {
            id: 1,
            previous: None,
            target: Target::Full,
            profile: snap.profile,
            revision: snap.revision,
            fields: Demand(Demand::FACTORY),
        };
        assert!(host
            .plan(
                KEY,
                SamplingPlan {
                    target: Target::Mini,
                    ..plan
                }
            )
            .is_err());
        assert!(host
            .plan(
                KEY,
                SamplingPlan {
                    fields: Demand(512),
                    ..plan
                }
            )
            .is_err());
        assert!(host.sampling().is_none());
        let ack = host.plan(KEY, plan).unwrap();
        assert_eq!(ack.fields, plan.fields);
        assert_eq!(ack.sample_gpu, discrete);
        assert!(host.plan(KEY, plan).is_err());
        host.drain_sampling(KEY, Some((KEY.generation, ack.id)))
            .unwrap();
        assert!(host.sampling().is_none());
    }
}

#[test]
fn envelopes_reject_unknown_fields_and_mixed_versions() {
    let mut c = pair(0, false);
    let cmd = Command::SaveMini {
        layout: MiniLayoutV1::default(),
        replace: None,
    };
    let raw = c.session.request(cmd).unwrap();
    let req = Frame::<Request>::decode(&raw, KEY, wire::REQUEST_LIMIT)
        .unwrap()
        .payload;
    let data = String::from_utf8(Wire::Request(req).bytes(KEY).unwrap()).unwrap();
    assert!(Wire::parse(data.as_bytes(), KEY, wire::REQUEST_LIMIT).is_ok());
    let current = format!(r#""FrontendContract":{FRONTEND_CONTRACT}"#);
    let previous = format!(r#""FrontendContract":{}"#, FRONTEND_CONTRACT - 1);
    for (old, new) in [
        (current.as_str(), previous.as_str()),
        (r#""SaveMini":{"#, r#""SaveMini":{"other":0,"#),
        (r#""Top":["#, r#""Other":0,"Top":["#),
    ] {
        let bad = data.replace(old, new);
        assert_ne!(data, bad);
        assert!(Wire::parse(bad.as_bytes(), KEY, wire::REQUEST_LIMIT).is_err());
    }
    let mut c = pair(0, false);
    // Exercise the actual on-wire receipt, before Session::settle takes its snapshot.
    let reply = c
        .transport_mut()
        .dispatch(
            KEY,
            WakeSequence(1),
            Wire::Request(Request {
                request_id: RequestId(1),
                revision: Revision(1),
                command: Command::MockLighting(LightingSample::PerKeyThreeZones),
            }),
        )
        .unwrap();
    let data = String::from_utf8(reply.bytes(KEY).unwrap()).unwrap();
    assert!(Wire::parse(data.as_bytes(), KEY, wire::REPLY_LIMIT).is_ok());
    let bad = data.replacen(r#""Supported":{"#, r#""Supported":{"other":0,"#, 1);
    assert_ne!(data, bad);
    assert!(Wire::parse(bad.as_bytes(), KEY, wire::REPLY_LIMIT).is_err());
}
#[test]
fn keyboard_matrix_and_independent_simulated_zones() {
    use KeyboardCapability as K;
    use ZoneEdit::*;
    use ZoneId::*;
    let mut c = pair(2, false);
    for (sample, kind) in LightingSample::ALL.into_iter().zip([
        K::FourZone,
        K::PerKey,
        K::SingleZone,
        K::White,
        K::None,
        K::Unknown,
    ]) {
        c.send(Command::MockLighting(sample)).unwrap();
        let s = c.session.snapshot();
        assert_eq!(s.profile, 2);
        assert_eq!(s.lighting.keyboard, kind);
        assert!(!s.prefs.can_undo);
        assert!(Command::UndoRgb.apply(s).is_err());
        assert_eq!(Command::White(1).apply(s).is_ok(), kind == K::White);
        assert_eq!(
            Command::CustomRgb(0x010203).apply(s).is_ok(),
            matches!(kind, K::PerKey | K::FourZone | K::SingleZone)
        );
        assert_eq!(
            Command::Lighting(openme_protocol::Effect::Rainbow)
                .apply(s)
                .is_ok(),
            matches!(kind, K::PerKey | K::FourZone)
        );
        for id in ZoneId::ALL {
            for edit in [Level(0), Effect(true), Preset(4), CustomRgb(0x112233)] {
                let permitted = match (kind, id) {
                    (K::PerKey, Front) | (K::White, Front) => true,
                    (K::PerKey, Logo) | (K::SingleZone, Hinge) => {
                        matches!(edit, Level(_) | Preset(_))
                    }
                    (K::PerKey, Hinge) | (K::White, Logo) | (K::None, Logo) => edit == Level(0),
                    _ => false,
                };
                let result = Command::Zone(id, edit).apply(s);
                assert_eq!(result.is_ok(), permitted);
                if let Ok(next) = result {
                    assert_eq!(s.light, next.light);
                    for k in ZoneId::ALL {
                        assert_eq!(s.lighting.zone(k) != next.lighting.zone(k), k == id)
                    }
                }
            }
        }
    }
    c.send(Command::MockLighting(LightingSample::PerKeyThreeZones))
        .unwrap();
    c.send(Command::Zone(Front, Effect(true))).unwrap();
    assert!(Command::Zone(Front, Preset(8))
        .apply(c.session.snapshot())
        .is_err());
    for n in [0, 1, 2, 0, 1, 2] {
        c.send(Command::Zone(Hinge, Level(n))).unwrap();
    }
    c.send(Command::Zone(Logo, Preset(4))).unwrap();
    let openme_model::ZoneSupport::Supported(z) = c.session.snapshot().lighting.logo else {
        panic!()
    };
    assert_eq!(z.color, 4);
    let mut invalid = c.session.snapshot().clone();
    invalid.lighting.logo =
        openme_model::ZoneSupport::Supported(openme_model::Zone { color: 3, ..z });
    assert!(!invalid.valid());
}
#[test]
fn white_level_limit_and_memory_follow_the_declared_controller() {
    let mut c = pair(1, false);
    c.send(Command::White(3)).unwrap();
    c.send(Command::MockLighting(LightingSample::WhiteWithFrontLogo))
        .unwrap();
    assert_eq!(c.session.snapshot().lighting.max_level(), Some(2));
    assert!(Command::White(3).apply(c.session.snapshot()).is_err());
    c.send(Command::White(1)).unwrap();
    c.send(Command::White(0)).unwrap();
    c.send(Command::Zone(ZoneId::Front, ZoneEdit::Level(1)))
        .unwrap();
    let last = c.session.snapshot().prefs.last_white_level;
    assert_eq!((last, c.session.snapshot().light), (1, 0));
    c.send(Command::White(last)).unwrap();
    assert_eq!(c.session.snapshot().light, 1);
}

fn service_page(c: &mut Client<SimHost>, kind: PageKind, part: u32) -> PagePayload {
    let (lease, seq) = (c.session.lease(), c.session.sequence());
    let request = c.session.request_page(kind, part).unwrap();
    let response = c
        .transport_mut()
        .dispatch(lease, seq, Wire::PageRequest(request))
        .unwrap();
    let Wire::PageData(data) =
        Wire::parse(&response.bytes(lease).unwrap(), lease, REPLY_LIMIT).unwrap()
    else {
        panic!()
    };
    c.session.receive_page(lease, data).unwrap()
}
#[test]
fn diagnostics_are_three_ordered_whitelist_only_json_lines() {
    let mut c = pair(0, false);
    let mut report = Report::default();
    for part in 0..3 {
        let data = service_page(&mut c, PageKind::Diagnostics, part);
        assert_eq!(report.push(part, data), Ok(part != 2))
    }
    let bytes = report.finish().unwrap();
    assert!(!bytes.contains(&0));
    assert_eq!(bytes.last(), Some(&10));
    let lines = std::str::from_utf8(&bytes)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<DiagnosticLine>(l).unwrap())
        .collect::<Vec<_>>();
    assert!(matches!(
        &lines[..],
        [
            DiagnosticLine::Contract {
                version: FRONTEND_CONTRACT,
                isolated: true
            },
            DiagnosticLine::Layout { .. },
            DiagnosticLine::Power { plans: 5 }
        ]
    ));
    assert!(Report::default().finish().is_err());
    for text in [
        "{}\n",
        "{\"Contract\":{\"version\":10,\"isolated\":true,\"name\":\"x\"}}\n",
        "{}\n{}\n",
        "{}\0\n",
        "{\"Contract\":{\"version\":10,\"isolated\":true}}",
    ] {
        assert!(Report::default()
            .push(
                0,
                PagePayload::Diagnostics {
                    text: text.into(),
                    more: true
                }
            )
            .is_err())
    }
}
#[test]
fn release_close_and_new_lease_do_not_cancel_resident_download() {
    let mut c = pair(0, false);
    c.send(Command::Update(UpdateOp::Check(Scenario::FailOver)))
        .unwrap();
    c.send(Command::Update(UpdateOp::Download)).unwrap();
    let r = c.session.begin_return(false, None).unwrap();
    let Wire::Released(ack, token) = c
        .transport_mut()
        .dispatch(KEY, WakeSequence(1), Wire::ReleasePage(r))
        .unwrap()
    else {
        panic!()
    };
    c.session.returned(ack).unwrap();
    c.session.reacquire(token).unwrap();
    assert!(matches!(
        service_page(&mut c, PageKind::Update, 0),
        PagePayload::Update(UpdateView {
            stage: Stage::Downloading,
            ..
        })
    ));
    let r = c.session.begin_return(true, None).unwrap();
    let Wire::Draining(ack) = c
        .transport_mut()
        .dispatch(KEY, WakeSequence(1), Wire::Drain(r))
        .unwrap()
    else {
        panic!()
    };
    c.session.returned(ack).unwrap();
    assert!(matches!(
        c.transport_mut()
            .dispatch(KEY, WakeSequence(1), Wire::CommitExit(WakeSequence(1)))
            .unwrap(),
        Wire::ExitAck(..)
    ));
    c.session.finish_exit().unwrap();
    let next = OperationLease {
        generation: SessionGeneration(2),
        serial: 43,
    };
    let (_, mut host) = c.into_parts();
    host.rotate(next).unwrap();
    let bytes = host.attached(Target::Full, WakeSequence(2)).unwrap();
    let mut c = Client::new(Session::attach(&bytes, next, KEY.generation).unwrap(), host);
    assert!(matches!(
        service_page(&mut c, PageKind::Update, 0),
        PagePayload::Update(UpdateView {
            stage: Stage::Downloading,
            ..
        })
    ));
    c.send(Command::Update(UpdateOp::Cancel)).unwrap();
    assert!(matches!(
        service_page(&mut c, PageKind::Update, 0),
        PagePayload::Update(UpdateView {
            stage: Stage::Cancelled,
            ..
        })
    ));
}
#[test]
fn single_plan_is_readonly_until_list_reexpands() {
    use PowerCommand::*;
    let mut c = pair(0, false);
    c.send(Command::Power(MockSingle(true))).unwrap();
    c.send(Command::Power(ReadPower)).unwrap();
    let p = &c.session.snapshot().power;
    assert_eq!(p.plans.len(), 1);
    assert_eq!(p.plans[0].id, p.active_plan);
    let select = SelectPowerPlan {
        scheme: Scheme::Travel.id().into(),
        expected: p.active_plan.clone(),
    };
    assert!(!select.allowed(p));
    c.send(Command::Power(MockSingle(false))).unwrap();
    c.send(Command::Power(select)).unwrap();
    assert_eq!(c.session.snapshot().power.active_plan, Scheme::Travel.id());
    for task in [Maintenance::Migrate, Maintenance::Reset] {
        c.send(Command::Maintain(task)).unwrap();
        assert_eq!(c.session.snapshot().maintenance, Some(task));
    }
}

mod plugins;

#[test]
fn zone_power_remembers_brightness_and_tint_with_strict_capabilities() {
    use ZoneEdit::*;
    use ZoneId::*;
    let mut c = pair(0, false);
    c.send(Command::MockLighting(LightingSample::PerKeyThreeZones))
        .unwrap();
    let zone = |c: &Snapshot, id| match c.lighting.zone(id) {
        openme_model::ZoneSupport::Supported(z) => z,
        _ => panic!(),
    };
    let original = c.session.snapshot().lighting;
    for op in [Level(3), CustomRgb(0x120034), Effect(true), Power(false)] {
        c.send(Command::Zone(Front, op)).unwrap();
    }
    let z = zone(c.session.snapshot(), Front);
    assert_eq!(
        (z.level, z.last_nonzero, z.custom_rgb, z.cycling),
        (0, 3, Some(0x120034), true)
    );
    c.send(Command::Zone(Front, Power(true))).unwrap();
    assert_eq!(
        zone(c.session.snapshot(), Front),
        openme_model::Zone { level: 3, ..z }
    );
    for (id, op) in [
        (Front, Level(5)),
        (Front, CustomRgb(0x1000000)),
        (Logo, CustomRgb(0)),
        (Logo, Preset(1)),
        (Logo, Effect(true)),
        (Hinge, Preset(0)),
        (Hinge, CustomRgb(1)),
        (Front, Preset(255)),
    ] {
        assert!(Command::Zone(id, op).apply(c.session.snapshot()).is_err());
    }
    for op in [Level(0), Preset(7)] {
        c.send(Command::Zone(Front, op)).unwrap();
    }
    let s = c.session.snapshot();
    let z = zone(s, Front);
    assert_eq!(
        (z.level, z.color, z.custom_rgb, z.cycling),
        (3, 7, None, false)
    );
    assert_eq!(s.lighting.logo, original.logo);
    assert_eq!(s.lighting.hinge, original.hinge);
    for bad in [
        openme_model::Zone {
            last_nonzero: 0,
            ..z
        },
        openme_model::Zone {
            custom_rgb: Some(0x1000000),
            ..z
        },
        openme_model::Zone {
            supports_custom_rgb: false,
            custom_rgb: Some(1),
            ..z
        },
    ] {
        let mut copy = s.clone();
        copy.lighting.front = openme_model::ZoneSupport::Supported(bad);
        assert!(!copy.valid());
    }
}

#[test]
fn explicit_fan_topology_is_required_and_filtering_is_independent_of_gpu() {
    let mut s = SimHost::sleeping_discrete(KEY).unwrap().current().clone();
    let mut json = serde_json::to_value(&s).unwrap();
    json.as_object_mut().unwrap().remove("Fans").unwrap();
    assert!(serde_json::from_value::<Snapshot>(json.clone()).is_err());
    json["Fans"] = serde_json::json!("Triple");
    assert!(serde_json::from_value::<Snapshot>(json).is_err());
    s.fans = FanTopology::Single;
    let mut t = Tuning::preset(2);
    t.set_duty(1, 0, 40);
    t.set_duty(0, 0, 35);
    s.book.active = "preset_quiet".into();
    let next = Command::ApplyTuning(t).apply(&s).unwrap();
    assert_eq!(next.prefs.tuning.fans[0], t.fans[0]);
    assert_eq!(next.prefs.tuning.fans[1], s.prefs.tuning.fans[1]);
    let mut host = Core::new(KEY, s, SimHost::isolated(0, KEY).unwrap().backend).unwrap();
    let p = SamplingPlan {
        id: 1,
        previous: None,
        target: Target::Full,
        profile: 0,
        revision: Revision(1),
        fields: Demand(Demand::SECOND_FAN),
    };
    assert!(host.plan(KEY, p).is_err());
    let ack = host
        .plan(
            KEY,
            SamplingPlan {
                fields: Demand(Demand::CPU_FAN),
                ..p
            },
        )
        .unwrap();
    assert!(!ack.sample_gpu);
}

mod q20;

#[test]
fn actor_faults_never_become_client_rejections() {
    let mut core = SimHost::isolated(0, KEY).unwrap();
    let req = || Request {
        request_id: RequestId(1),
        revision: Revision(1),
        command: Command::Mode(2),
    };
    let gate = core.admission();
    let foreign = admission::Admission::default();
    let mut q = core.enqueue(KEY, req()).unwrap();
    q.ticket = foreign.reserve().unwrap();
    assert_eq!(
        core.execute(q).err().unwrap(),
        DomainError::Fatal("foreign ticket")
    );
    let first = core.enqueue(KEY, req()).unwrap();
    let second = core.enqueue(KEY, req()).unwrap();
    assert_eq!(
        core.execute(second).err().unwrap(),
        DomainError::Fatal("ticket expired or out of order")
    );
    drop(first);
    let mut obsolete = core.enqueue(KEY, req()).unwrap();
    obsolete.lease.serial += 1;
    assert_eq!(
        core.execute(obsolete).err().unwrap(),
        DomainError::Fatal("obsolete reservation")
    );
    gate.stop();
    assert!(matches!(
        core.enqueue(KEY, req()),
        Err(DomainError::Fatal("admission closed or full"))
    ));
}

#[test]
fn page_continuation_overflow_and_internal_trial_conflicts_are_fatal() {
    let mut core = SimHost::isolated(0, KEY).unwrap();
    let page = PageRequest {
        lease: KEY,
        page_generation: 1,
        request_id: RequestId(u64::MAX),
        base_revision: core.current().revision,
        kind: PageKind::Plugins,
        part: 0,
    };
    assert_eq!(
        core.page(KEY, page, DiagnosticLine::part).err().unwrap(),
        DomainError::Fatal("request exhausted")
    );
    core.deadlines.returns = u64::MAX;
    assert_eq!(
        core.page(KEY, page, DiagnosticLine::part).err().unwrap(),
        DomainError::Fatal("page exhausted")
    );
    let mut core = SimHost::isolated(0, KEY).unwrap();
    let r = Request {
        request_id: RequestId(1),
        revision: core.current().revision,
        command: Command::BeginRefresh {
            display: core.current().display.clone(),
            expected_hz: 165,
            target_hz: 60,
        },
    };
    core.dispatch(KEY, WakeSequence(1), Wire::Request(r))
        .unwrap();
    assert_eq!(
        core.page(KEY, page, DiagnosticLine::part).err().unwrap(),
        DomainError::Peer("trial pending")
    );
    for reason in [
        core.sync_charge().err().unwrap(),
        core.evaluate_display().err().unwrap(),
    ] {
        assert_eq!(
            DomainError::from(reason),
            DomainError::Fatal("trial pending")
        );
    }
}

#[test]
fn acm_requires_a_catalogue_and_exact_receipts() {
    let mut c = pair(0, false);
    assert!(c.session.request(Command::SetAcm(true)).is_err());
    c.send(Command::Filter(true)).unwrap();
    c.send(Command::ReadIcc).unwrap();
    let req = c.session.request(Command::SetAcm(true)).unwrap();
    let raw = c.transport_mut().exchange(&req).unwrap();
    let mut r = Frame::<Receipt>::decode(&raw, KEY, 8 << 20).unwrap();
    let good = r.payload.snapshot.clone();
    for kind in 0..5 {
        let s = r.payload.snapshot.as_mut().unwrap();
        match kind {
            0 => s.icc_status.acm.enabled = false,
            1 => s.icc_status.scope = IccScope::System,
            2 => s.prefs.filter = true,
            3 => s.icc_status.acm.limited = true,
            _ => s.mode = 99,
        }
        assert!(c.session.settle(&r.encode().unwrap()).is_err());
        r.payload.snapshot = good.clone();
    }
    r.payload.outcome = Outcome::Unknown;
    assert!(c.session.settle(&r.encode().unwrap()).is_err());
    c.session.settle(&raw).unwrap();
    let s = c.session.snapshot();
    assert!(!s.prefs.filter && s.icc_status.filter_forced_off);
    assert_eq!(s.icc_status.acm.mode, ColorMode::Wcg);
    assert!(c.session.request(Command::SetAcm(false)).is_err());
    c.send(Command::ReadIcc).unwrap();
    c.send(Command::SetAcm(false)).unwrap();
    assert_eq!(c.session.snapshot().icc_status.acm.mode, ColorMode::Sdr);
}

#[test]
fn icc_catalogue_is_ephemeral_and_delta_is_exact() {
    let mut c = pair(0, false);
    assert!(c.session.request(Command::SelectIcc(IccId(1))).is_err());
    c.send(Command::Filter(true)).unwrap();
    let cat = c.send(Command::ReadIcc).unwrap().icc_catalog.unwrap();
    assert!(cat.valid(c.session.snapshot().icc_status));
    assert!(c.session.request(Command::SelectIcc(IccId(55))).is_err());
    let cmd = Command::SelectIcc(IccId(1));
    let req = c.session.request(cmd.clone()).unwrap();
    let raw = c.transport_mut().exchange(&req).unwrap();
    let mut r = Frame::<Receipt>::decode(&raw, KEY, 8 << 20).unwrap();
    let good = r.payload.snapshot.clone();
    r.payload.snapshot.as_mut().unwrap().mode = 99;
    assert!(c.session.settle(&r.encode().unwrap()).is_err());
    r.payload.snapshot = good;
    r.payload.outcome = Outcome::Rejected;
    assert!(c.session.settle(&r.encode().unwrap()).is_err());
    c.session.settle(&raw).unwrap();
    assert!(c.session.snapshot().icc_status.filter_forced_off);
    assert!(!c.session.snapshot().prefs.filter);
    c.send(Command::ReadIcc).unwrap();
    c.send(Command::RestoreIcc).unwrap();
    assert_eq!(c.session.snapshot().icc_status.active_id, cat.default_id);
}

#[test]
fn page_return_retains_sampling_until_drain_or_disconnect() {
    for exit in [false, true] {
        let mut c = pair(0, false);
        let plan = SamplingPlan {
            id: 1,
            previous: None,
            target: Target::Full,
            profile: 0,
            revision: Revision(1),
            fields: Demand(Demand::BATTERY),
        };
        let slot = Some((KEY.generation, 1));
        c.transport_mut().plan(KEY, plan).unwrap();
        c.session.replace_sampling(KEY, None, 1).unwrap();
        let page = c.session.begin_return(false, None).unwrap();
        assert_eq!(page.release.stopped_sampling, None);
        let mut bad = page.clone();
        bad.release.stopped_sampling = slot;
        let bytes = Wire::ReleasePage(bad.clone()).bytes(KEY).unwrap();
        assert!(Wire::parse(&bytes, KEY, REQUEST_LIMIT).is_err());
        assert!(c
            .transport_mut()
            .dispatch(KEY, WakeSequence(1), Wire::ReleasePage(bad))
            .is_err());
        assert_eq!(c.transport_mut().sampling(), slot);
        assert_eq!(c.session.sampling(), slot);
        if exit {
            let ack = c.transport_mut().accept_return(KEY, page, false).unwrap();
            c.session.returned(ack).unwrap();
            assert_eq!(c.transport_mut().sampling(), slot);
            let r = c.session.begin_return(true, None).unwrap();
            assert_eq!(r.release.stopped_sampling, slot);
            assert_eq!(c.session.sampling(), None);
        }
        assert_eq!(c.session.disconnect().stopped_sampling, slot);
        assert_eq!(c.session.disconnect().stopped_sampling, None);
        assert_eq!(c.transport_mut().revoke().unwrap().stopped_sampling, slot);
        assert_eq!(c.transport_mut().sampling(), None);
    }
}

#[test]
fn q74d_rate_contract_and_trial() {
    let mut h = SimHost::isolated(0, KEY).unwrap();
    h.boundary(RESOURCES_TAG);
    let s = &mut h.snapshot;
    for rates in [
        vec![60, 60],
        vec![165, 60],
        vec![23, 165],
        vec![60, 1001],
        (60..=76).collect(),
    ] {
        s.rates = rates;
        assert!(!s.valid());
    }
    let mut json = serde_json::to_value(&s).unwrap();
    assert!(json.as_object_mut().unwrap().remove("Rates").is_some());
    assert!(serde_json::from_value::<Snapshot>(json).is_err());
    let begin = Command::BeginRefresh {
        display: PANEL.into(),
        expected_hz: 165,
        target_hz: 144,
    };
    for rates in [vec![165], vec![], vec![60, 144], vec![24, 165]] {
        s.rates = rates;
        assert!(
            s.valid() && begin.apply(s).is_err() && Command::LowRefresh(true).apply(s).is_err()
        );
    }
    s.rates = vec![60, 120, 144, 165, 240];
    assert!(Command::LowRefresh(true).apply(s).is_ok());
    let bytes = h.attached(Target::Full, WakeSequence(1)).unwrap();
    let mut c = Client::new(
        Session::attach(&bytes, KEY, SessionGeneration(0)).unwrap(),
        h,
    );
    c.send(begin).unwrap();
    let mut bad = c.session.snapshot().clone();
    assert_eq!(bad.refresh, 144);
    bad.rates.retain(|&hz| hz != 165);
    assert!(!bad.valid());
    let cancel = c.session.trial().unwrap().finish(false);
    c.send(cancel).unwrap();
    assert_eq!(c.session.snapshot().refresh, 165);
}

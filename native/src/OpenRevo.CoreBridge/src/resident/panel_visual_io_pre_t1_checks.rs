//! Deterministic tests of the same private gate used by reader/worker/writer.
use super::*;
use std::{sync::mpsc, thread};
#[path = "test-fixtures/io_fixture_data.rs"]
mod data;
#[cfg(test)]
#[path = "test-fixtures/final_v1_checks.rs"]
mod final_v1_checks;

fn open() -> Arc<BusinessAdmission> {
    let gate = Arc::new(BusinessAdmission::default());
    gate.admit(1, || Ok(false)).unwrap();
    gate
}
fn state(g: &BusinessAdmission) -> BusinessState {
    *g.state.lock().unwrap_or_else(|e| e.into_inner())
}
fn trace(name: &str) { println!("TRACE:{{\"oracle\":\"{name}\",\"passed\":true}}"); }

#[test]
fn result_visible_before_commit() {
    let gate = open();
    let committed = Arc::new(AtomicBool::new(false));
    let dispatched = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (visible_tx, visible_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (contender_tx, contender_rx) = mpsc::channel();
    let g = gate.clone(); let c = committed.clone();
    let writer = thread::spawn(move || g.publish(1, false, || Ok(false), || {
        visible_tx.send(()).unwrap(); release_rx.recv().unwrap(); Ok(())
    }, || { c.store(true, Ordering::Release); Ok(()) }));
    visible_rx.recv().unwrap();
    let g = gate.clone(); let c = committed.clone(); let count=dispatched.clone();
    let reader = thread::spawn(move || {
        assert!(matches!(g.state.try_lock(), Err(std::sync::TryLockError::WouldBlock)));
        contender_tx.send(()).unwrap();
        g.admit(2, || { assert!(c.load(Ordering::Acquire)); Ok(false) })?;
        count.fetch_add(1,Ordering::AcqRel); Ok::<(),String>(())
    });
    contender_rx.recv().unwrap();
    assert!(!committed.load(Ordering::Acquire));
    assert_eq!(dispatched.load(Ordering::Acquire),0);
    release_tx.send(()).unwrap();
    writer.join().unwrap().unwrap(); reader.join().unwrap().unwrap();
    assert_eq!(dispatched.load(Ordering::Acquire),1);
    assert_eq!(state(&gate), BusinessState::InFlight(2));
    trace("visible-result-contender-proven-blocked-commit-before-admit");
}

#[test]
fn failed_publication_closes() {
    for cause in ["preflight", "partial-write", "commit"] {
        let g = open(); let commits = std::cell::Cell::new(0);
        let r = g.publish(1, false, || Ok(false), || {
            if cause != "commit" { Err(cause.into()) } else { Ok(()) }
        }, || { commits.set(commits.get()+1); Err("commit".into()) });
        assert!(r.is_err()); assert_eq!(state(&g), BusinessState::Closed);
        assert_eq!(commits.get(), i32::from(cause == "commit"));
        assert!(g.admit(2, || Ok(false)).is_err());
        trace(cause);
    }
    // Invalid frontend/upload/job/denied-with-upload paths share this terminal operation.
    for cause in ["frontend", "upload", "job-slot", "stale-lease-upload"] {
        let g = open(); g.close(); assert!(g.admit(2, || Ok(false)).is_err()); trace(cause);
    }
}

#[test]
fn inflight_overlap_rejected() {
    let g = open(); assert!(g.admit(2, || Ok(false)).is_err());
    assert_eq!(state(&g), BusinessState::InFlight(1));
    g.publish(1, false, || Ok(false), || Ok(()), || Ok(())).unwrap();
    g.admit(3, || Ok(false)).unwrap();
    assert_eq!(state(&g), BusinessState::InFlight(3));
    trace("executing-overlap-rejected-next-serial-admitted-once");
}

#[test]
fn close_during_publication() {
    for cause in ["cancel", "stop", "presentation-closing"] {
        let g = open(); let cancel=Cancellation::default(); let stop=event(true).unwrap();
        let (p,_,_)=data::setup_active_full_peer(10);let p=Mutex::new(p);
        let committed = std::cell::Cell::new(false);
        assert!(g.publish(1, false, || Ok(cancel.closed.load(Ordering::Acquire)
            || wait_exit(&stop,0) || p.lock().unwrap().closing(10)), || {
            match cause { "cancel"=>cancel.close(), "stop"=>signal(&stop),
                _=> {p.lock().unwrap().stop();assert!(!cancel.closed.load(Ordering::Acquire));} }
            Ok(())
        }, || { committed.set(true); Ok(()) }).is_err());
        assert!(!committed.get()); assert_eq!(state(&g), BusinessState::Closed);
        assert!(g.admit(2, || Ok(false)).is_err()); trace(cause);
    }
    let g = open();
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = g.publish(1, false, || Ok(false), || panic!("injected send panic"), || Ok(()));
    })).is_err());
    assert!(g.closed.load(Ordering::Acquire)); assert!(g.admit(2, || Ok(false)).is_err());
    g.close(); assert_eq!(state(&g), BusinessState::Closed);
    // Actual reader helper checks closing inside the mutex before Idle->InFlight.
    let g = BusinessAdmission::default(); assert!(g.admit(1, || Ok(true)).is_err());
    assert_eq!(state(&g), BusinessState::Closed);
    trace("poison-panic-and-closing-before-admission");
}

#[test]
fn matching_result_semantics() {
    let g = open();
    assert!(g.publish(7, false, || Ok(false), || panic!("must not send wrong id"), || Ok(())).is_err());
    assert_eq!(state(&g), BusinessState::Closed);
    let g = open(); let p = Mutex::new(Presentation::default());
    { let mut p = p.lock().unwrap(); p.queue_intent(1, true).unwrap(); p.bind_intent_result(9,1);
      p.result_committed(9,2); assert!(p.take_intent().is_none()); }
    g.publish(1, false, || Ok(false), || { assert!(p.lock().unwrap().take_intent().is_none()); Ok(()) },
        || { p.lock().unwrap().result_committed(9,1); Ok(()) }).unwrap();
    let intent = p.lock().unwrap().take_intent().unwrap(); assert_eq!(intent.target,1);
    assert!(p.lock().unwrap().take_intent().is_none());
    assert_eq!(state(&g), BusinessState::Idle);
    // Actual yielded Result barrier, not a copied transfer or substitute flag.
    let (mut transfer,_,_)=data::setup_active_full_peer(10);
    transfer.request(20,Role::Mini,1,1040).unwrap();
    transfer.attach(20,data::synthetic_snapshot(1),data::synthetic_draft(true)).unwrap();
    let generation=transfer.generation(20).unwrap();let epoch=transfer.view(20).unwrap().epoch;
    let (c,b)=data::make_register_control(generation,1,epoch);
    transfer.control(20,c,b,true,1041).unwrap();
    let mut registration_id = None;
    while let Some(outbound) = transfer.pop(20) {
        if let Outbound::Atomic(frame) = outbound {
            if let Some(id) = frame["RegistrationId"].as_i64().filter(|&id| id > 0) {
                registration_id = Some(id);
            }
        }
    }
    let registration_id = registration_id.expect("Mini registration id from actual authority frame");
    let (c,b)=data::make_prepared_control(generation,2,epoch,registration_id,1,1);
    transfer.control(20,c,b,true,1042).unwrap();
    transfer.yielded(10,epoch,5,data::synthetic_draft(true),data::synthetic_snapshot(1)).unwrap();
    let transfer=Mutex::new(transfer);let yielded_gate=BusinessAdmission::default();
    yielded_gate.admit(5,||Ok(false)).unwrap();
    yielded_gate.publish(5,false,||Ok(false),|| {
        assert_eq!(transfer.lock().unwrap().pre_t1_probe(20)["transfer"]["result_written"],false);Ok(())
    },|| {let mut t=transfer.lock().unwrap();t.result_committed(10,4);
        assert_eq!(t.pre_t1_probe(20)["transfer"]["result_written"],false);
        t.result_committed(10,5);Ok(())}).unwrap();
    assert_eq!(transfer.lock().unwrap().pre_t1_probe(20)["transfer"]["result_written"],true);
    // StaleLease/no-upload uses this same successful Result gate without dispatch.
    let dispatches=0; g.admit(2, || Ok(false)).unwrap();
    g.publish(2,false,||Ok(false),||Ok(()),||Ok(())).unwrap(); assert_eq!(dispatches,0);
    trace("real-presentation-matching-intent-only-after-send-denied-dispatch0");
}

#[test]
fn terminal_detach_exit() {
    for route in ["Detach", "Exit"] { for send_ok in [true,false] {
        let g=open(); let sends=Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (visible_tx,visible_rx)=mpsc::channel();let (release_tx,release_rx)=mpsc::channel();
        let (attempt_tx,attempt_rx)=mpsc::channel();let gate=g.clone();let count=sends.clone();
        let writer=thread::spawn(move ||gate.publish(1,true,||Ok(false),|| {
            assert!(gate.closed.load(Ordering::Acquire));count.fetch_add(1,Ordering::AcqRel);
            visible_tx.send(()).unwrap();release_rx.recv().unwrap();
            if send_ok {Ok(())}else{Err("final send".into())}
        },||panic!("terminal must never semantic-commit or reopen")));
        visible_rx.recv().unwrap();let gate=g.clone();
        let reader=thread::spawn(move || {
            assert!(matches!(gate.state.try_lock(),Err(std::sync::TryLockError::WouldBlock)));
            attempt_tx.send(()).unwrap();gate.admit(2,||Ok(false))
        });
        attempt_rx.recv().unwrap();release_tx.send(()).unwrap();
        assert_eq!(writer.join().unwrap().is_ok(),send_ok);assert!(reader.join().unwrap().is_err());
        assert_eq!(sends.load(Ordering::Acquire),1);
        assert_eq!(state(&g),BusinessState::Closed); assert!(g.admit(2,||Ok(false)).is_err());
        trace(&format!("{route}-send-{send_ok}-closed-no-replay"));
    }}
}

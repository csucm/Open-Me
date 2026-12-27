use super::*;

fn hot(all: bool) -> Client<SimHost> {
    let h = SimHost::hot_switch(KEY, all).unwrap();
    let bytes = h.attached(Target::Full, WakeSequence(1)).unwrap();
    let mut c = Client::new(
        Session::attach(&bytes, KEY, SessionGeneration(0)).unwrap(),
        h,
    );
    let data = fetch(&mut c);
    c.session.receive_page(KEY, data).unwrap();
    c
}
#[test]
fn soft_lock_is_explicit_and_relocking_keeps_the_return_path() {
    for hot in [false, true] {
        let mut host = SimHost::isolated(0, KEY).unwrap();
        host.snapshot.switching = GpuSwitch::soft(false, hot);
        let bytes = host.attached(Target::Full, WakeSequence(1)).unwrap();
        let mut c = Client::new(
            Session::attach(&bytes, KEY, SessionGeneration(0)).unwrap(),
            host,
        );
        assert!(c.send(c.session.snapshot().select_gpu(0)).is_err());
        assert_eq!(
            c.send(Command::SetIgpuUnlock(true)).unwrap().outcome,
            Outcome::ConfigurationSaved
        );
        assert!(c.send(Command::SetIgpuUnlock(true)).is_err());
        switch(&mut c, 0);
        c.send(Command::SetIgpuUnlock(false)).unwrap();
        let s = c.session.snapshot();
        assert_eq!(
            (s.gpu, s.prefs.running_gpu, s.switching.epoch),
            (0, usize::from(!hot), 3)
        );
        assert_eq!(s.switching.grants(), GpuSwitch::soft(false, hot));
        assert!(s.switching.candidate_valid(s.gpu, s.prefs.running_gpu));
        assert!(!s.switching.permits(0));
        for target in [1, 2] {
            switch(&mut c, target);
        }
    }
}
fn select(c: &mut Client<SimHost>, id: &str) {
    let active = c.session.snapshot().book.active.clone();
    c.send(Command::Manage {
        active,
        edit: TuneEdit::Select(id.into()),
    })
    .unwrap();
}
fn switch(c: &mut Client<SimHost>, target: usize) -> Receipt {
    let cmd = c.session.snapshot().select_gpu(target);
    c.send(cmd).unwrap()
}

#[test]
fn custom_needs_explicit_choice_and_reuses_saved_not_applied_values() {
    let mut c = hot(false);
    let before = c.session.snapshot().clone();
    assert!(c.send(Command::Mode(3)).is_err());
    assert_eq!(c.session.snapshot(), &before);
    assert!(c
        .transport_mut()
        .enqueue(
            KEY,
            Request {
                request_id: RequestId(1),
                revision: before.revision,
                command: Command::Mode(3)
            }
        )
        .is_err());
    select(&mut c, "preset_balance");
    let saved = c.session.snapshot().book.saved;
    c.send(Command::Mode(3)).unwrap();
    assert_eq!(c.session.snapshot().prefs.tuning, saved);
    let mut draft = saved;
    draft.values[0] -= 1;
    c.send(Command::ApplyTuning(draft)).unwrap();
    assert_eq!(c.session.snapshot().prefs.tuning, draft);
    c.send(Command::Mode(0)).unwrap();
    c.send(Command::Mode(3)).unwrap();
    assert_eq!(c.session.snapshot().prefs.tuning, draft);
    assert_eq!(c.session.snapshot().book.saved, draft);
}

#[test]
fn directed_paths_require_runtime_readback_and_expire_stale_commands() {
    let mut c = hot(false);
    let stale = c.session.snapshot().select_gpu(0);
    let r = switch(&mut c, 2);
    assert_eq!(r.result_facts.unwrap().gpu_readback, Some(1));
    assert_eq!(c.session.snapshot().prefs.running_gpu, 1);
    switch(&mut c, 1);
    assert!(c.send(stale).is_err());
    let r = switch(&mut c, 0);
    assert_eq!(r.result_facts.unwrap().gpu_readback, Some(2));
    let s = c.session.snapshot();
    assert_eq!((s.gpu, s.prefs.running_gpu), (0, 0));
    let p = s.permission(Target::Full, Demand(Demand::ALL), 7);
    assert!(!p.sample_gpu && !p.fields.has(Demand::GPU_FIELDS));
    assert!(p.fields.has(Demand::SECOND_FAN) && p.fields.has(Demand::CPU_METRICS));
    assert!(
        !s.permission(Target::Mini, Demand(Demand::ALL), 7)
            .sample_gpu
    );
    switch(&mut c, 1);
    assert!(
        c.session
            .snapshot()
            .permission(Target::Full, Demand(Demand::ALL), 8)
            .sample_gpu
    );
    let mut c = hot(true);
    for to in [2, 0, 1, 0, 2, 1] {
        assert_eq!(
            switch(&mut c, to).result_facts.unwrap().gpu_readback,
            Some(2)
        );
        assert_eq!(c.session.snapshot().prefs.running_gpu, to);
    }
    let mut staged = pair(0, false);
    let r = switch(&mut staged, 0);
    let reboot = staged.session.snapshot();
    assert_eq!(r.result_facts.unwrap().gpu_readback, Some(1));
    assert_eq!((reboot.gpu, reboot.prefs.running_gpu), (0, 1));
    assert!(
        reboot
            .permission(Target::Full, Demand(Demand::FACTORY), 3)
            .sample_gpu
    );
    let one = GpuSwitch {
        paths: 1 << 3,
        ..Default::default()
    };
    assert!(one.hot(1, 0) && !one.hot(0, 1));
}

#[test]
fn fallback_tracks_applied_identity_not_the_editor_and_reentry_rechecks_access() {
    let mut c = hot(false);
    c.send(Command::ApplyTuning(Tuning::default())).unwrap();
    select(&mut c, "preset_quiet");
    switch(&mut c, 0);
    let s = c.session.snapshot();
    assert_eq!((s.mode, s.switching.status), (1, GpuStatus::Balanced));
    c.send(Command::Mode(3)).unwrap();
    assert!(!c.session.snapshot().custom.needs_discrete());
    switch(&mut c, 1);
    select(&mut c, "preset_extreme");
    switch(&mut c, 0);
    assert_eq!(c.session.snapshot().mode, 3);
    c.send(Command::Mode(0)).unwrap();
    assert!(c.send(Command::Mode(3)).is_err());
    assert_eq!(c.session.snapshot().mode, 0);
    switch(&mut c, 1);
    c.send(Command::Mode(3)).unwrap();
    assert!(c.session.snapshot().custom.needs_discrete());
}

#[test]
fn gpu_failures_stop_sampling_without_claiming_balanced() {
    for status in [GpuStatus::Unconfirmed, GpuStatus::BalanceFailed] {
        let mut c = hot(false);
        c.send(Command::ApplyTuning(Tuning::default())).unwrap();
        c.transport_mut()
            .observe_next_gpu(Some(usize::from(status == GpuStatus::Unconfirmed)), None);
        let r = switch(&mut c, 0);
        assert_eq!(r.outcome, Outcome::Unknown);
        let s = c.session.snapshot();
        assert_eq!(s.mode, 3);
        assert_eq!(s.switching.status, status);
        assert_eq!(
            s.prefs.running_gpu,
            usize::from(status == GpuStatus::Unconfirmed)
        );
        for t in [Target::Mini, Target::Full] {
            assert_eq!(s.permission(t, Demand(Demand::ALL), 5).fields.0, 0);
        }
        assert!(c.send(Command::Mode(3)).is_err());
        c.send(if status == GpuStatus::Unconfirmed {
            Command::ReadGpu
        } else {
            Command::Mode(1)
        })
        .unwrap();
        assert_eq!(c.session.snapshot().switching.status, GpuStatus::Ready);
    }
}

#[test]
fn forged_gpu_readback_or_cross_epoch_snapshot_is_rejected() {
    for fault in 0..5 {
        let mut c = hot(false);
        let cmd = c.session.snapshot().select_gpu(0);
        let req = c.session.request(cmd).unwrap();
        let raw = c.transport_mut().exchange(&req).unwrap();
        let mut r = Frame::<Receipt>::decode(&raw, KEY, REPLY_LIMIT)
            .unwrap()
            .payload;
        let s = r.snapshot.as_mut().unwrap();
        match fault {
            0 => r.result_facts.as_mut().unwrap().gpu_readback = Some(1),
            1 => s.prefs.running_gpu = 1,
            2 => s.switching.epoch += 1,
            3 => s.switching.status = GpuStatus::Balanced,
            _ => s.gpu = 1,
        }
        assert!(c.session.settle(&frame(r)).is_err());
    }
}

#[test]
fn custom_request_losing_gpu_race_is_rejected_without_disconnect() {
    let mut c = hot(false);
    select(&mut c, "preset_balance");
    let req = c.session.request(Command::Mode(3)).unwrap();
    let cmd = Frame::<Request>::decode(&req, KEY, REQUEST_LIMIT)
        .unwrap()
        .payload;
    let host = c.transport_mut();
    let before = host.current();
    host.snapshot = before.select_gpu(0).apply(before).unwrap();
    let Wire::Receipt(r) = host
        .dispatch(KEY, WakeSequence(1), Wire::Request(cmd))
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(
        c.session.settle(&frame(r)).unwrap().outcome,
        Outcome::Rejected
    );
    let s = c.session.snapshot();
    assert_eq!(s.mode, 1);
    assert_eq!(
        s.custom.blocked(&s.book, s.tuning_access()),
        Some(CustomPrompt::Discrete)
    );
    assert_eq!(*c.session.phase(), Phase::Active);
}

#[test]
fn absent_runtime_readback_and_invalid_refresh_never_grant_gpu() {
    let mut c = hot(true);
    c.transport_mut().observe_next_gpu(None, None);
    assert_eq!(switch(&mut c, 0).outcome, Outcome::Unknown);
    let req = c.session.request(Command::ReadGpu).unwrap();
    let raw = c.transport_mut().exchange(&req).unwrap();
    let mut r = Frame::<Receipt>::decode(&raw, KEY, REPLY_LIMIT)
        .unwrap()
        .payload;
    r.result_facts.as_mut().unwrap().gpu_readback = None;
    assert!(c.session.settle(&frame(r)).is_err());
    let s = c.session.snapshot();
    assert_eq!(
        s.permission(Target::Full, Demand(Demand::ALL), 3).fields.0,
        0
    );
}

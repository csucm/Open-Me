use super::*;
use openme_core_domain::{SimBackend, SimHost};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{cell::RefCell, rc::Rc};

const ROOT: OperationLease = OperationLease {
    generation: SessionGeneration(1),
    serial: 1,
};
#[derive(Default)]
struct Bus {
    ac_online: Option<bool>,
    screen_pending: bool,
    opened: Vec<OpenTarget>,
    capture: Option<Vec<Vec<u8>>>,
    startup_observed: Option<bool>,
    startup_queries: usize,
    updating: bool,
    preparing: bool,
    update_requests: Vec<CommunityOp>,
    repair_starts: usize,
    repairing: bool,
    repair_joined: bool,
    log: Vec<Event>,
    packet: Vec<u8>,
    broken: bool,
    installs: usize,
    allow: bool,
}
#[derive(Clone, Default)]
struct Mock(Rc<RefCell<Bus>>);
impl System for Mock {
    fn ac_online(&self) -> Option<bool> {
        self.0.borrow().ac_online
    }
    fn screen_pending(&self) -> bool {
        self.0.borrow().screen_pending
    }
    fn begin_open(&mut self, target: OpenTarget) -> bool {
        self.0.borrow_mut().opened.push(target);
        true
    }
    fn poll_open(&mut self) -> Option<OpenResult> {
        Some(OpenResult::Accepted)
    }
    fn update_preparing(&self) -> bool {
        self.0.borrow().preparing
    }
    fn update_active(&self) -> bool {
        self.0.borrow().updating
    }
    fn community(&mut self, op: CommunityOp) -> Community {
        self.0.borrow_mut().update_requests.push(op);
        Community::default()
    }
    fn repair(&mut self, start: Option<(Revision, PowerSnapshot)>) -> RepairState {
        let mut b = self.0.borrow_mut();
        if start.is_some() {
            b.repair_starts += 1;
        }
        RepairState::Idle
    }
    fn query_startup(&mut self) -> Option<bool> {
        let mut b = self.0.borrow_mut();
        b.startup_queries += 1;
        b.startup_observed
    }
    fn repair_active(&self) -> bool {
        self.0.borrow().repairing
    }
    fn join_repair(&mut self) -> Option<RepairState> {
        let mut b = self.0.borrow_mut();
        assert!(!b.log.contains(&Event::Released));
        b.repair_joined = true;
        std::mem::take(&mut b.repairing).then_some(RepairState::BackupFailed)
    }
    fn discard_panel(&mut self) {
        self.0.borrow_mut().packet.clear();
    }
    fn send(&mut self, bytes: &[u8]) -> Checked<()> {
        let mut b = self.0.borrow_mut();
        if b.broken {
            return Err("disconnected");
        }
        if let Some(log) = &mut b.capture {
            log.push(bytes.to_vec());
        }
        b.packet = bytes.to_vec();
        Ok(())
    }
    fn event(&mut self, e: Event) {
        self.0.borrow_mut().log.push(e)
    }
    fn installer(&mut self) -> bool {
        let mut b = self.0.borrow_mut();
        b.installs += 1;
        b.allow
    }
}
type Host = Runtime<SimBackend, Mock>;
fn boot() -> Host {
    boot_core(SimHost::isolated(0, ROOT).unwrap())
}
fn boot_core<B: Backend>(core: Core<B>) -> Runtime<B, Mock> {
    let id = "b".repeat(32);
    let hash = |v: &[u8]| format!("{:X}", Sha256::digest(v));
    let pair = format!(
        "{}  openme-ui.exe\r\n{}  RevoCore.exe\r\n",
        hash(b"ui"),
        hash(b"core")
    );
    let files = [
        ("rust-ui", "openme-ui.exe", b"ui".as_slice()),
        ("resident-core", "RevoCore.exe", b"core".as_slice()),
        ("pair", "openme-pair.sha256", pair.as_bytes()),
    ];
    let list = files
        .map(|(role, path, b)| json!({"role":role,"path":path,"sha256":hash(b),"bytes":b.len()}));
    let manifest =
        json!({"schema":1,"build":id,"frontend":openme_protocol::FRONTEND_CONTRACT,"files":list})
            .to_string();
    let mut set = files.map(|(_, p, b)| (p, b)).to_vec();
    set.push(("single-ui.json", manifest.as_bytes()));
    Runtime::boot(&["--candidate"], &id, &set, ROOT, Mock::default(), |_| {
        Ok(core)
    })
    .unwrap()
}
fn exchange(h: &mut Host, m: Wire) -> Wire {
    h.receive(&m.bytes(h.lease).unwrap()).unwrap();
    Wire::parse(&h.sys.0.borrow().packet, h.lease, REPLY_LIMIT).unwrap()
}
fn connect(h: &mut Host, seq: u64) {
    h.attach(h.next_lease().unwrap(), WakeSequence(seq), Target::Full)
        .unwrap();
    assert!(matches!(exchange(h,Wire::Hello),Wire::Attached(a) if a.wake_sequence.0==seq));
    assert!(h.receive(&Wire::Hello.bytes(h.lease).unwrap()).is_err());
}
#[test]
fn q67_authenticated_open_is_bounded_and_never_replayed() {
    let mut h = boot();
    connect(&mut h, 1);
    for t in [
        OpenTarget::ConfigDir,
        OpenTarget::BackupDir,
        OpenTarget::GitHubIssues,
        OpenTarget::DataRoot,
    ] {
        h.sleeping = true;
        assert!(
            matches!(exchange(&mut h, Wire::Open(t)),Wire::Opened(s,OpenResult::Failed) if s==t)
        );
        h.sleeping = false;
        let msg = Wire::Open(t).bytes(h.lease).unwrap();
        h.receive(&msg).unwrap();
        assert!(h.receive(&msg).is_err());
        h.poll_open().unwrap();
        assert!(
            matches!(Wire::parse(&h.sys.0.borrow().packet,h.lease,REPLY_LIMIT).unwrap(),Wire::Opened(s,OpenResult::Accepted) if s==t)
        );
    }
    assert_eq!(h.sys.0.borrow().opened.len(), 4);
    h.receive(&Wire::Open(OpenTarget::DataRoot).bytes(h.lease).unwrap())
        .unwrap();
    h.disconnect("test").unwrap();
    assert!(h.opening.is_none());
}
#[test]
fn q58_hello_and_previous_frames_cannot_confirm_a_new_open() {
    let mut h = boot();
    connect(&mut h, 3);
    assert!(h.awaiting_frame());
    assert_eq!(h.open_result(false), None);
    assert_eq!(h.open_result(true), Some(false));
    for seq in [2, 4] {
        assert!(h
            .receive(&Wire::Presented(WakeSequence(seq)).bytes(h.lease).unwrap())
            .is_err());
    }
    h.disconnect("graphics initialization failed").unwrap();
    assert_eq!(h.open_result(false), Some(false));
    connect(&mut h, 4);
    exchange(&mut h, Wire::Presented(WakeSequence(4)));
    assert!(!h.awaiting_frame());
    assert_eq!(h.open_result(false), Some(true));
    h.wake(WakeSequence(5), Target::Mini).unwrap();
    assert!(!h.awaiting_frame());
    assert_eq!(h.open_result(false), None);
    assert!(h
        .receive(&Wire::Presented(WakeSequence(4)).bytes(h.lease).unwrap())
        .is_err());
    exchange(&mut h, Wire::Presented(WakeSequence(5)));
    assert_eq!(h.open_result(false), Some(true));
}
fn assert_settings_once(h: &mut Host) {
    h.flush_settings().unwrap();
    let packet = std::mem::take(&mut h.sys.0.borrow_mut().packet);
    assert!(matches!(
        Wire::parse(&packet, h.lease, REPLY_LIMIT).unwrap(),
        Wire::Desktop(Desktop::Settings)
    ));
    h.flush_settings().unwrap();
    assert!(h.sys.0.borrow().packet.is_empty());
}
#[test]
fn q58_settings_idle_connecting_mini_and_pending_tray() {
    for idle in [true, false] {
        let mut h = boot();
        if idle {
            assert_eq!(h.request_settings(), Some(Activation::Full));
        }
        h.attach(
            h.next_lease().unwrap(),
            WakeSequence(1),
            if idle { Target::Full } else { Target::Mini },
        )
        .unwrap();
        assert!(h.request_settings().is_none());
        exchange(&mut h, Wire::Hello);
        h.flush_settings().unwrap();
        assert!(h.request_settings().is_none());
        exchange(&mut h, Wire::Presented(WakeSequence(1)));
        assert_settings_once(&mut h);
        h.tray_pending = true;
        assert_eq!(h.request_settings(), Some(Activation::Full));
        h.wake(WakeSequence(2), Target::Full).unwrap();
        assert!(h.request_settings().is_none());
        exchange(&mut h, Wire::Presented(WakeSequence(2)));
        h.flush_settings().unwrap();
        assert!(h.request_settings().is_none());
        exchange(&mut h, Wire::TrayDone(false));
        assert!(h.tray_error && !h.tray_pending);
        assert_settings_once(&mut h);
    }
}
#[test]
fn q58_settings_survives_drain_and_resume() {
    let mut h = boot();
    connect(&mut h, 1);
    exchange(&mut h, Wire::Presented(WakeSequence(1)));
    let r = release(&h, 1);
    exchange(&mut h, Wire::Drain(r));
    assert_eq!(h.request_settings(), Some(Activation::Full));
    h.wake(WakeSequence(2), Target::Full).unwrap();
    h.flush_settings().unwrap();
    assert!(h.request_settings().is_none());
    assert!(matches!(
        exchange(&mut h, Wire::CommitExit(WakeSequence(1))),
        Wire::Resume(WakeSequence(2), _)
    ));
    exchange(&mut h, Wire::Presented(WakeSequence(2)));
    assert_settings_once(&mut h);
}
#[test]
fn q58_task_failure_withdraws_editing_and_reopen_only_queries() {
    struct Uncertain(bool);
    impl Backend for Uncertain {
        fn execute(&mut self, r: Request, _: &mut Snapshot) -> Checked<Receipt> {
            assert!(matches!(
                r.command,
                Command::Preference(Preference::Startup)
            ));
            assert!(!std::mem::replace(&mut self.0, true), "no write replay");
            Ok(Receipt {
                request_id: r.request_id,
                outcome: Outcome::ConfigurationSaveFailed,
                snapshot: None,
                tuning: None,
                icc_catalog: None,
                message: None,
                result_facts: None,
                trial: None,
            })
        }
    }
    let mut sim = SimHost::isolated(0, ROOT).unwrap();
    sim.revoke_gpu_grant().unwrap();
    let mut s = sim.current().clone();
    s.startup_access = StartupAccess::Ready;
    let mut h = boot_core(Core::new(ROOT, s.clone(), Uncertain(false)).unwrap());
    h.attach(h.next_lease().unwrap(), WakeSequence(1), Target::Full)
        .unwrap();
    let send = |h: &mut Runtime<Uncertain, Mock>, msg: Wire| {
        h.receive(&msg.bytes(h.lease).unwrap()).unwrap()
    };
    send(&mut h, Wire::Hello);
    let lease = h.lease;
    let mut panel = Session::attach(
        &h.core
            .as_ref()
            .unwrap()
            .attached(Target::Full, WakeSequence(1))
            .unwrap(),
        lease,
        ROOT.generation,
    )
    .unwrap();
    h.sys.0.borrow_mut().capture = Some(Vec::new());
    let request = panel
        .request(Command::Preference(Preference::Startup))
        .unwrap();
    send(
        &mut h,
        Wire::Request(
            Frame::<Request>::decode(&request, lease, REQUEST_LIMIT)
                .unwrap()
                .payload,
        ),
    );
    let take = |h: &Runtime<Uncertain, Mock>| {
        Wire::parse(
            &h.sys.0.borrow_mut().capture.as_mut().unwrap().remove(0),
            lease,
            REPLY_LIMIT,
        )
        .unwrap()
    };
    let Wire::Receipt(failure) = take(&h) else {
        panic!("expected failure first")
    };
    assert_eq!(
        panel
            .settle(&Frame::new(lease, failure).encode().unwrap())
            .unwrap()
            .outcome,
        Outcome::ConfigurationSaveFailed
    );
    let Wire::Snapshot(withdrawal) = take(&h) else {
        panic!("missing withdrawal")
    };
    panel
        .adopt(&Frame::new(lease, withdrawal).encode().unwrap())
        .unwrap();
    assert_eq!(panel.snapshot().startup_access, StartupAccess::Unconfirmed);
    let after = h.current().unwrap();
    assert_eq!(after.startup_access, StartupAccess::Unconfirmed);
    assert!(!Command::Preference(Preference::Startup).candidate_for(after));
    assert_eq!(after.options, s.options);
    assert!(after.revision > s.revision);
    send(&mut h, Wire::StartupQuery);
    assert_eq!(
        h.current().unwrap().startup_access,
        StartupAccess::Unconfirmed
    );
    h.sys.0.borrow_mut().startup_observed = Some(!s.options.startup);
    send(&mut h, Wire::StartupQuery);
    send(&mut h, Wire::StartupQuery);
    assert_eq!(h.sys.0.borrow().startup_queries, 2);
    assert!(matches!(take(&h), Wire::StartupChecked));
    let Wire::Snapshot(confirmed) = take(&h) else {
        panic!("missing readback")
    };
    panel
        .adopt(&Frame::new(lease, confirmed).encode().unwrap())
        .unwrap();
    // Snapshot serialization carries only the selection. The catalogue is page data.
    let mut expected = h.current().unwrap().clone();
    expected.book = expected.book.selection();
    assert_eq!(panel.snapshot(), &expected);
    assert!(matches!(take(&h), Wire::StartupChecked));
    assert!(matches!(take(&h), Wire::StartupChecked));
    let after = h.current().unwrap();
    assert_eq!(after.startup_access, StartupAccess::Ready);
    assert_eq!(after.options.startup, !s.options.startup);
    assert!(Command::Preference(Preference::Startup).candidate_for(after));
}
#[test]
fn q57_stop_waits_for_repair_after_panel_has_gone() {
    let mut h = boot();
    connect(&mut h, 1);
    h.sys.0.borrow_mut().repairing = true;
    h.disconnect("closed during repair").unwrap();
    assert!(h.idle() && h.sys.repair_active());
    h.shutdown().unwrap();
    assert!(h.io_drained());
    assert!(!h.ready_to_finish());
    assert!(h.finish().is_err());
    assert!(h.core.is_some());
    assert!(!h.sys.0.borrow().log.contains(&Event::Released));
    h.sys.0.borrow_mut().repairing = false;
    h.finish().unwrap();
    assert!(h.sys.0.borrow().repair_joined);
    assert_eq!(h.sys.0.borrow().log.last(), Some(&Event::Released));
}

#[test]
fn q57_abort_joins_repair_before_releasing_owner() {
    let mut h = boot();
    h.sys.0.borrow_mut().repairing = true;
    assert!(h.start_update().is_err());
    h.abort();
    let bus = h.sys.0.borrow();
    assert!(bus.repair_joined && !bus.repairing);
    assert_eq!(bus.log.last(), Some(&Event::Released));
}

#[test]
fn q57_panel_conflicts_consume_ids_without_changing_device_state() {
    let mut h = boot();
    connect(&mut h, 1);
    h.sys.0.borrow_mut().repairing = true;
    let before = h.current().unwrap().clone();
    for (i, command) in [
        Command::Mode(1),
        Command::PrepareCustomTurbo,
        Command::Power(PowerCommand::ReadPower),
    ]
    .into_iter()
    .enumerate()
    {
        let request_id = RequestId(i as u64 + 1);
        let reply = exchange(
            &mut h,
            Wire::Request(Request {
                request_id,
                command,
                revision: before.revision,
            }),
        );
        assert!(
            matches!(reply, Wire::Receipt(r) if r.request_id == request_id && r.outcome == Outcome::Busy && r.snapshot.is_none())
        );
        assert_eq!(h.current().unwrap(), &before);
    }
    assert!(!h.repair_blocks(&Command::Brightness(45)));
    assert!(!h.repair_blocks(&Command::ReadGpu));
}

#[test]
fn q57_tray_igpu_cannot_prepare_balance_during_repair() {
    let initial = SimHost::isolated(0, ROOT).unwrap().current().clone();
    let mut s = Command::ApplyTuning(initial.book.saved)
        .apply(&initial)
        .unwrap();
    s.switching = GpuSwitch::soft(true, true);
    s.gpu = 1;
    s.prefs.running_gpu = 1;
    let cmd = s.select_gpu(0);
    assert!(cmd.balance_before_igpu(&s));
    struct NoCommands;
    impl Backend for NoCommands {
        fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
            panic!("repair must exclude implicit mode writes")
        }
    }
    let mut h = boot_core(Core::new(ROOT, s, NoCommands).unwrap());
    let lease = h.next_lease().unwrap();
    h.attach(lease, WakeSequence(1), Target::Full).unwrap();
    h.receive(&Wire::Hello.bytes(lease).unwrap()).unwrap();
    h.sys.0.borrow_mut().repairing = true;
    h.disconnect("close panel").unwrap();
    let before = h.current().unwrap().clone();
    assert!(h.repair_blocks(&Command::Preference(Preference::BatteryPerformance)));
    h.tray_gpu(cmd).unwrap();
    assert_eq!(&before, h.current().unwrap());
    assert!(h.pending_write.is_none());
    assert_eq!(h.quick(Quick::Mode(1)).unwrap().outcome, Outcome::Busy);
    assert_eq!(&before, h.current().unwrap());
}

#[test]
fn q66_storage_admission_and_disconnect_after_commit() {
    struct StorageOnly;
    impl Backend for StorageOnly {
        fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
            panic!("unexpected hardware request")
        }
        fn storage(&mut self, op: StorageOp) -> StorageState {
            match op {
                StorageOp::Inspect => StorageState::Info(StorageInfo {
                    root: "test".into(),
                    status: ConfigStatus::Loaded,
                    manual: false,
                    before: false,
                    ticket: 7,
                }),
                StorageOp::Confirm { ticket: 7, .. } => StorageState::ExitRequired {
                    backed_up: true,
                    verified: true,
                },
                _ => panic!("unapproved operation"),
            }
        }
    }
    let s = SimHost::isolated(0, ROOT).unwrap().current().clone();
    for disconnect in [false, true] {
        let mut h = boot_core(Core::new(ROOT, s.clone(), StorageOnly).unwrap());
        h.attach(h.next_lease().unwrap(), WakeSequence(1), Target::Full)
            .unwrap();
        let send = |h: &mut Runtime<StorageOnly, Mock>, msg: Wire| {
            h.receive(&msg.bytes(h.lease).unwrap()).unwrap();
            Wire::parse(&h.sys.0.borrow().packet, h.lease, REPLY_LIMIT).unwrap()
        };
        send(&mut h, Wire::Hello);
        let inspect = || Wire::Storage(StorageOp::Inspect);
        let confirm = || {
            Wire::Storage(StorageOp::Confirm {
                ticket: 7,
                revision: s.revision,
                action: DataAction::Reset,
            })
        };
        assert!(matches!(
            send(&mut h, confirm()),
            Wire::StorageState(StorageState::Stale)
        ));
        for n in 0..5 {
            send(&mut h, inspect());
            h.sys.0.borrow_mut().updating = n == 0;
            h.sys.0.borrow_mut().repairing = n == 1;
            h.sleeping = n == 2;
            h.tray_pending = n == 3;
            h.update = n == 4;
            assert!(matches!(
                send(&mut h, confirm()),
                Wire::StorageState(StorageState::Busy)
            ));
            h.sys.0.borrow_mut().updating = false;
            h.sys.0.borrow_mut().repairing = false;
            h.sleeping = false;
            h.tray_pending = false;
            h.update = false;
            assert!(matches!(
                send(&mut h, confirm()),
                Wire::StorageState(StorageState::Stale)
            ));
        }
        send(&mut h, inspect());
        let stale = Wire::Storage(StorageOp::Confirm {
            ticket: 7,
            revision: Revision(s.revision.0 + 1),
            action: DataAction::Reset,
        });
        assert!(matches!(
            send(&mut h, stale),
            Wire::StorageState(StorageState::Stale)
        ));
        send(&mut h, inspect());
        assert!(matches!(
            send(&mut h, confirm()),
            Wire::StorageState(StorageState::ExitRequired { .. })
        ));
        assert!(h.stopping());
        assert!(h.receive(&confirm().bytes(h.lease).unwrap()).is_err());
        if disconnect {
            h.disconnect("storage").unwrap();
        } else {
            let r = release(&h, 1);
            assert!(matches!(send(&mut h, Wire::Drain(r)), Wire::Draining(_)));
            assert!(matches!(
                send(&mut h, Wire::CommitExit(WakeSequence(1))),
                Wire::ExitAck(..)
            ));
        }
        assert!(h.idle() && h.stopping());
        h.finish().unwrap();
    }
}
#[test]
fn q59_maintenance_admission_precedes_platform_io() {
    struct NoHardware;
    impl Backend for NoHardware {
        fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
            panic!("admission must not reach the device")
        }
    }
    let mut s = SimHost::isolated(0, ROOT).unwrap().current().clone();
    s.startup_access = StartupAccess::Ready;
    s.options.automatic = true;
    let mut h = boot_core(Core::new(ROOT, s.clone(), NoHardware).unwrap());
    h.attach(h.next_lease().unwrap(), WakeSequence(1), Target::Full)
        .unwrap();
    let send = |h: &mut Runtime<NoHardware, Mock>, msg: Wire| {
        h.receive(&msg.bytes(h.lease).unwrap()).unwrap();
        Wire::parse(&h.sys.0.borrow().packet, h.lease, REPLY_LIMIT).unwrap()
    };
    send(&mut h, Wire::Hello);
    h.sys.0.borrow_mut().updating = true;
    let confirm = || {
        Wire::Repair(RepairOp::Confirm {
            revision: s.revision,
            active: s.power.active_plan.clone(),
        })
    };
    assert!(matches!(
        send(&mut h, confirm()),
        Wire::RepairState(RepairState::Busy)
    ));
    assert!(matches!(
        send(&mut h, Wire::Repair(RepairOp::Poll)),
        Wire::RepairState(RepairState::Idle)
    ));
    assert_eq!(h.sys.0.borrow().repair_starts, 0);
    h.sys.0.borrow_mut().updating = false;
    send(&mut h, confirm());
    assert_eq!(h.sys.0.borrow().repair_starts, 1);
    h.sys.0.borrow_mut().repairing = true;
    for op in [
        CommunityOp::Wake,
        CommunityOp::Check,
        CommunityOp::Download("stub".into()),
        CommunityOp::Poll,
        CommunityOp::Cancel,
    ] {
        send(&mut h, Wire::Community(op));
    }
    h.sys.0.borrow_mut().repairing = false;
    send(&mut h, Wire::Community(CommunityOp::Check));
    use CommunityOp::{Cancel, Check, Poll};
    assert_eq!(
        h.sys.0.borrow().update_requests,
        [Poll, Poll, Poll, Poll, Cancel, Check]
    );
}
#[test]
fn q53_repair_rejects_stale_or_sleeping_session_without_io() {
    let mut h = boot();
    connect(&mut h, 1);
    let s = h.current().unwrap().clone();
    let request = |active| {
        Wire::Repair(RepairOp::Confirm {
            revision: s.revision,
            active,
        })
    };
    assert!(matches!(
        exchange(&mut h, request("wrong".into())),
        Wire::RepairState(RepairState::Stale)
    ));
    h.sleeping = true;
    assert!(matches!(
        exchange(&mut h, request(s.power.active_plan)),
        Wire::RepairState(RepairState::Busy)
    ));
    assert!(matches!(
        exchange(&mut h, Wire::Repair(RepairOp::Poll)),
        Wire::RepairState(RepairState::Idle)
    ));
}
fn release<B: Backend>(h: &Runtime<B, Mock>, id: u64) -> Return {
    let c = h.core.as_ref().unwrap();
    Return {
        id,
        sequence: h.wake,
        last: c.last_id(),
        revision: c.current().revision,
        release: Release {
            stopped_sampling: c.sampling(),
            return_trial: None,
            revoke_plugin: None,
            draft: None,
            unknown: None,
        },
    }
}
#[test]
fn deferred_display_consumes_the_id_before_io_and_revokes_on_disconnect() {
    struct Fake;
    impl Backend for Fake {
        fn authorize_display(&mut self) -> Checked<()> {
            Ok(())
        }
        fn execute(&mut self, r: Request, s: &mut Snapshot) -> Checked<Receipt> {
            *s = r.command.apply(s)?;
            Ok(Receipt {
                tuning: None,
                icc_catalog: None,
                request_id: r.request_id,
                outcome: Outcome::ReadbackConfirmed,
                snapshot: Some(s.clone()),
                trial: None,
                result_facts: None,
                message: None,
            })
        }
    }
    let initial = SimHost::isolated(0, ROOT).unwrap().current().clone();
    let mut h = boot_core(Core::new(ROOT, initial, Fake).unwrap());
    let lease = h.next_lease().unwrap();
    h.attach(lease, WakeSequence(1), Target::Full).unwrap();
    h.receive(&Wire::Hello.bytes(lease).unwrap()).unwrap();
    h.display = Some(Default::default());
    for i in 1..=3 {
        let revision = h.current().unwrap().revision;
        let request = || Request {
            request_id: RequestId(i),
            revision,
            command: Command::Brightness(40 + i as i32),
        };
        let pending = h.core().unwrap().begin_display(lease, request()).unwrap();
        assert!(h.core().unwrap().begin_display(lease, request()).is_err());
        h.pending_write = Some(pending);
        assert!(!h.gpu_available());
        h.drain.accept(h.drain.reserve().unwrap()).unwrap();
        assert!(!h.drain.panel_settled());
        if i == 1 {
            h.finish_display().unwrap();
            assert_eq!(h.current().unwrap().brightness, 41);
            assert!(h.rates_due.is_none());
        } else if i == 2 {
            h.schedule_policy(std::time::Instant::now(), true);
            let pending = h.rates_due;
            h.finish_display().unwrap();
            assert_eq!(h.rates_due, pending);
            assert_eq!(h.current().unwrap().brightness, 42);
        } else {
            h.disconnect("lost panel").unwrap();
            assert!(h.idle() && h.pending_write.is_none());
            assert_eq!(h.current().unwrap().brightness, 42);
        }
        assert!(h.drain.panel_settled());
    }
}
#[test]
fn power_settling_survives_topology_and_lcd_events_and_restarts_on_reversal() {
    let mut h = boot();
    let start = std::time::Instant::now();
    let ms = std::time::Duration::from_millis;
    h.schedule_policy(start, false);
    assert_eq!(h.rates_due, Some(start));
    h.schedule_policy(start, true);
    for t in [20, 200, 449] {
        h.schedule_policy(start + ms(t), false);
        assert_eq!(h.rates_due, Some(start + ms(450)));
    }
    h.schedule_policy(start + ms(449), true);
    assert_eq!(h.rates_due, Some(start + ms(899)));
    h.schedule_policy(start + ms(910), false);
    assert_eq!(h.rates_due, Some(start + ms(910)));
}
#[test]
fn supply_events_refresh_only_lcd_on_the_current_lease() {
    struct ReadOnly(std::vec::IntoIter<i32>);
    impl Backend for ReadOnly {
        fn brightness(&mut self) -> Checked<Option<i32>> {
            Ok(Some(self.0.next().unwrap()))
        }
        fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
            panic!("unexpected mode or device write")
        }
    }
    let mut s = SimHost::isolated(0, ROOT).unwrap().current().clone();
    s.switching.writable = 0;
    s.brightness = 19;
    let mut h =
        boot_core(Core::new(ROOT, s.clone(), ReadOnly(vec![0, 82, -1, 42].into_iter())).unwrap());
    h.display_power(Some(PowerEvent::Sleep)).unwrap();
    h.display_power(Some(PowerEvent::Unplug)).unwrap();
    h.display_power(None).unwrap();
    h.topology_changed().unwrap();
    assert!(h.sleeping);
    assert_eq!(h.current().unwrap().brightness, 19);
    h.display_power(Some(PowerEvent::Resume)).unwrap();
    assert!(!h.sleeping);
    assert_eq!(h.current().unwrap().brightness, 0);
    assert!(h.sys.0.borrow().packet.is_empty());
    let lease = h.next_lease().unwrap();
    h.attach(lease, WakeSequence(1), Target::Mini).unwrap();
    h.receive(&Wire::Hello.bytes(lease).unwrap()).unwrap();
    let mut client = Session::attach(
        &h.core()
            .unwrap()
            .attached(Target::Mini, WakeSequence(1))
            .unwrap(),
        lease,
        ROOT.generation,
    )
    .unwrap();
    for (event, value) in [(Some(PowerEvent::Plug), 82), (None, -1)] {
        h.display_power(event).unwrap();
        let Wire::Snapshot(observed) =
            Wire::parse(&h.sys.0.borrow().packet, lease, REPLY_LIMIT).unwrap()
        else {
            panic!()
        };
        client
            .adopt(&Frame::new(lease, observed).encode().unwrap())
            .unwrap();
        assert_eq!(client.snapshot().brightness, value);
        assert_eq!(client.snapshot().mode, s.mode);
        assert_eq!(h.current().unwrap().brightness, value);
    }
    h.sys.0.borrow_mut().broken = true;
    h.panel(|r| r.display_power(Some(PowerEvent::Unplug)))
        .unwrap();
    assert!(h.idle());
    assert_eq!(h.current().unwrap().brightness, 42);
}
#[test]
fn switch_to_mini_revalidates_fields_without_new_wake() {
    let mut h = boot();
    connect(&mut h, 1);
    let s = h.current().unwrap();
    let fields = s.permission(Target::Mini, Demand(Demand::ALL), 2).fields;
    let p = SamplingPlan {
        id: 1,
        previous: None,
        profile: s.profile,
        revision: s.revision,
        target: Target::Full,
        fields: Demand(Demand::BATTERY),
    };
    assert!(matches!(
        exchange(&mut h, Wire::SamplingPlan(p)),
        Wire::Board(_)
    ));
    let mini = SamplingPlan {
        id: 2,
        previous: Some(1),
        target: Target::Mini,
        fields,
        ..p
    };
    assert_ne!(fields.0, 0);
    let over = SamplingPlan {
        fields: Demand(Demand::ALL),
        ..mini
    };
    assert!(h
        .receive(&Wire::SamplingPlan(over).bytes(h.lease).unwrap())
        .is_err());
    assert!(matches!(
        exchange(&mut h, Wire::SamplingPlan(mini)),
        Wire::Board(_)
    ));
}
#[test]
fn stop_orders_resources_before_release() {
    let mut h = boot();
    connect(&mut h, 1);
    h.shutdown().unwrap();
    assert!(matches!(
        Wire::parse(&h.sys.0.borrow().packet, h.lease, REPLY_LIMIT).unwrap(),
        Wire::Desktop(Desktop::Shutdown)
    ));
    assert!(h.finish().is_err() && h.quick(Quick::Mode(2)).is_err());
    let r = release(&h, 1);
    assert!(matches!(
        exchange(&mut h, Wire::Drain(r)),
        Wire::Draining(_)
    ));
    assert!(h.finish().is_err());
    assert!(matches!(
        exchange(&mut h, Wire::CommitExit(WakeSequence(1))),
        Wire::ExitAck(..)
    ));
    h.finish().unwrap();
    assert_eq!(
        h.sys.0.borrow().log,
        [Event::StopAccepting, Event::PanelClosed, Event::Released]
    );
}
#[test]
fn custom_osd_skips_only_preparation_and_requires_confirmed_custom() {
    for (command, manual) in [
        (Command::PrepareCustomTurbo, false),
        (Command::Mode(2), true),
    ] {
        let mut h = boot();
        connect(&mut h, 1);
        let lease = h.lease;
        let Wire::Attached(attached) =
            Wire::parse(&h.sys.0.borrow().packet, lease, REPLY_LIMIT).unwrap()
        else {
            panic!("missing attachment");
        };
        let mut ui = Session::attach(
            &Frame::new(lease, attached).encode().unwrap(),
            lease,
            SessionGeneration(0),
        )
        .unwrap();
        let r =
            Frame::<Request>::decode(&ui.request(command).unwrap(), lease, REQUEST_LIMIT).unwrap();
        let Wire::Receipt(mut reply) = exchange(&mut h, Wire::Request(r.payload)) else {
            panic!("missing mode receipt");
        };
        assert_eq!(reply.outcome, Outcome::ReadbackConfirmed);
        assert_eq!(h.current().unwrap().mode, 2);
        let shown: Vec<_> = h
            .sys
            .0
            .borrow()
            .log
            .iter()
            .filter_map(|e| match e {
                Event::Osd(mode, _) => Some(*mode),
                _ => None,
            })
            .collect();
        assert_eq!(shown, if manual { vec![2] } else { vec![] });
        let custom = Event::Osd(3, h.current().unwrap().options.resident);
        let bytes = Frame::new(lease, &reply).encode().unwrap();
        ui.settle(&bytes).unwrap();
        assert_eq!(ui.snapshot().mode, 2);
        reply.snapshot.as_mut().unwrap().mode = 3;
        let mut wire = Wire::Receipt(reply);
        assert!(custom.confirmed_by(&wire));
        for outcome in [
            Outcome::Busy,
            Outcome::Unknown,
            Outcome::Rejected,
            Outcome::Applied,
        ] {
            let Wire::Receipt(r) = &mut wire else {
                unreachable!()
            };
            r.outcome = outcome;
            assert!(!custom.confirmed_by(&wire));
        }
    }
}

#[test]
fn r31_mode_key_cycles_factory_modes_and_skips_battery_turbo() {
    for (power, expected) in [
        (Some(true), [2, 0, 1, 2]),
        (Some(false), [0, 1, 0, 1]),
        (None, [0, 1, 0, 1]),
    ] {
        let mut h = boot();
        for (i, mode) in expected.into_iter().enumerate() {
            let at = i as u64 * 600;
            assert_eq!(h.press(0, at), Press::Queued);
            let receipt = h.key(0, at + 1, [true; 3], || power).unwrap().unwrap();
            assert!(receipt.outcome.accepted());
            assert_eq!(h.current().unwrap().mode, mode);
            assert_eq!(h.press(0, at + 499), Press::Debounced);
        }
    }
}

#[test]
fn r31_mode_key_forwards_one_request_and_waits_for_panel_receipt() {
    for target in [Target::Full, Target::Mini] {
        let mut h = boot();
        h.attach(h.next_lease().unwrap(), WakeSequence(1), target)
            .unwrap();
        assert!(matches!(exchange(&mut h, Wire::Hello), Wire::Attached(_)));
        let rev = h.current().unwrap().revision;
        assert_eq!(h.press(0, 1000), Press::Queued);
        assert!(h.key(0, 1002, [true; 3], || Some(true)).unwrap().is_none());
        assert!(h.tray_pending);
        let msg = std::mem::take(&mut h.sys.0.borrow_mut().packet);
        let Wire::Desktop(Desktop::Run(q @ Quick::Mode(2))) =
            Wire::parse(&msg, h.lease, REPLY_LIMIT).unwrap()
        else {
            panic!("missing forwarded mode key")
        };
        assert_eq!(h.current().unwrap().mode, 1);
        assert_eq!(h.current().unwrap().revision, rev);
        assert_eq!(h.press(0, 1600), Press::Queued);
        assert!(h.key(0, 1600, [true; 3], || panic!()).unwrap().is_none());
        assert!(h.sys.0.borrow().packet.is_empty());
        let cmd = q.command(h.current().unwrap()).unwrap();
        assert!(matches!(exchange(&mut h, command_request(cmd, rev)),
            Wire::Receipt(r) if r.outcome.accepted()));
        assert!(matches!(
            exchange(&mut h, Wire::TrayDone(true)),
            Wire::TrayDone(true)
        ));
        assert!(!h.tray_pending);
        assert_eq!(h.current().unwrap().mode, 2);
        assert_eq!(h.current().unwrap().revision.0, rev.0 + 1);
        assert!(h.key(0, 1601, [true; 3], || panic!()).unwrap().is_none());
    }
}

#[test]
fn r31_mode_key_never_replays_blocked_events() {
    let mut h = boot();
    for i in 0..6 {
        h.sys.0.borrow_mut().preparing = i == 0;
        h.sys.0.borrow_mut().repairing = i == 1;
        h.sleeping = i == 2;
        h.pending_gpu = i == 3;
        h.tray_pending = i == 4;
        let at = 600 * i;
        assert_eq!(h.press(0, at), Press::Queued);
        let delay = if i == 5 { 2000 } else { 0 };
        assert!(h
            .key(0, at + delay, [true; 3], || Some(true))
            .unwrap()
            .is_none());
    }
    assert_eq!(h.current().unwrap().mode, 1);
    assert!(h.key(0, 5100, [true; 3], || Some(true)).unwrap().is_none());
    assert_eq!(h.press(0, 5200), Press::Queued);
    assert!(h.key(0, 5201, [true; 3], || Some(true)).unwrap().is_some());
}

#[test]
fn r31_mode_key_uses_only_a_confirmed_manual_selection_as_cycle_cursor() {
    struct NoWrite;
    impl Backend for NoWrite {
        fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
            panic!("the panel must own the request")
        }
    }
    for allow in [false, true] {
        let mut s = initial();
        s.hardware = HardwareControl::Active;
        s.mode = openme_model::MODE_UNKNOWN;
        s.mode_pending = true;
        s.native_modes = true;
        s.fans = FanTopology::Dual;
        s.toggle_caps[6] = false;
        s.book.project_turbo(None, None);
        s.options.battery_performance = allow;
        assert!(s.valid());
        let mut h = boot_core(Core::new(ROOT, s, NoWrite).unwrap());
        h.attach(h.next_lease().unwrap(), WakeSequence(1), Target::Mini)
            .unwrap();
        h.receive(&Wire::Hello.bytes(h.lease).unwrap()).unwrap();
        h.sys.0.borrow_mut().packet.clear();
        assert_eq!(h.press(0, 500), Press::Queued);
        assert!(h.key(0, 501, [true; 3], || Some(false)).unwrap().is_none());
        let p = h.sys.0.borrow();
        assert!(p.packet.is_empty());
        assert!(h.current().unwrap().mode_unknown() && h.current().unwrap().tuning_read_only());
    }
}

#[test]
fn preflight_before_owner_and_resident_events() {
    assert!(Host::boot(
        &["--candidate"],
        "",
        &[],
        ROOT,
        Mock::default(),
        |_| panic!("ownership attempted")
    )
    .is_err());
    let mut h = boot();
    assert_eq!(h.press(0, 0), Press::Queued);
    assert_eq!(h.press(0, 1), Press::Coalesced);
    assert!(h.key(0, 3, [true; 3], || Some(true)).unwrap().is_some());
    assert_eq!(h.current().unwrap().mode, 2);
    assert!(h
        .sys
        .0
        .borrow()
        .log
        .iter()
        .any(|e| matches!(e, Event::Osd(2, _))));
    assert!(h.listener_failed(0));
    assert_eq!(h.press(0, 3000), Press::Obsolete);
    assert_eq!(
        h.power(PowerEvent::Unplug).unwrap(),
        Settlement::Confirmed(1)
    );
    assert!(h.quick(Quick::Mode(0)).is_ok());
}
#[test]
fn frames_release_resume_rotate_and_late_rejection() {
    let mut h = boot();
    connect(&mut h, 1);
    let s = h.current().unwrap();
    let plan = SamplingPlan {
        id: 1,
        previous: None,
        target: Target::Full,
        profile: s.profile,
        revision: s.revision,
        fields: Demand(Demand::CPU_METRICS),
    };
    let old = h.lease;
    assert!(matches!(exchange(&mut h,Wire::SamplingPlan(plan)),Wire::Board(a) if a.ack.id==1));
    let req = Wire::Request(Request {
        request_id: RequestId(1),
        command: Command::Mode(0),
        revision: plan.revision,
    })
    .bytes(old)
    .unwrap();
    h.receive(&req).unwrap();
    assert!(
        matches!(Wire::parse(&h.sys.0.borrow().packet,old,REPLY_LIMIT).unwrap(),Wire::Receipt(r) if r.outcome==Outcome::ReadbackConfirmed)
    );
    let p = PageRequest {
        lease: old,
        request_id: RequestId(2),
        page_generation: 1,
        base_revision: h.current().unwrap().revision,
        kind: PageKind::Tuning,
        part: 0,
    };
    assert!(matches!(exchange(&mut h,Wire::PageRequest(p)),Wire::PageData(d) if d.request==p));
    let mut r = release(&h, 1);
    r.release.stopped_sampling = None;
    assert!(matches!(
        exchange(&mut h, Wire::ReleasePage(r)),
        Wire::Released(..)
    ));
    h.start_update().unwrap();
    let r = release(&h, 2);
    assert_eq!(r.release.stopped_sampling, Some((old.generation, 1)));
    assert!(matches!(
        exchange(&mut h, Wire::Drain(r)),
        Wire::Draining(_)
    ));
    assert!(h.receive(&req).is_err());
    h.wake(WakeSequence(2), Target::Mini).unwrap();
    assert!(matches!(
        exchange(&mut h, Wire::CommitExit(WakeSequence(1))),
        Wire::Resume(WakeSequence(2), _)
    ));
    assert_eq!(release(&h, 3).release.stopped_sampling, None);
    let next = SamplingPlan {
        id: 2,
        previous: None,
        revision: h.current().unwrap().revision,
        ..plan
    };
    assert!(matches!(exchange(&mut h,Wire::SamplingPlan(next)),Wire::Board(a) if a.ack.id==2));
    let r = release(&h, 3);
    assert_eq!(r.release.stopped_sampling, Some((old.generation, 2)));
    exchange(&mut h, Wire::Drain(r));
    assert!(matches!(
        exchange(&mut h, Wire::CommitExit(WakeSequence(2))),
        Wire::ExitAck(_, Outcome::Detached)
    ));
    assert!(h.update);
    assert!(h.receive(&req).is_err());
    h.quick(Quick::Mode(1)).unwrap();
    connect(&mut h, 3);
    assert!(h.receive(&req).is_err());
    assert_eq!(h.current().unwrap().mode, 1);
    h.settle_update(None).unwrap();
}
#[test]
fn installer_waits_for_exit_and_cleans_failed_handoff() {
    for (may_start, success) in [(true, false), (false, false), (true, true)] {
        let mut h = boot();
        connect(&mut h, 1);
        h.start_update().unwrap();
        h.sys.0.borrow_mut().allow = success;
        let r = release(&h, 1);
        exchange(&mut h, Wire::Drain(r));
        h.halt();
        assert!(h.finish().is_err() && h.settle_update(Some(may_start)).is_err());
        assert!(h.wake(WakeSequence(2), Target::Mini).is_err());
        exchange(&mut h, Wire::CommitExit(WakeSequence(1)));
        assert!(h.finish().is_err());
        h.settle_update(Some(may_start)).unwrap();
        if !may_start {
            h.finish().unwrap();
        }
        let bus = h.sys.0.borrow();
        assert_eq!(bus.installs, usize::from(may_start));
        assert_eq!(bus.log.contains(&Event::Cleanup), !success);
        assert!(h.core.is_none());
    }
}
fn packet(h: &Host, m: Wire) -> Vec<u8> {
    m.bytes(h.lease).unwrap()
}
#[test]
fn panel_loss_is_local_in_every_phase_and_never_reuses_authority() {
    for stage in ["hello", "active", "draining", "exit_ack"] {
        for write in [false, true] {
            let mut h = boot();
            h.start_update().unwrap();
            h.attach(h.next_lease().unwrap(), WakeSequence(1), Target::Mini)
                .unwrap();
            let old = h.lease;
            let mut outgoing = Wire::Hello;
            if stage != "hello" {
                exchange(&mut h, Wire::Hello);
                let current = h.current().unwrap();
                outgoing = Wire::Request(Request {
                    command: Command::Mode(0),
                    revision: current.revision,
                    request_id: RequestId(1),
                });
                if stage != "active" {
                    let r = release(&h, 1);
                    exchange(&mut h, Wire::Drain(r));
                    outgoing = Wire::CommitExit(WakeSequence(1));
                }
            }
            if write {
                h.sys.0.borrow_mut().broken = true;
                if stage == "draining" {
                    h.panel(|rt| rt.wake(WakeSequence(2), Target::Full))
                        .unwrap();
                } else {
                    let frame = packet(&h, outgoing);
                    h.panel(|rt| rt.receive(&frame)).unwrap();
                }
                h.sys.0.borrow_mut().broken = false;
            } else {
                if stage == "exit_ack" {
                    exchange(&mut h, outgoing);
                }
                h.disconnect("unexpected panel exit").unwrap();
            }
            assert!(h.idle() && h.update && !h.stopping() && !h.tray_pending);
            assert_eq!(
                h.sys
                    .0
                    .borrow()
                    .log
                    .iter()
                    .filter(|e| **e == Event::PanelClosed)
                    .count(),
                1
            );
            assert!(h.sys.0.borrow().packet.is_empty());
            if write && stage == "active" {
                assert_eq!(h.current().unwrap().mode, 0);
            }
            let stale = Wire::Hello.bytes(old).unwrap();
            assert!(h.receive(&stale).is_err());
            h.quick(Quick::Mode(1)).unwrap();
            let private = h.lease;
            assert!(private.generation > old.generation);
            connect(&mut h, 3);
            assert!(h.lease.generation > private.generation);
            assert!(h.receive(&stale).is_err());
            assert_eq!(h.current().unwrap().mode, 1);
            h.settle_update(None).unwrap();
        }
    }
}

#[test]
fn stop_with_broken_pipe_drains_update_and_releases_once() {
    let mut h = boot();
    connect(&mut h, 1);
    h.start_update().unwrap();
    h.sys.0.borrow_mut().broken = true;
    h.panel(Runtime::shutdown).unwrap();
    assert!(h.idle() && h.stopping() && !h.ready_to_finish());
    assert!(h.quick(Quick::Mode(0)).is_err());
    assert!(h
        .attach(h.next_lease().unwrap(), WakeSequence(2), Target::Full)
        .is_err());
    assert!(h.finish().is_err());
    h.settle_update(None).unwrap();
    assert!(h.ready_to_finish());
    h.finish().unwrap();
    let trace = h.sys.clone();
    drop(h);
    assert_eq!(
        trace.0.borrow().log,
        [Event::StopAccepting, Event::PanelClosed, Event::Released]
    );
}

#[test]
fn malformed_frames_and_failed_tray_forward_retire_only_the_peer() {
    let mut h = boot();
    connect(&mut h, 1);
    h.panel(|rt| rt.receive(b"not a frame")).unwrap();
    assert!(h.idle());
    connect(&mut h, 2);
    h.sys.0.borrow_mut().broken = true;
    h.panel(|rt| rt.desktop(Desktop::Run(Quick::Mode(2))))
        .unwrap();
    assert!(h.idle() && !h.tray_pending && !h.stopping());
    h.sys.0.borrow_mut().broken = false;
    connect(&mut h, 3);
    let p = PageRequest {
        lease: h.lease,
        request_id: RequestId(1),
        page_generation: 1,
        base_revision: h.current().unwrap().revision,
        kind: PageKind::Diagnostics,
        part: 9,
    };
    let frame = packet(&h, Wire::PageRequest(p));
    h.panel(|rt| rt.receive(&frame)).unwrap();
    assert!(h.idle());
    for reason in [
        "peer changed",
        "hardware boundary panic",
        "physical restore unconfirmed",
        "request exhausted",
        "owner lost",
        "invalid backend settlement",
        "unclassified",
    ] {
        assert_eq!(
            h.panel(|_| Err(PanelError::from(DomainError::from(reason)))),
            Err(reason)
        );
    }
}

#[test]
fn disconnect_revokes_resources_once_and_blocks_unsettled_work() {
    let mut h = boot();
    connect(&mut h, 1);
    h.core().unwrap().boundary(RESOURCES_TAG);
    let s = h.current().unwrap();
    let plan = SamplingPlan {
        id: 1,
        previous: None,
        target: Target::Full,
        profile: s.profile,
        revision: s.revision,
        fields: Demand(Demand::CPU_FAN),
    };
    exchange(&mut h, Wire::SamplingPlan(plan));
    let s = h.current().unwrap();
    let r = Request {
        request_id: RequestId(1),
        revision: s.revision,
        command: Command::BeginRefresh {
            display: s.display.clone(),
            expected_hz: s.refresh,
            target_hz: 60,
        },
    };
    exchange(&mut h, Wire::Request(r));
    assert!(h.wait_ms().is_some());
    h.disconnect("broken pipe").unwrap();
    assert!(h.wait_ms().is_none() && h.core().unwrap().sampling().is_none());
    let s = h.current().unwrap().clone();
    assert_eq!(s.refresh, 165);
    assert!(matches!(s.last_trial, Some((_, TrialEnd::Restored))));
    connect(&mut h, 2);
    assert_eq!(h.current().unwrap().revision, s.revision);
    let t = h.drain.reserve().unwrap();
    h.drain.accept(t).unwrap();
    assert_eq!(h.disconnect("busy"), Err("unsettled panel transaction"));
    assert!(!h.idle());
}

#[test]
fn disconnect_and_drop_release_exactly_once() {
    for broken in [true, false] {
        let mut h = boot();
        h.start_update().unwrap();
        let trace = h.sys.clone();
        if broken {
            h.attach(h.next_lease().unwrap(), WakeSequence(1), Target::Full)
                .unwrap();
            trace.0.borrow_mut().broken = true;
            assert!(h.receive(&Wire::Hello.bytes(h.lease).unwrap()).is_err());
            h.abort();
        }
        drop(h);
        assert_eq!(
            trace.0.borrow().log,
            [Event::StopAccepting, Event::Cleanup, Event::Released]
        );
    }
}

#[test]
fn update_conflict_is_reversible_without_stopping() {
    let mut h = boot();
    connect(&mut h, 1);
    h.sys.0.borrow_mut().updating = true;
    assert!(h.control_blocked() && !h.update_conflict());
    assert!(!h.mode_changes_blocked());
    h.sys.0.borrow_mut().preparing = true;
    assert!(h.mode_changes_blocked());
    let before = h.current().unwrap().clone();
    for (i, command) in [
        Command::Brightness(30),
        Command::Mode(2),
        Command::BeginRefresh {
            display: before.display.clone(),
            expected_hz: before.refresh,
            target_hz: 60,
        },
    ]
    .into_iter()
    .enumerate()
    {
        let req = Request {
            revision: before.revision,
            request_id: RequestId(i as u64 + 1),
            command,
        };
        assert!(
            matches!(exchange(&mut h,Wire::Request(req)),Wire::Receipt(r) if r.outcome==Outcome::Busy)
        );
    }
    assert_eq!(h.current().unwrap().revision, before.revision);
    assert!(!h.preparing_blocks(&Command::RestoreRefresh {
        trial_id: 1,
        display: before.display.clone()
    }));
    h.sys.0.borrow_mut().preparing = false;
    assert!(!h.preparing_blocks(&Command::Brightness(30)));
    h.sys.0.borrow_mut().repairing = true;
    assert!(h.update_conflict());
    h.sys.0.borrow_mut().repairing = false;
    h.charge_pending = true;
    assert!(h.update_conflict());
    h.charge_pending = false;
    h.pending_gpu = true;
    assert!(h.update_conflict());
    h.pending_gpu = false;
    h.sleeping = true;
    assert!(h.update_conflict());
    h.sleeping = false;
    assert!(!h.update_conflict() && !h.stopping());
}
#[test]
fn board_scope_and_trial_expiry() {
    let mut h = boot();
    connect(&mut h, 1);
    let s = h.current().unwrap();
    let plan = SamplingPlan {
        id: 1,
        previous: None,
        target: Target::Full,
        profile: s.profile,
        revision: s.revision,
        fields: Demand(Demand::CPU_FAN),
    };
    let a = s.permission(plan.target, plan.fields, 1);
    let b = BoardFrame::project(
        s,
        a,
        BoardValues {
            integrated_ready: false,
            rpm: [Some(1300), Some(4700)],
            battery: Some(90),
            cpu_temp: Some(67),
            pl1: Some(33),
            plugged: Some(true),
        },
    );
    assert_eq!(
        b.values,
        BoardValues {
            rpm: [Some(1300), None],
            ..Default::default()
        }
    );
    b.validate(s, plan).unwrap();
    for i in 0..5 {
        let mut bad = b;
        match i {
            0 => bad.epoch += 1,
            1 => bad.mode += 1,
            2 => bad.running += 1,
            3 => bad.ack.id += 1,
            _ => bad.values.pl1 = Some(30),
        }
        assert!(bad.validate(s, plan).is_err());
    }
    let command = Command::BeginRefresh {
        display: s.display.clone(),
        expected_hz: s.refresh,
        target_hz: 60,
    };
    let req = Request {
        revision: s.revision,
        request_id: RequestId(1),
        command,
    };
    assert!(
        matches!(exchange(&mut h,Wire::Request(req)),Wire::Receipt(r) if r.outcome==Outcome::TrialStarted)
    );
    assert!(h.update_conflict());
    h.display = Some(Default::default());
    assert!(!h.gpu_available());
    assert!(h
        .expire_at(std::time::Instant::now() + std::time::Duration::from_millis(TRIAL_MS))
        .unwrap());
    assert_eq!(h.current().unwrap().refresh, 165);
    assert!(!h.gpu_available());
}

#[test]
fn gpu_busy_during_sleep_consumes_id_without_observation() {
    let mut h = boot();
    connect(&mut h, 1);
    h.gpu = Some(Default::default());
    h.display = Some(Default::default());
    let request = Request {
        command: Command::ReadGpu,
        revision: h.current().unwrap().revision,
        request_id: RequestId(1),
    };
    h.display_power(Some(PowerEvent::Sleep)).unwrap();
    assert!(
        matches!(exchange(&mut h,Wire::Request(request)),Wire::Receipt(r) if r.outcome==Outcome::Busy && r.snapshot.is_none())
    );
    assert!(!h.gpu_busy());
    assert_eq!(h.core().unwrap().last_id(), RequestId(1));
    h.display_power(Some(PowerEvent::Plug)).unwrap();
    h.display_power(None).unwrap();
    assert!(h.sleeping);
    assert!(!h.gpu_available());
    h.gpu = None;
    h.display = None;
    let request = Request {
        command: Command::Brightness(45),
        revision: h.current().unwrap().revision,
        request_id: RequestId(2),
    };
    assert!(
        matches!(exchange(&mut h,Wire::Request(request)),Wire::Receipt(r) if r.outcome==Outcome::Busy && r.snapshot.is_none())
    );
}

// The slot queues completions for the test to release. No WMI or GPU probe.
struct PowerProbe {
    calls: Rc<RefCell<Vec<&'static str>>>,
    lcd: crate::platform::lcd::Shared,
    display: String,
    hz: u16,
}
impl Backend for PowerProbe {
    fn sleep_office(&mut self, s: &Snapshot) -> Checked<()> {
        assert_ne!(s.mode, 0);
        self.calls.borrow_mut().push("office");
        Ok(())
    }
    fn wake_mode(&mut self, s: &Snapshot) -> Checked<usize> {
        self.calls.borrow_mut().push("wake");
        Ok(s.mode)
    }
    fn sync_charge(&mut self) -> Checked<Option<u8>> {
        self.calls.borrow_mut().push("charge");
        Ok(None)
    }
    fn evaluate_display(&mut self, _: bool) -> Checked<openme_core_domain::DisplayUpdate> {
        self.calls.borrow_mut().push("rates");
        Ok(openme_core_domain::DisplayUpdate {
            rates: vec![60, 165],
            display: self.display.clone(),
            hz: self.hz,
            retry: None,
        })
    }
    fn brightness(&mut self) -> Checked<Option<i32>> {
        use hardware_adapter::driver::Brightness;
        assert_eq!(self.lcd.borrow_mut().take(None), Brightness::Verified(77));
        self.calls.borrow_mut().push("read");
        Ok(Some(77))
    }
    fn authorize_display(&mut self) -> Checked<()> {
        Ok(())
    }
    fn authorize_gpu_read(&mut self) -> Checked<()> {
        Ok(())
    }
    fn execute(&mut self, r: Request, s: &mut Snapshot) -> Checked<Receipt> {
        use hardware_adapter::driver::Brightness;
        match r.command {
            Command::Brightness(v) => {
                assert_eq!(
                    self.lcd.borrow_mut().take(Some(v as u8)),
                    Brightness::Uncertain(None)
                );
                self.calls.borrow_mut().push("interrupted");
            }
            Command::ReadGpu => {
                *s = s.gpu_observation(None)?;
                self.calls.borrow_mut().push("revoked");
            }
            _ => panic!("unexpected operation"),
        }
        Ok(Receipt {
            tuning: None,
            icc_catalog: None,
            request_id: r.request_id,
            outcome: Outcome::Unknown,
            snapshot: Some(s.clone()),
            trial: None,
            result_facts: None,
            message: None,
        })
    }
}

fn power_host() -> (
    Runtime<PowerProbe, Mock>,
    Rc<RefCell<Vec<&'static str>>>,
    std::sync::mpsc::Receiver<Box<dyn FnOnce()>>,
) {
    configured_power_host(1, false)
}

fn configured_power_host(
    mode: usize,
    office: bool,
) -> (
    Runtime<PowerProbe, Mock>,
    Rc<RefCell<Vec<&'static str>>>,
    std::sync::mpsc::Receiver<Box<dyn FnOnce()>>,
) {
    let mut s = SimHost::isolated(0, ROOT).unwrap().current().clone();
    s.mode = mode;
    if mode == 3 {
        s = Command::ApplyTuning(s.book.saved).apply(&s).unwrap();
        s.prefs.tuning.turbo = true;
        s.prefs.tuning.boost = false;
        s.prefs.tuning.values[6..8].copy_from_slice(&[1, 5]);
        s.book.saved = s.prefs.tuning;
    }
    s.power.supply[3].enabled = Some(office);
    let lcd: crate::platform::lcd::Shared = Default::default();
    let completions = lcd.borrow_mut().simulate_io();
    let calls = Rc::new(RefCell::new(Vec::new()));
    let probe = PowerProbe {
        lcd: lcd.clone(),
        calls: calls.clone(),
        display: s.display.clone(),
        hz: s.refresh,
    };
    let mut h = boot_core(Core::new(ROOT, s, probe).unwrap());
    let lease = h.next_lease().unwrap();
    h.attach(lease, WakeSequence(1), Target::Full).unwrap();
    h.receive(&Wire::Hello.bytes(lease).unwrap()).unwrap();
    h.display = Some(lcd);
    h.gpu = Some(Default::default());
    (h, calls, completions)
}

#[test]
fn q56_sleep_settles_inflight_brightness_before_withdrawing_clocks() {
    let (mut h, calls, io) = configured_power_host(3, true);
    let req = Request {
        request_id: RequestId(1),
        revision: h.current().unwrap().revision,
        command: Command::Brightness(45),
    };
    h.receive(&Wire::Request(req).bytes(h.lease).unwrap())
        .unwrap();
    assert!(h.pending_write.is_some());
    let late = io.try_recv().unwrap();
    h.display_power(Some(PowerEvent::Sleep)).unwrap();
    assert!(h.sleeping && h.pending_write.is_none() && h.drain.panel_settled());
    assert!(h.current().unwrap().custom.applied.is_none());
    assert_eq!(h.sleep_mode, Some((3, true)));
    late();
    h.poll_display().unwrap();
    assert_eq!(&*calls.borrow(), &["interrupted"]);
}

#[test]
fn q56_sleep_commit_survives_failed_panel_notification() {
    for office in [false, true] {
        let (mut h, calls, io) = configured_power_host(3, office);
        h.sys.0.borrow_mut().broken = true;
        h.panel(|rt| rt.display_power(Some(PowerEvent::Sleep)))
            .unwrap();
        assert!(h.sleeping && h.idle());
        assert_eq!(h.sleep_mode, Some((3, true)));
        assert_eq!(calls.borrow().contains(&"office"), office);
        h.display_power(Some(PowerEvent::Resume)).unwrap();
        let due = h.wake_deadline().unwrap();
        while let Ok(done) = io.try_recv() {
            done();
            h.poll_display().unwrap();
        }
        h.poll_wake(due).unwrap();
        h.display_power(Some(PowerEvent::Resume)).unwrap();
        assert!(h.wake_deadline().is_none());
        assert_eq!(calls.borrow().iter().filter(|&&v| v == "wake").count(), 1);
    }
}

#[test]
fn r31_manual_selection_has_no_sleep_target_or_power_action() {
    use PowerEvent::*;
    for event in [Sleep, Plug, Unplug] {
        let mut s = initial();
        s.hardware = HardwareControl::Active;
        s.mode = openme_model::MODE_UNKNOWN;
        s.mode_pending = true;
        s.native_modes = true;
        s.fans = openme_protocol::FanTopology::Dual;
        s.toggle_caps[6] = false;
        s.book.project_turbo(None, None);
        let lcd: crate::platform::lcd::Shared = Default::default();
        let _io = lcd.borrow_mut().simulate_io();
        let calls = Rc::new(RefCell::new(Vec::new()));
        let probe = PowerProbe {
            lcd: lcd.clone(),
            calls: calls.clone(),
            display: s.display.clone(),
            hz: s.refresh,
        };
        let mut h = boot_core(Core::new(ROOT, s, probe).unwrap());
        h.display = Some(lcd);
        h.display_power(Some(event)).unwrap();
        assert!(h.sleep_mode.is_none());
        let current = h.current().unwrap();
        assert!(current.mode_unknown());
        assert!(!calls
            .borrow()
            .iter()
            .any(|&op| matches!(op, "office" | "wake" | "mode")));
    }
}

#[test]
fn q74b_windows_panel_resumes_display_without_native_power_actions() {
    use PowerEvent::*;
    let mut base = initial();
    base.declarative = true;
    base.panel_route = Some(openme_protocol::PanelRoute::Windows);
    base.toggles[3] = false;
    base.windows_camera = openme_protocol::CameraProbe::NoCamera;
    base.mode = openme_model::MODE_UNKNOWN;
    base.mode_pending = true;
    base.power = PowerSnapshot::system(vec![], String::new(), false);
    base.toggle_caps = [false; 9];
    base.light = 0;
    base.rainbow = false;
    base.book.project_turbo(None, None);
    let s = hardware_adapter::projection::project(&base, Default::default()).unwrap();
    let lcd: crate::platform::lcd::Shared = Default::default();
    let io = lcd.borrow_mut().simulate_io();
    let calls = Rc::new(RefCell::new(Vec::new()));
    let probe = PowerProbe {
        lcd: lcd.clone(),
        calls: calls.clone(),
        display: s.display.clone(),
        hz: s.refresh,
    };
    let mut h = boot_core(Core::new(ROOT, s, probe).unwrap());
    let lease = h.next_lease().unwrap();
    h.attach(lease, WakeSequence(1), Target::Full).unwrap();
    h.receive(&Wire::Hello.bytes(lease).unwrap()).unwrap();
    h.display = Some(lcd);
    h.display_power(Some(Unplug)).unwrap();
    assert!(h.rates_due.is_some() && h.power_stable_at.is_some());
    h.display_power(Some(Sleep)).unwrap();
    assert!(h.sleeping && h.sleep_mode.is_none() && calls.borrow().is_empty());
    h.display_power(Some(Resume)).unwrap();
    assert!(!h.sleeping && !h.charge_pending && h.wake_due.is_none());
    assert_eq!(&*calls.borrow(), &["rates"]);
    io.try_recv().unwrap()();
    h.poll_display().unwrap();
    assert_eq!(&*calls.borrow(), &["rates", "read"]);
    assert_eq!(h.current().unwrap().brightness, 77);
}

#[test]
fn q63_declarative_attach_and_power_events_never_authorize_devices() {
    struct NoDevices;
    impl Backend for NoDevices {
        fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
            panic!("unexpected driver call")
        }
        fn brightness(&mut self) -> Checked<Option<i32>> {
            panic!("LCD probe")
        }
        fn unplug_protect(&mut self) -> Checked<bool> {
            panic!("unplug")
        }
        fn wake_mode(&mut self, _: &Snapshot) -> Checked<usize> {
            panic!("wake")
        }
    }
    let mut base = initial();
    base.declarative = true;
    base.hardware = openme_protocol::HardwareControl::Unavailable;
    base.mode = openme_model::MODE_UNKNOWN;
    base.mode_pending = true;
    base.brightness = -1;
    base.refresh = 0;
    base.power = PowerSnapshot::system(vec![], String::new(), false);
    base.toggle_caps = [false; 9];
    base.light = 0;
    base.rainbow = false;
    base.book.project_turbo(None, None);
    let s = hardware_adapter::projection::project(&base, Default::default()).unwrap();
    for target in [Target::Mini, Target::Full] {
        let core = Core::new(ROOT, s.clone(), NoDevices).unwrap();
        let attached = core.attached(target, WakeSequence(1)).unwrap();
        let mut ui = Session::attach(&attached, ROOT, SessionGeneration(0)).unwrap();
        assert!(ui.snapshot().declarative);
        let plan = s.permission(target, Demand(Demand::ALL), 1);
        assert!(!plan.allow_gpu && !plan.sample_gpu && !plan.fields.has(Demand::FACTORY));
        for cmd in [
            Command::ReadGpu,
            Command::ReadIcc,
            Command::ReadTuningAuto,
            Command::Power(PowerCommand::ReadPower),
            Command::Mode(2),
            Command::Toggle(6),
            Command::Battery(60),
            Command::Brightness(55),
            Command::Filter(true),
        ] {
            assert!(ui.request(cmd).is_err());
        }
        assert!(ui
            .request(Command::Preference(Preference::AutoHide(true)))
            .is_ok());
        let mut h = boot_core(core);
        for event in [
            PowerEvent::Sleep,
            PowerEvent::Resume,
            PowerEvent::Unplug,
            PowerEvent::Plug,
        ] {
            h.display_power(Some(event)).unwrap();
            assert_eq!(h.sleeping, matches!(event, PowerEvent::Sleep));
            assert!(h.wake_deadline().is_none() && h.rates_due.is_none());
        }
        h.topology_changed().unwrap();
        assert!(h.current().unwrap().declarative && !h.sleeping);
        h.shutdown().unwrap();
        h.finish().unwrap();
        assert!(h.core.is_none());
    }
}
#[test]
fn q60_restricted_session_keeps_display_and_monitoring_without_mode_authority() {
    struct NoMode;
    impl Backend for NoMode {
        fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
            panic!("unexpected backend request")
        }
        fn unplug_protect(&mut self) -> Checked<bool> {
            panic!("no owned high mode")
        }
        fn wake_mode(&mut self, _: &Snapshot) -> Checked<usize> {
            panic!("no wake target")
        }
    }
    let mut s = SimHost::isolated(0, ROOT).unwrap().current().clone();
    s.mode = openme_model::MODE_UNKNOWN;
    assert!(!s.valid());
    s.mode_pending = true;
    assert!(s.valid());
    for target in [Target::Mini, Target::Full] {
        let mut core = Core::new(ROOT, s.clone(), NoMode).unwrap();
        let mut ui = Session::attach(
            &core.attached(target, WakeSequence(1)).unwrap(),
            ROOT,
            SessionGeneration(0),
        )
        .unwrap();
        let plan = s.permission(target, Demand(Demand::ALL), 1);
        assert!(!plan.fields.has(Demand::FACTORY));
        assert!(plan.fields.has(Demand::CPU_TEMP));
        assert!(Quick::Mode(1).command(&s).is_err());
        assert!(Quick::Toggle(6, s.toggles[6]).command(&s).is_err());
        for cmd in [
            Command::Mode(0),
            Command::Mode(1),
            Command::Mode(2),
            Command::Mode(3),
            Command::PrepareCustomTurbo,
            Command::Toggle(6),
            Command::SetIgpuUnlock(true),
            // A stale switching receipt still fails, independently of mode.
            Command::Gpu {
                target: 0,
                expected: s.gpu,
                running: s.prefs.running_gpu,
                epoch: s.switching.epoch + 1,
            },
            Command::ApplyCpuFans {
                active: s.book.active.clone(),
                baseline_id: 1,
                pl1: 50,
                pl2: 60,
                pl4: 100,
                thermal: CpuThermal::Keep,
                fans: CpuFans::KeepFactory,
                gpu_power: GpuPower::Keep,
                offsets: None,
                ramp_smooth: false,
                ramp_ms: 100,
            },
        ] {
            assert!(!cmd.candidate_for(&s) && cmd.apply(&s).is_err());
            assert!(ui.request(cmd).is_err());
        }
        let brightness = Command::Brightness(55);
        assert!(brightness.apply(&s).unwrap().mode_unknown());
        assert!(ui.request(brightness).is_ok());
        assert!(!core.unplug_protect().unwrap());
        assert!(core.sleep_office().is_err() && core.wake_mode(false).is_err());
        let mut h = boot_core(core);
        let generation = h.keys.generation();
        assert_eq!(h.press(generation, 1000), Press::Queued);
        assert!(h
            .key(generation, 1001, [true; 3], || Some(true))
            .unwrap()
            .is_none());
        h.policy.sleep_office = true;
        h.policy.restore_ac = true;
        for event in [
            PowerEvent::Sleep,
            PowerEvent::Resume,
            PowerEvent::Unplug,
            PowerEvent::Plug,
        ] {
            assert_eq!(h.power(event).unwrap(), Settlement::Unchanged);
            h.display_power(Some(event)).unwrap();
            assert!(h.current().unwrap().mode_unknown() && h.wake_deadline().is_none());
        }
        assert!(h.current().unwrap().mode_pending);
    }
}
#[test]
fn q56_failed_standard_wake_withdraws_confirmation_until_explicit_mode() {
    struct Unreadable;
    impl Backend for Unreadable {
        fn wake_mode(&mut self, _: &Snapshot) -> Checked<usize> {
            Err("wake supply unknown")
        }
        fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
            panic!("unexpected request")
        }
    }
    for mode in 0..=2 {
        let mut s = SimHost::isolated(0, ROOT).unwrap().current().clone();
        s.mode = mode;
        let mut core = Core::new(ROOT, s.clone(), Unreadable).unwrap();
        let mut ui = Session::attach(
            &core.attached(Target::Full, WakeSequence(1)).unwrap(),
            ROOT,
            SessionGeneration(0),
        )
        .unwrap();
        assert!(!core.wake_mode(false).unwrap());
        let next = core.current();
        assert!(next.mode_pending);
        let mut stale = next.clone();
        stale.options.restore_mode = !stale.options.restore_mode;
        assert!(ui
            .adopt(&Frame::new(ROOT, stale).encode().unwrap())
            .is_err());
        ui.adopt(&Frame::new(ROOT, next.clone()).encode().unwrap())
            .unwrap();
        assert_eq!(ui.snapshot().mode, mode);
        assert!(Command::Brightness(55).apply(next).unwrap().mode_pending);
        assert!(!Command::Mode(mode).apply(next).unwrap().mode_pending);
        assert_eq!(next.book, s.book);
        assert!(core.wake_mode(false).is_err());
    }
}

#[test]
fn q52_temporary_office_is_once_and_never_replaces_the_wake_target() {
    use PowerEvent::*;
    for (mode, enabled, late, count) in [
        (2, false, false, 0),
        (0, true, false, 0),
        (1, true, true, 0),
        (1, true, false, 1),
        (2, true, false, 1),
    ] {
        let (mut h, calls, io) = configured_power_host(mode, enabled);
        let original = h.current().unwrap().book.clone();
        let posted = late.then(|| crate::platform::gpu::tick_ms().wrapping_sub(5000));
        h.display_power_at(Some(Sleep), posted).unwrap();
        h.display_power(Some(Sleep)).unwrap();
        assert_eq!(
            calls.borrow().iter().filter(|&&v| v == "office").count(),
            count
        );
        assert_eq!(h.sleep_mode.unwrap().0, mode);
        assert_eq!(h.current().unwrap().mode, mode);
        h.display_power(Some(Resume)).unwrap();
        let due = h.wake_deadline().unwrap();
        while let Ok(f) = io.try_recv() {
            f();
            h.poll_display().unwrap();
        }
        h.poll_wake(due).unwrap();
        assert_eq!(calls.borrow().iter().filter(|&&v| v == "wake").count(), 1);
        assert_eq!(h.current().unwrap().mode, mode);
        assert_eq!(h.current().unwrap().book, original);
    }
}

#[test]
fn update_preparation_defers_sleep_and_resume_modes_until_revoked() {
    use PowerEvent::*;
    let (mut h, calls, io) = configured_power_host(2, true);
    h.sys.0.borrow_mut().preparing = true;
    h.display_power(Some(Sleep)).unwrap();
    assert!(!calls.borrow().contains(&"office"));
    h.display_power(Some(Resume)).unwrap();
    let due = h.wake_deadline().unwrap();
    while let Ok(f) = io.try_recv() {
        f();
        h.poll_display().unwrap();
    }
    h.poll_wake(due).unwrap();
    assert!(!calls.borrow().contains(&"wake"));
    assert!(h.update_must_yield() && h.update_conflict() && !h.stopping());
    h.sys.0.borrow_mut().preparing = false;
    assert!(!h.mode_changes_blocked() && !h.update_must_yield());
    h.poll_wake(due).unwrap();
    h.poll_wake(due).unwrap();
    assert_eq!(calls.borrow().iter().filter(|&&c| c == "wake").count(), 1);
}
#[test]
fn q50_paired_resume_waits_for_settlement_and_consumes_once() {
    use PowerEvent::*;
    let (mut h, calls, io) = power_host();
    h.display_power(Some(Resume)).unwrap();
    assert!(h.wake_deadline().is_none());
    io.try_recv().unwrap()();
    h.poll_display().unwrap();
    for ev in [Sleep, Sleep, Resume, Resume] {
        h.display_power(Some(ev)).unwrap();
    }
    let due = h.wake_deadline().unwrap();
    while let Ok(f) = io.try_recv() {
        f();
        h.poll_display().unwrap();
    }
    h.poll_wake(due - std::time::Duration::from_millis(1))
        .unwrap();
    assert!(!calls.borrow().contains(&"wake"));
    h.poll_wake(due).unwrap();
    h.poll_wake(due).unwrap();
    h.display_power(Some(Resume)).unwrap();
    assert!(h.wake_deadline().is_none());
    assert_eq!(calls.borrow().iter().filter(|&&c| c == "wake").count(), 1);
}

#[test]
fn q50_manual_mode_wins_over_queued_restore() {
    use PowerEvent::*;
    let mut h = boot();
    h.display_power(Some(Sleep)).unwrap();
    h.display_power(Some(Resume)).unwrap();
    assert!(h.wake_deadline().is_some());
    assert_eq!(
        h.quick(Quick::Mode(0)).unwrap().outcome,
        Outcome::ReadbackConfirmed
    );
    assert!(h.sleep_mode.is_none() && h.wake_deadline().is_none());
}

#[test]
fn sleep_holds_supply_and_topology_until_resume_then_refreshes_once() {
    use PowerEvent::*;
    let (mut h, calls, io) = power_host();
    h.gpu.as_ref().unwrap().borrow_mut().seed_test_grant();
    h.schedule_charge_sync();
    h.schedule_policy(std::time::Instant::now(), true);
    for event in [Some(Sleep), Some(Sleep), Some(Plug), Some(Unplug), None] {
        h.display_power(event).unwrap();
        h.poll_display().unwrap();
        assert!(h.sleeping && !h.rates_ready() && !h.gpu_available());
        assert!(h.power_stable_at.is_none() && h.charge_pending);
        assert!(calls.borrow().is_empty() && io.try_recv().is_err());
    }
    h.topology_changed().unwrap();
    assert!(h.sleeping && !h.rates_ready() && !h.gpu_available());
    assert_eq!(h.gpu.as_ref().unwrap().borrow().test_stale(), Some(true));
    for (id, command) in [(1, Command::ReadGpu), (2, Command::Brightness(45))] {
        let req = Request {
            revision: h.current().unwrap().revision,
            request_id: RequestId(id),
            command,
        };
        h.receive(&Wire::Request(req).bytes(h.lease).unwrap())
            .unwrap();
        assert!(
            matches!(Wire::parse(&h.sys.0.borrow().packet,h.lease,REPLY_LIMIT).unwrap(),
            Wire::Receipt(r) if r.outcome == Outcome::Busy && r.request_id == RequestId(id))
        );
    }
    assert!(!h.gpu_busy() && io.try_recv().is_err() && calls.borrow().is_empty());
    h.display_power(Some(Resume)).unwrap();
    assert!(!h.sleeping && !h.charge_pending && !h.gpu_available());
    assert_eq!(&*calls.borrow(), &["charge", "rates"]);
    io.try_recv().unwrap()();
    h.poll_display().unwrap();
    h.poll_display().unwrap();
    assert_eq!(&*calls.borrow(), &["charge", "rates", "read"]);
    assert!(h.gpu_available() && io.try_recv().is_err());
}

#[test]
fn awake_supply_settles_and_unsolicited_resume_is_safe() {
    use std::time::{Duration, Instant};
    use PowerEvent::*;
    let (mut h, calls, io) = power_host();
    for e in [Plug, Unplug] {
        let before = Instant::now();
        h.display_power(Some(e)).unwrap();
        let due = h.power_stable_at.unwrap();
        assert!(due >= before + Duration::from_millis(450));
        assert!(due <= Instant::now() + Duration::from_millis(450));
        h.display_power(None).unwrap();
        assert_eq!(h.rates_due, Some(due));
        assert!(!h.sleeping && calls.borrow().is_empty() && io.try_recv().is_err());
    }
    let (mut h, calls, io) = power_host();
    for event in [None, Some(Resume), Some(Resume)] {
        calls.borrow_mut().clear();
        h.display_power(event).unwrap();
        assert!(!h.sleeping && !h.charge_pending && h.power_stable_at.is_none());
        io.try_recv().unwrap()();
        h.poll_display().unwrap();
        assert!(h.gpu_available() && io.try_recv().is_err());
        if event.is_some() {
            assert_eq!(&*calls.borrow(), &["charge", "rates", "read"]);
        } else {
            assert_eq!(&*calls.borrow(), &["rates", "read"]);
        }
    }
}

#[test]
fn sleep_discards_late_lcd_read_and_settles_write_only_once() {
    use PowerEvent::*;
    for write in [false, true] {
        let (mut h, calls, io) = power_host();
        let original = h.current().unwrap().brightness;
        if write {
            let req = Request {
                request_id: RequestId(1),
                revision: h.current().unwrap().revision,
                command: Command::Brightness(45),
            };
            h.receive(&Wire::Request(req).bytes(h.lease).unwrap())
                .unwrap();
            assert!(h.pending_write.is_some());
        } else {
            h.topology_changed().unwrap();
            calls.borrow_mut().clear();
        }
        let late = io.try_recv().unwrap();
        for event in [Some(Sleep), Some(Plug), None] {
            h.display_power(event).unwrap();
            assert!(h.sleeping && h.pending_write.is_none() && h.drain.panel_settled());
        }
        late();
        h.poll_display().unwrap();
        assert_eq!(h.current().unwrap().brightness, original);
        assert!(io.try_recv().is_err() && !h.display.as_ref().unwrap().borrow().busy());
        if write {
            assert_eq!(&*calls.borrow(), &["interrupted"]);
        } else {
            assert!(calls.borrow().is_empty());
        }
    }
}

#[test]
fn sleep_cancels_inflight_gpu_observation_and_retires_its_admission() {
    use PowerEvent::*;
    let (mut h, calls, io) = power_host();
    let gpu = h.gpu.clone().unwrap();
    let req = Request {
        request_id: RequestId(1),
        revision: h.current().unwrap().revision,
        command: Command::ReadGpu,
    };
    let lease = h.lease;
    h.pending_write = Some(h.core().unwrap().begin_display(lease, req).unwrap());
    h.pending_gpu = true;
    h.drain.accept(h.drain.reserve().unwrap()).unwrap();
    let finish = gpu.borrow_mut().pending_read();
    for event in [Some(Sleep), Some(Plug), None] {
        h.display_power(event).unwrap();
        assert!(h.sleeping && !h.pending_gpu && h.pending_write.is_none());
        assert!(gpu.borrow().read_cancelled() && h.drain.panel_settled());
        assert!(!h.gpu_available() && io.try_recv().is_err());
    }
    finish.send(()).unwrap();
    gpu.borrow_mut().drain().unwrap();
    h.poll_display().unwrap();
    assert_eq!(&*calls.borrow(), &["revoked"]);
    assert_eq!(h.current().unwrap().switching.writable, 0);
}

#[test]
fn sleep_rolls_back_trial_before_supply_noise_with_or_without_lcd_slot() {
    use PowerEvent::*;
    for display in [false, true] {
        let mut h = boot();
        connect(&mut h, 1);
        let s = h.current().unwrap();
        let initial = s.refresh;
        let request = Request {
            command: Command::BeginRefresh {
                display: s.display.clone(),
                expected_hz: initial,
                target_hz: 60,
            },
            revision: s.revision,
            request_id: RequestId(1),
        };
        assert!(
            matches!(exchange(&mut h, Wire::Request(request)), Wire::Receipt(r) if r.outcome == Outcome::TrialStarted)
        );
        if display {
            h.display = Some(Default::default());
        }
        for event in [Some(Sleep), Some(Plug), None] {
            h.display_power(event).unwrap();
            let s = h.current().unwrap();
            assert!(h.sleeping && s.trial.is_none() && s.refresh == initial);
            assert!(matches!(s.last_trial, Some((_, TrialEnd::Expired))));
        }
    }
}

struct MissingGpuResult;
impl Backend for MissingGpuResult {
    fn authorize_display(&mut self) -> Checked<()> {
        Ok(())
    }
    fn execute(&mut self, r: Request, s: &mut Snapshot) -> Checked<Receipt> {
        // A cancelled or unstarted worker has no matching observation.
        *s = s.failed_gpu(&r.command, GpuStatus::Unconfirmed)?;
        Ok(Receipt {
            tuning: None,
            icc_catalog: None,
            request_id: r.request_id,
            outcome: Outcome::Unknown,
            snapshot: Some(s.clone()),
            trial: None,
            result_facts: None,
            message: None,
        })
    }
}
#[test]
fn idle_panel_changes_defer_recheck_but_interrupted_gpu_requests_revoke() {
    for (interrupted, event, disconnect) in [
        (false, None, false),
        (false, Some(PowerEvent::Sleep), false),
        (false, Some(PowerEvent::Unplug), false),
        (true, None, false),
        (true, Some(PowerEvent::Sleep), false),
        (true, None, true),
    ] {
        let mut s = SimHost::isolated(0, ROOT).unwrap().current().clone();
        s.switching.writable = 6;
        s.switching.igpu_lock = openme_protocol::IgpuLock::Hard;
        let cmd = s.select_gpu(2);
        let mut h = boot_core(Core::new(ROOT, s, MissingGpuResult).unwrap());
        let lease = h.next_lease().unwrap();
        h.attach(lease, WakeSequence(1), Target::Mini).unwrap();
        h.receive(&Wire::Hello.bytes(lease).unwrap()).unwrap();
        h.display = Some(Default::default());
        h.gpu = Some(Default::default());
        let gpu = h.gpu.clone().unwrap();
        gpu.borrow_mut().mark_stale();
        assert_eq!(gpu.borrow().test_stale(), None);
        gpu.borrow_mut().seed_test_grant();
        // Keep LCD policy deferred throughout this in-memory test.
        h.power_stable_at = Some(std::time::Instant::now() + std::time::Duration::from_secs(60));
        if interrupted {
            let r = Request {
                request_id: RequestId(1),
                revision: h.current().unwrap().revision,
                command: cmd,
            };
            h.pending_write = Some(h.core().unwrap().begin_display(lease, r).unwrap());
            h.pending_gpu = true;
            h.drain.accept(h.drain.reserve().unwrap()).unwrap();
        }
        if disconnect {
            h.disconnect("cancel pending GPU").unwrap();
            assert!(h.idle() && h.sys.0.borrow().packet.is_empty());
        } else {
            h.display_power(event).unwrap();
        }
        let switching = &h.current().unwrap().switching;
        if interrupted {
            assert_eq!(gpu.borrow().test_stale(), None);
            assert_eq!(switching.writable, 0);
            assert_eq!(switching.status, GpuStatus::Unconfirmed);
            assert!(!h.pending_gpu && h.pending_write.is_none() && h.drain.panel_settled());
        } else {
            assert_eq!(
                gpu.borrow().test_stale(),
                Some(!matches!(event, Some(PowerEvent::Unplug)))
            );
            assert_eq!(switching.writable, 6);
            assert!(switching.status.confirmed() && !gpu.borrow().busy());
        }
    }
}
#[test]
fn panel_and_idle_tray_stage_only_under_async_admission() {
    for panel in [false, true] {
        let mut s = SimHost::isolated(0, ROOT).unwrap().current().clone();
        s.switching.writable = 6;
        s.switching.igpu_lock = openme_protocol::IgpuLock::Hard;
        let q = Quick::Gpu {
            target: 2,
            expected: 1,
            running: 1,
            epoch: 0,
        };
        let mut h = boot_core(Core::new(ROOT, s, MissingGpuResult).unwrap());
        h.display = Some(Default::default());
        h.gpu = Some(Default::default());
        assert!(h.quick(q).is_err());
        let cmd = q.command(h.current().unwrap()).unwrap();
        if panel {
            let lease = h.next_lease().unwrap();
            h.attach(lease, WakeSequence(1), Target::Full).unwrap();
            h.receive(&Wire::Hello.bytes(lease).unwrap()).unwrap();
            let req = Request {
                revision: h.current().unwrap().revision,
                request_id: RequestId(1),
                command: cmd,
            };
            h.receive(&Wire::Request(req).bytes(lease).unwrap())
                .unwrap();
        } else {
            h.tray_gpu(cmd).unwrap();
        }
        assert_eq!(h.current().unwrap().switching.writable, 0);
        assert!(q.command(h.current().unwrap()).is_err());
        assert!(h.pending_write.is_none() && h.drain.panel_settled());
    }
}

#[test]
fn r31_charge_replug_is_one_shot_and_never_restarts_a_watch() {
    use std::cell::Cell;
    struct Charge(Rc<Cell<bool>>, Rc<Cell<u32>>);
    impl Backend for Charge {
        fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
            panic!("unexpected command")
        }
        fn charge_deadline(&self) -> Option<std::time::Instant> {
            self.0
                .get()
                .then(|| std::time::Instant::now() + std::time::Duration::from_secs(60))
        }
        fn sync_charge(&mut self) -> Checked<Option<u8>> {
            self.1.set(self.1.get() + 1);
            Ok(Some(80))
        }
    }
    for percent in [60, 80, 100] {
        let watch = Rc::new(Cell::new(false));
        let count = Rc::new(Cell::new(0));
        let mut s = SimHost::isolated(0, ROOT).unwrap().current().clone();
        s.percent = Some(percent);
        s.charge = ChargeState {
            gate_active: openme_protocol::Signal::Off,
            override_owned: openme_protocol::Signal::Off,
            phase: if percent == 60 {
                ChargePhase::RolledBack
            } else {
                ChargePhase::Unknown
            },
            ..ChargeState::for_route(ChargeRoute::Confirmed)
        };
        let mut h = boot_core(Core::new(ROOT, s, Charge(watch.clone(), count.clone())).unwrap());
        let lcd: crate::platform::lcd::Shared = Default::default();
        let _rx = lcd.borrow_mut().simulate_io();
        h.display = Some(lcd);
        h.gpu = Some(Default::default());
        h.display_power(Some(PowerEvent::Plug)).unwrap();
        assert_eq!(count.get(), u32::from(percent != 100));
        h.display_power(Some(PowerEvent::Plug)).unwrap();
        assert!(!h.charge_pending);
        assert_eq!(count.get(), u32::from(percent != 100));
        h.display_power(Some(PowerEvent::Unplug)).unwrap();
        watch.set(true);
        h.display_power(Some(PowerEvent::Plug)).unwrap();
        assert!(!h.charge_pending);
        h.schedule_charge_sync();
        h.sync_charge_if_idle().unwrap();
        assert!(!h.charge_pending);
        assert_eq!(count.get(), u32::from(percent != 100));
    }
}

#[test]
fn charge_sync_defers_for_gpu_publishes_once_and_does_not_retry() {
    use std::cell::Cell;
    struct Charge(Rc<Cell<u32>>);
    impl Backend for Charge {
        fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
            panic!("unexpected command")
        }
        fn sync_charge(&mut self) -> Checked<Option<u8>> {
            self.0.set(self.0.get() + 1);
            Ok(match self.0.get() {
                1 => Some(60),
                2 => None,
                _ => panic!("unexpected retry"),
            })
        }
    }
    let n = Rc::new(Cell::new(0));
    let mut s = SimHost::isolated(0, ROOT).unwrap().current().clone();
    s.percent = Some(80);
    s.switching.writable = 0;
    let mut h = boot_core(Core::new(ROOT, s, Charge(n.clone())).unwrap());
    h.display = Some(Default::default());
    h.gpu = Some(Default::default());
    h.schedule_charge_sync();
    h.pending_gpu = true;
    h.sync_charge_if_idle().unwrap();
    assert_eq!(n.get(), 0);
    h.pending_gpu = false;
    h.sync_charge_if_idle().unwrap();
    assert_eq!(h.current().unwrap().percent, Some(60));
    assert!(matches!(h.sys.0.borrow().log.last(), Some(Event::Tray(_))));
    let lease = h.next_lease().unwrap();
    h.attach(lease, WakeSequence(1), Target::Mini).unwrap();
    h.receive(&Wire::Hello.bytes(lease).unwrap()).unwrap();
    let mut client = Session::attach(
        &h.core()
            .unwrap()
            .attached(Target::Mini, WakeSequence(1))
            .unwrap(),
        lease,
        ROOT.generation,
    )
    .unwrap();
    // Defer LCD policy so this fake never launches a physical reader.
    h.power_stable_at = Some(std::time::Instant::now() + std::time::Duration::from_secs(60));
    h.display_power(Some(PowerEvent::Resume)).unwrap();
    h.sync_charge_if_idle().unwrap();
    assert_eq!(n.get(), 2);
    let Wire::Snapshot(observed) =
        Wire::parse(&h.sys.0.borrow().packet, lease, REPLY_LIMIT).unwrap()
    else {
        panic!()
    };
    assert_eq!(observed.percent, None);
    let mut forged = observed.clone();
    forged.brightness = if forged.brightness == 40 { 41 } else { 40 };
    assert!(!client.display_update(&forged));
    assert!(client.display_update(&observed));
    client
        .adopt(&Frame::new(lease, observed).encode().unwrap())
        .unwrap();
}

#[test]
fn q69_drop_does_not_settle_hardware() {
    use std::cell::Cell;
    struct Shutdown(Rc<Cell<usize>>);
    impl Backend for Shutdown {
        fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
            panic!("unexpected write")
        }
        fn charge_deadline(&self) -> Option<std::time::Instant> {
            Some(std::time::Instant::now())
        }
        fn cancel_charge_effect(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }
    for orderly in [false, true] {
        let calls = Rc::new(Cell::new(0));
        let s = SimHost::isolated(0, ROOT).unwrap().current().clone();
        let mut h = boot_core(Core::new(ROOT, s, Shutdown(calls.clone())).unwrap());
        if orderly {
            h.halt();
            h.halt();
        }
        drop(h);
        assert_eq!(calls.get(), usize::from(orderly));
    }
}
#[test]
fn q69_attached_effect_pushes_same_percent_only_once() {
    use openme_protocol::{ChargeObservation, ChargePhase, ChargeRoute, ChargeState, Signal};
    use std::time::{Duration, Instant};
    struct Poll;
    impl Backend for Poll {
        fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
            panic!("unexpected write")
        }
        fn charge_deadline(&self) -> Option<Instant> {
            Some(Instant::now() - Duration::from_secs(1))
        }
        fn poll_charge_effect(&mut self, _: Instant) -> Checked<Option<ChargeObservation>> {
            Ok(Some(ChargeObservation {
                percent: Some(80),
                state: ChargeState {
                    phase: ChargePhase::RolledBack,
                    override_owned: Signal::Off,
                    gate_active: Signal::Off,
                    reached: Signal::Off,
                    ..ChargeState::for_route(ChargeRoute::Confirmed)
                },
            }))
        }
    }
    let mut s = SimHost::isolated(0, ROOT).unwrap().current().clone();
    s.charge.phase = ChargePhase::Observing;
    s.charge.override_owned = Signal::On;
    let before = s.revision;
    let mut h = boot_core(Core::new(ROOT, s, Poll).unwrap());
    h.display = Some(Default::default());
    h.gpu = Some(Default::default());
    let lease = h.next_lease().unwrap();
    h.attach(lease, WakeSequence(1), Target::Mini).unwrap();
    h.receive(&Wire::Hello.bytes(lease).unwrap()).unwrap();
    let mut client = Session::attach(
        &h.core()
            .unwrap()
            .attached(Target::Mini, WakeSequence(1))
            .unwrap(),
        lease,
        ROOT.generation,
    )
    .unwrap();
    h.power_stable_at = Some(Instant::now() + Duration::from_secs(60));
    h.poll_display().unwrap();
    let Wire::Snapshot(next) = Wire::parse(&h.sys.0.borrow().packet, lease, REPLY_LIMIT).unwrap()
    else {
        panic!()
    };
    assert_eq!(next.revision.0, before.0 + 1);
    assert_eq!(next.charge.phase, ChargePhase::RolledBack);
    assert!(client.display_update(&next));
    let mut forged = next.clone();
    forged.low = !forged.low;
    assert!(!client.display_update(&forged));
    client
        .adopt(&Frame::new(lease, next.clone()).encode().unwrap())
        .unwrap();
    h.poll_display().unwrap();
    assert_eq!(h.current().unwrap().revision, next.revision);
}
#[test]
fn effect_timer_never_waits_in_a_command_and_stops_on_power_or_exit() {
    use std::{
        cell::Cell,
        time::{Duration, Instant},
    };
    struct Timer(Rc<Cell<Option<Instant>>>, Rc<Cell<usize>>);
    impl Backend for Timer {
        fn charge_deadline(&self) -> Option<Instant> {
            self.0.get()
        }
        fn cancel_charge_effect(&mut self) {
            self.0.set(None);
        }
        fn poll_charge_effect(
            &mut self,
            now: Instant,
        ) -> Checked<Option<openme_protocol::ChargeObservation>> {
            assert!(now >= self.0.take().unwrap());
            self.1.set(self.1.get() + 1);
            Ok(Some(openme_protocol::ChargeObservation {
                percent: Some(80),
                state: openme_protocol::ChargeState {
                    phase: openme_protocol::ChargePhase::Observed,
                    gate_active: openme_protocol::Signal::On,
                    ..openme_protocol::ChargeState::for_route(
                        openme_protocol::ChargeRoute::Confirmed,
                    )
                },
            }))
        }
        fn sync_charge(&mut self) -> Checked<Option<u8>> {
            Ok(Some(80))
        }
        fn execute(&mut self, req: Request, _: &mut Snapshot) -> Checked<Receipt> {
            assert!(matches!(req.command, Command::Battery(60)));
            assert!(self.0.get().is_some());
            Err("injected rejection")
        }
    }
    let deadline = Rc::new(Cell::new(None));
    let count = Rc::new(Cell::new(0));
    let s = SimHost::isolated(0, ROOT).unwrap().current().clone();
    let mut h = boot_core(Core::new(ROOT, s, Timer(deadline.clone(), count.clone())).unwrap());
    h.display = Some(Default::default());
    h.gpu = Some(Default::default());
    // No physical display worker in this fixture.
    h.reread_level = true;
    let future = Instant::now() + Duration::from_secs(2);
    deadline.set(Some(future));
    assert!(matches!(h.wait_ms(), Some(1..=2000)));
    h.poll_display().unwrap();
    assert_eq!(count.get(), 0);
    h.pending_gpu = true;
    deadline.set(Some(Instant::now()));
    h.poll_display().unwrap();
    assert_eq!(count.get(), 0);
    h.pending_gpu = false;
    assert_eq!(h.wait_ms(), Some(0));
    h.poll_display().unwrap();
    h.poll_display().unwrap();
    assert_eq!(count.get(), 1);
    deadline.set(Some(future));
    assert_eq!(
        h.current().unwrap().charge.phase,
        openme_protocol::ChargePhase::Observed
    );
    assert!(h.quick(Quick::Charge(60)).is_err());
    assert_eq!(deadline.get(), Some(future));
    for event in [PowerEvent::Sleep, PowerEvent::Resume] {
        h.power_stable_at = Some(Instant::now() + Duration::from_secs(60));
        deadline.set(Some(future));
        h.display_power(Some(event)).unwrap();
        assert!(deadline.get().is_none());
        if matches!(event, PowerEvent::Sleep) {
            for noise in [Some(PowerEvent::Plug), None] {
                h.display_power(noise).unwrap();
                h.poll_display().unwrap();
                assert!(h.sleeping && deadline.get().is_none() && count.get() == 1);
            }
        }
    }
    deadline.set(Some(future));
    h.halt();
    assert!(deadline.get().is_none());
    assert_eq!(count.get(), 1);
}

// Exercise the domain boundary after decoding, including inputs the wire
// validator would normally reject earlier. Every rejection retires one lease.
fn attached<B: Backend>(core: Core<B>) -> Runtime<B, Mock> {
    let mut h = boot_core(core);
    let lease = h.next_lease().unwrap();
    h.attach(lease, WakeSequence(1), Target::Full).unwrap();
    h.receive(&Wire::Hello.bytes(lease).unwrap()).unwrap();
    h
}
fn peer_reconnect<B: Backend>(mut h: Runtime<B, Mock>, frame: Wire, reason: &'static str) {
    let old = h.lease;
    h.panel(|rt| {
        let error = rt.dispatch(frame).err().expect("expected rejection");
        assert_eq!(error, DomainError::Peer(reason));
        Err(error.into())
    })
    .unwrap();
    assert!(h.idle() && !h.stopping() && h.drain.panel_settled());
    let fresh = h.next_lease().unwrap();
    assert!(fresh.generation > old.generation);
    h.attach(fresh, WakeSequence(2), Target::Full).unwrap();
    h.receive(&Wire::Hello.bytes(fresh).unwrap()).unwrap();
    assert!(matches!(h.phase, Phase::Panel));
}
fn page_request<B: Backend>(h: &Runtime<B, Mock>, kind: PageKind, part: u32) -> PageRequest {
    PageRequest {
        lease: h.lease,
        request_id: RequestId(1),
        page_generation: 1,
        base_revision: h.current().unwrap().revision,
        kind,
        part,
    }
}
fn command_request(command: Command, revision: Revision) -> Wire {
    Wire::Request(Request {
        command,
        request_id: RequestId(1),
        revision,
    })
}
fn sampling_plan(id: u64) -> Wire {
    Wire::SamplingPlan(SamplingPlan {
        id,
        previous: None,
        target: Target::Full,
        profile: 0,
        revision: Revision(1),
        fields: Demand(Demand::CPU_FAN),
    })
}
#[test]
fn peer_page_errors_only_end_the_current_lease() {
    for (kind, part, reason) in [
        (PageKind::Tuning, 1, "invalid page key"),
        (PageKind::Plugins, 2, "invalid plugin part"),
        (PageKind::Plugins, 1, "plugin continuation mismatch"),
        (PageKind::Diagnostics, 3, "report part"),
    ] {
        let h = attached(SimHost::isolated(0, ROOT).unwrap());
        let r = page_request(&h, kind, part);
        peer_reconnect(h, Wire::PageRequest(r), reason);
    }
    let h = attached(SimHost::isolated(0, ROOT).unwrap());
    let mut r = page_request(&h, PageKind::Tuning, 0);
    r.page_generation += 1;
    peer_reconnect(h, Wire::PageRequest(r), "obsolete page");

    let h = attached(Core::new(ROOT, initial(), MissingGpuResult).unwrap());
    let page = page_request(&h, PageKind::Update, 0);
    peer_reconnect(h, Wire::PageRequest(page), "no update service");

    let mut h = attached(SimHost::isolated(0, ROOT).unwrap());
    let trial = Command::BeginRefresh {
        display: h.current().unwrap().display.clone(),
        expected_hz: 165,
        target_hz: 60,
    };
    h.dispatch(command_request(trial, Revision(1))).unwrap();
    let page = page_request(&h, PageKind::Tuning, 0);
    peer_reconnect(h, Wire::PageRequest(page), "trial pending");
}

#[test]
fn peer_session_errors_only_end_the_current_lease() {
    let host = || attached(SimHost::isolated(0, ROOT).unwrap());
    peer_reconnect(host(), sampling_plan(0), "invalid sampling transition");
    peer_reconnect(host(), Wire::Hello, "invalid session transition");
    peer_reconnect(
        host(),
        command_request(Command::Mode(2), Revision(9)),
        "stale or inactive request",
    );
    let h = host();
    let invalid = release(&h, 2);
    peer_reconnect(h, Wire::ReleasePage(invalid), "release mismatch");
    let mut h = host();
    let r = release(&h, 1);
    h.dispatch(Wire::Drain(r)).unwrap();
    peer_reconnect(
        h,
        Wire::CommitExit(WakeSequence(2)),
        "expected matching exit commit",
    );
    let token = PluginLease {
        id: PluginId::Mint,
        epoch: 1,
        session: 2,
        page: 1,
    };
    peer_reconnect(
        host(),
        command_request(Command::Plugin(PluginEdit::ApplyTheme(token)), Revision(1)),
        "plugin lease expired",
    );
}

fn initial() -> Snapshot {
    SimHost::isolated(0, ROOT).unwrap().current().clone()
}

#[test]
fn r32_report_separates_key_request_and_export_power() {
    use diagnostics::{KeyDispatch, ResultCode, SupportReport};
    let mut h = boot();
    h.sys.0.borrow_mut().ac_online = Some(true);
    assert_eq!(h.press(0, 600), Press::Queued);
    let r = h.key(0, 601, [true; 3], || Some(true)).unwrap().unwrap();
    assert!(r.outcome.accepted());
    let mut s = h.current().unwrap().clone();
    s.hardware = HardwareControl::Active;
    for scope in [0, 1] {
        s.options.panel.scope = scope;
        for ac in [Some(false), Some(true), None] {
            let p = h.diagnostics.page_on_power(&s, 0, None, ac).unwrap();
            let bytes = SupportReport::jsonl(p, scope == 1).unwrap();
            let first = bytes.split(|v| *v == b'\n').next().unwrap();
            let row: serde_json::Value = serde_json::from_slice(first).unwrap();
            let summary = &row["summary"];
            assert_eq!(summary.get("ac_online"), Some(&json!(ac)));
            assert_eq!(summary["last_mode_request"]["target"], 2);
            assert_eq!(summary["last_mode_request"]["ac_online"], true);
            assert_eq!(summary["last_mode_key"]["dispatch"], "resident");
            assert_eq!(summary["last_mode_key"]["ac_online"], true);
        }
    }
    let page = h.diagnostics.page(&s, 0, None).unwrap();
    let PagePayload::Diagnostics { text, .. } = page else {
        panic!()
    };
    let mut report: SupportReport = serde_json::from_str(&text).unwrap();
    let request = report.summary.last_mode_request.unwrap();
    assert!(matches!(
        request.outcome,
        ResultCode::Applied | ResultCode::Confirmed
    ));
    report.summary.last_mode_request.as_mut().unwrap().target = 4;
    assert!(report.page().is_err());
    report.summary.last_mode_request = Some(request);
    report.summary.last_mode_key.as_mut().unwrap().dispatch = KeyDispatch::Busy;
    assert!(report.page().is_err());
    h.sleeping = true;
    assert_eq!(h.press(0, 1200), Press::Queued);
    assert!(h.key(0, 1201, [true; 3], || panic!()).unwrap().is_none());
    assert_eq!(
        h.diagnostics.probes.last_mode_key.unwrap().dispatch,
        KeyDispatch::Busy
    );
    s.hardware = HardwareControl::Released;
    let mut summary = diagnostics::Summary::capture(&"b".repeat(32), &s);
    h.diagnostics.probes.apply(&mut summary);
    assert!(summary.last_mode_key.is_none() && summary.last_mode_request.is_none());
}

#[test]
fn q65_live_report_uses_authenticated_single_page() {
    let mut host = boot();
    host.sys.0.borrow_mut().ac_online = Some(false);
    connect(&mut host, 1);
    let request = PageRequest {
        lease: host.lease,
        request_id: RequestId(1),
        page_generation: 1,
        base_revision: host.current().unwrap().revision,
        kind: PageKind::Diagnostics,
        part: 0,
    };
    let Wire::PageData(data) = exchange(&mut host, Wire::PageRequest(request)) else {
        panic!("missing diagnostic page")
    };
    data.check(host.lease, &request).unwrap();
    let bytes = diagnostics::SupportReport::jsonl(data.payload, false).unwrap();
    let rows: Vec<serde_json::Value> = std::str::from_utf8(&bytes)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["summary"]["isolated"], false);
    assert_eq!(rows[0]["summary"]["ac_online"], false);
    assert_eq!(rows[0]["summary"]["build"], "b".repeat(32));
    assert!(host.dispatch(Wire::PageRequest(request)).is_err());
    let next = PageRequest {
        part: 1,
        request_id: RequestId(2),
        ..request
    };
    assert_eq!(
        host.dispatch(Wire::PageRequest(next)).err(),
        Some(DomainError::Peer("report part"))
    );
}

#[test]
fn q65_standard_plan_bounds_and_no_private_snapshot_fields() {
    let mut s = initial();
    let host = boot();
    s.name = "private_draft".into();
    s.display = r"C:\Users\private_path\a.icc".into();
    let plan = s.power.plans[0].clone();
    for count in [0, 1, 5, 6, 64, 65] {
        s.power.plans = vec![plan.clone(); count];
        let page = host.diagnostics.page(&s, 0, None);
        if count == 65 {
            assert!(page.is_err());
            continue;
        }
        let raw = diagnostics::SupportReport::jsonl(page.unwrap(), false).unwrap();
        let text = String::from_utf8(raw).unwrap();
        assert!(text.contains(&format!("\"plans\":{count},")));
        assert!(
            !text.contains("private_")
                && !text.contains("\"debug\"")
                && !text.contains("\"audit\"")
        );
    }
}

#[test]
fn q65_basic_panel_and_malformed_reports() {
    use openme_protocol::diagnostics::{descriptor, SupportReport};
    let mut s = initial();
    s.declarative = true;
    // Native-only fields left in the source must not leak into a panel report.
    s.native_modes = true;
    assert_ne!(s.switching.writable, 0);
    s.hardware = openme_protocol::HardwareControl::Unavailable;
    s.charge = openme_protocol::ChargeState::for_route(openme_protocol::ChargeRoute::Unsupported);
    s.percent = None;
    s.power = PowerSnapshot::system(vec![], String::new(), false);
    let host = boot();
    let PagePayload::Diagnostics { text, .. } = host.diagnostics.page(&s, 0, None).unwrap() else {
        panic!()
    };
    let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["summary"]["version"], json!([0, 7, 7]));
    assert_eq!(value["summary"]["plans"], 0);
    assert_eq!(value["summary"]["native_modes"], false);
    assert_eq!(value["summary"]["gpu_switch_mask"], 0);
    assert!(value["summary"]["gpu_running"].is_null());
    assert!(value["summary"]["mode"].is_null());
    let submit = |v: &serde_json::Value| {
        SupportReport::jsonl(
            PagePayload::Diagnostics {
                text: v.to_string(),
                more: false,
            },
            false,
        )
    };
    assert!(submit(&value).is_ok());
    for (key, forged) in [
        ("version", json!([0, 7, 6])),
        ("native_modes", json!(true)),
        ("gpu_switch_mask", json!(1)),
    ] {
        let mut bad = value.clone();
        bad["summary"][key] = forged;
        assert!(submit(&bad).is_err());
    }
    for key in ["serial", "device_key", "raw", "path", "gate_active"] {
        let mut bad = value.clone();
        bad["summary"]["charge"][key] = serde_json::json!("On");
        assert!(submit(&bad).is_err());
    }
    for bad in [
        "A\nB",
        "A\0B",
        r"C:\Users\sample",
        "file/path",
        "Serial Number",
        "HOSTNAME",
        "a@b",
        "1234567890123456",
        &"X".repeat(97),
    ] {
        assert!(descriptor(bad).is_none());
        value["machine"]["board"] = json!(bad);
        assert!(submit(&value).is_err());
    }
    value["machine"]["board"] = json!("GM6IQ0C");
    assert!(submit(&value).is_ok());
    value["machine"]["device_key"] = json!("secret");
    assert!(submit(&value).is_err());
    assert!(SupportReport::jsonl(
        PagePayload::Diagnostics {
            text: text.clone(),
            more: true
        },
        false
    )
    .is_err());
    assert!(SupportReport::jsonl(PagePayload::Diagnostics { text, more: false }, true).is_err());
    assert!(SupportReport::jsonl(
        PagePayload::Diagnostics {
            text: " ".repeat(PAGE_BUDGET),
            more: false
        },
        false
    )
    .is_err());
}

#[test]
fn q65_full_report_filters_and_clears_debug_without_touching_audit() {
    use crate::diagnostics::Diagnostics;
    use openme_protocol::diagnostics::{Activity, ResultCode, SupportReport, HISTORY};
    crate::audit::tests::fixture(|root, _| {
        let mut audit = Audit::new(root);
        let mut s = initial();
        let p = PanelPrefs {
            scope: 1,
            log_level: 3,
            module: 2,
            ..Default::default()
        };
        s.options.panel = p;
        let mut d = Diagnostics::new(&"a".repeat(32), p);
        d.record(Op::Panel, Status::Fatal);
        d.record(Op::Mode, Status::Unknown);
        d.update(CommunityPhase::Checking);
        d.update(CommunityPhase::Checking);
        d.update(CommunityPhase::Failed);
        for i in 0..HISTORY + 4 {
            audit.record(
                if i % 2 == 0 { Op::Boot } else { Op::Mode },
                Status::Confirmed,
            );
        }
        let export = |s: &Snapshot, d: &Diagnostics| {
            let page = d.page(s, 0, Some(&audit)).unwrap();
            let bytes = SupportReport::jsonl(page, s.options.panel.scope == 1).unwrap();
            assert!(bytes.ends_with(b"\n"));
            String::from_utf8(bytes).unwrap()
        };
        let full = export(&s, &d);
        assert_eq!(full.matches("\"audit\":").count(), HISTORY);
        assert_eq!(full.matches("\"debug\":").count(), 2);
        s.options.panel.log_level = 1;
        d.configure(s.options.panel);
        assert_eq!(export(&s, &d).matches("\"debug\":").count(), 1);
        s.options.panel.module = 1;
        d.configure(s.options.panel);
        d.record(Op::Mode, Status::Unknown);
        d.record(Op::Panel, Status::Fatal);
        assert_eq!(export(&s, &d).matches("\"debug\":").count(), 1);
        s.options.panel.module = 3;
        s.options.panel.log_level = 2;
        d.configure(s.options.panel);
        d.record(Op::Mode, Status::Confirmed);
        d.record(Op::TuningRead, Status::Cached);
        assert_eq!(export(&s, &d).matches("\"debug\":").count(), 1);
        s.options.panel.module = 0;
        s.options.panel.log_level = 3;
        d.configure(s.options.panel);
        for _ in 0..100 {
            d.trace(Activity::Present, ResultCode::Confirmed);
        }
        assert_eq!(export(&s, &d).matches("\"debug\":").count(), HISTORY);
        s.options.panel.scope = 0;
        assert_eq!(export(&s, &d).lines().count(), 2);
        s.options.panel.scope = 1;
        s.options.panel.log_level = 0;
        d.configure(s.options.panel);
        d.record(Op::Mode, Status::Fatal);
        s.options.panel.log_level = 3;
        d.configure(s.options.panel);
        let cleared = export(&s, &d);
        assert!(!cleared.contains("\"debug\""));
        assert_eq!(cleared.matches("\"audit\":").count(), HISTORY);
        // The in-memory export does not flush the asynchronous disk writer.
        // Wait for this fixture's burst before the fixture reclaims its files.
        let _ = crate::audit::tests::quiet(&audit);
    });
}
#[test]
fn peer_command_errors_only_end_the_current_lease() {
    for (s, command, reason) in [
        (
            initial(),
            Command::Toggle(99),
            "unsupported command for current snapshot",
        ),
        (initial(), Command::Battery(77), "invalid payload"),
        (initial(), Command::Mode(3), "custom selection unavailable"),
        (
            {
                let mut s = initial().gpu_observation(None).unwrap();
                s.native_modes = false;
                s.custom_slot = false;
                s
            },
            Command::Mode(2),
            "performance mode unknown",
        ),
    ] {
        let r = command_request(command, s.revision);
        peer_reconnect(
            attached(Core::new(ROOT, s, MissingGpuResult).unwrap()),
            r,
            reason,
        );
    }
}

#[test]
fn reasons_are_diagnostics_not_dispositions() {
    for text in ["no update service", "trial pending", "different wording"] {
        assert_eq!(
            PanelError::from(DomainError::Peer(text)),
            PanelError::Peer(text)
        );
        assert_eq!(
            PanelError::from(DomainError::from(text)),
            PanelError::Fatal(text)
        );
    }
}

enum Fault {
    Backend,
    BadReceipt,
    BadPage,
}
impl Backend for Fault {
    fn update_view(&mut self) -> Checked<Option<UpdateView>> {
        if matches!(self, Self::BadPage) {
            return Ok(Some(UpdateView {
                scenario: Scenario::Offline,
                sources: Scenario::Offline.sources(),
                stage: Stage::Unavailable,
                percent: 255,
            }));
        }
        Err("no update service")
    }
    fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
        if matches!(self, Self::BadReceipt) {
            return Ok(Receipt {
                tuning: None,
                icc_catalog: None,
                request_id: RequestId(9),
                outcome: Outcome::Rejected,
                snapshot: None,
                trial: None,
                result_facts: None,
                message: None,
            });
        }
        Err("invalid payload")
    }
    fn authorize_display(&mut self) -> Checked<()> {
        Err("trial pending")
    }
    fn authorize_gpu_read(&mut self) -> Checked<()> {
        Err("GPU readback required")
    }
    fn board(&mut self, _: &Snapshot, _: Demand) -> Checked<BoardValues> {
        Err("invalid sampling transition")
    }
    fn display_trial(
        &mut self,
        _: &Request,
        _: &mut Snapshot,
        _: std::time::Instant,
    ) -> Option<Checked<Receipt>> {
        Some(Err("invalid page key"))
    }
}
fn fatal_frame(mut h: Runtime<Fault, Mock>, msg: Wire, reason: &'static str) {
    let bytes = msg.bytes(h.lease).unwrap();
    let result = h.panel(|rt| {
        let error = rt.receive(&bytes).unwrap_err();
        assert_eq!(error, PanelError::Fatal(reason));
        Err(error)
    });
    assert_eq!(result, Err(reason));
    assert!(!h.idle());
}
fn fault_host(s: Snapshot, fault: Fault) -> Runtime<Fault, Mock> {
    attached(Core::new(ROOT, s, fault).unwrap())
}
#[test]
fn backend_errors_with_peer_wording_remain_fatal() {
    let host = || fault_host(initial(), Fault::Backend);
    fatal_frame(host(), sampling_plan(1), "invalid sampling transition");
    fatal_frame(
        host(),
        command_request(Command::Mode(2), Revision(1)),
        "invalid payload",
    );
    fatal_frame(
        fault_host(initial(), Fault::BadReceipt),
        command_request(Command::Mode(2), Revision(1)),
        "invalid backend settlement",
    );
    let trial = Command::BeginRefresh {
        display: initial().display,
        expected_hz: 165,
        target_hz: 60,
    };
    fatal_frame(
        host(),
        command_request(trial, Revision(1)),
        "invalid page key",
    );
    for (fault, reason) in [
        (Fault::Backend, "no update service"),
        (Fault::BadPage, "wrong page shape"),
    ] {
        let h = fault_host(initial(), fault);
        let page = page_request(&h, PageKind::Update, 0);
        fatal_frame(h, Wire::PageRequest(page), reason);
    }
    for (cmd, reason) in [
        (Command::Brightness(45), "trial pending"),
        (Command::ReadGpu, "GPU readback required"),
    ] {
        let mut h = host();
        h.display = Some(Default::default());
        h.gpu = Some(Default::default());
        fatal_frame(h, command_request(cmd, Revision(1)), reason);
    }
}
#[test]
fn counters_admission_drain_and_revocation_are_fatal() {
    let request = || command_request(Command::Mode(2), Revision(1));
    let mut s = initial();
    s.revision = Revision(u64::MAX);
    let rev = s.revision;
    fatal_frame(
        fault_host(s, Fault::Backend),
        command_request(Command::Mode(2), rev),
        "revision exhausted",
    );
    let mut s = initial();
    s.switching.epoch = u64::MAX;
    fatal_frame(
        fault_host(s, Fault::Backend),
        command_request(Command::ReadGpu, Revision(1)),
        "GPU epoch exhausted",
    );
    let mut h = fault_host(initial(), Fault::Backend);
    h.core().unwrap().admission().stop();
    fatal_frame(h, request(), "admission closed or full");
    let mut h = fault_host(initial(), Fault::Backend);
    let gate = h.core().unwrap().admission();
    let _earlier = gate.reserve().unwrap();
    fatal_frame(h, request(), "ticket expired or out of order");
    let mut h = fault_host(initial(), Fault::Backend);
    h.drain.stop();
    fatal_frame(h, request(), "admission closed or full");
    let mut h = fault_host(initial(), Fault::Backend);
    h.core().unwrap().revoke().unwrap();
    fatal_frame(h, request(), "revoked session");
}
#[test]
fn rejected_and_busy_receipts_keep_the_same_lease() {
    let mut h = attached(SimHost::isolated(0, ROOT).unwrap());
    let lease = h.lease;
    h.gpu = Some(Default::default());
    h.display_power(Some(PowerEvent::Sleep)).unwrap();
    for (id, command, expected) in [
        (1, Command::SetIgpuUnlock(true), Outcome::Rejected),
        (2, Command::ReadGpu, Outcome::Busy),
        (3, Command::Brightness(45), Outcome::Busy),
    ] {
        let bytes = Wire::Request(Request {
            request_id: RequestId(id),
            revision: h.current().unwrap().revision,
            command,
        })
        .bytes(lease)
        .unwrap();
        h.panel(|rt| rt.receive(&bytes)).unwrap();
        assert!(
            matches!(Wire::parse(&h.sys.0.borrow().packet, lease, REPLY_LIMIT).unwrap(),
            Wire::Receipt(r) if r.outcome == expected && r.request_id == RequestId(id))
        );
        assert_eq!(h.lease, lease);
        assert!(matches!(h.phase, Phase::Panel));
    }
}

#[test]
fn command_preflight_keeps_non_allowlisted_faults_closed() {
    let mut s = initial();
    for (cmd, reason) in [
        (
            Command::Calibrate {
                preset: s.prefs.color.selected,
                index: usize::MAX,
                value: 0,
            },
            "bad color parameter",
        ),
        (
            Command::ResetColor(ColorId::PresetCustom),
            "no factory preset",
        ),
        (
            Command::ResetColor(ColorId::PresetInternet),
            "color preset changed",
        ),
        (
            Command::Manage {
                active: s.book.active.clone(),
                edit: TuneEdit::Select("absent".into()),
            },
            "invalid preset edit",
        ),
        (
            Command::Zone(ZoneId::Logo, ZoneEdit::Level(255)),
            "undeclared zone operation",
        ),
        (
            Command::Plugin(PluginEdit::Enable(PluginId::Unverified, true)),
            "unverified package",
        ),
    ] {
        assert_eq!(
            cmd.apply_request(&s).err(),
            Some(DomainError::Fatal(reason))
        );
        assert_eq!(cmd.apply(&s).err(), Some(reason));
    }
    s.fans = FanTopology::Single;
    let switched = s.select_gpu(2).apply_request(&s).unwrap();
    assert_eq!((switched.gpu, switched.fans), (2, FanTopology::Single));
    // The target bit alone is not a valid candidate capability grant.
    let mut partial = s.clone();
    partial.switching.writable = 1 << 2;
    assert_eq!(
        partial.select_gpu(2).apply_request(&partial).err(),
        Some(DomainError::Fatal("candidate GPU transition denied"))
    );
    s.book.turbo = None;
    assert_eq!(
        Command::ApplyTuning(Tuning::default())
            .apply_request(&s)
            .err(),
        Some(DomainError::Fatal("no verified tuning limits"))
    );
}
#[test]
fn drain_failures_remain_fatal_even_with_a_valid_peer() {
    let host = || attached(SimHost::isolated(0, ROOT).unwrap());
    let mut h = host();
    let other = Drain::default();
    assert_eq!(
        h.drain
            .accept(other.reserve().unwrap())
            .map_err(PanelError::from),
        Err(PanelError::Fatal("foreign ticket"))
    );
    assert_eq!(
        h.drain.settled().map_err(PanelError::from),
        Err(PanelError::Fatal("nothing accepted"))
    );
    let ret = release(&h, 1);
    assert_eq!(
        h.drain.returned(&ret.release).map_err(PanelError::from),
        Err(PanelError::Fatal("unsettled resources"))
    );
    h.drain
        .close_panel(Resources {
            sampling: None,
            trial: None,
            plugin: None,
            draft: None,
            tail: None,
        })
        .unwrap();
    assert_eq!(
        h.dispatch(Wire::ReleasePage(ret)).err(),
        Some(DomainError::Fatal("return pending"))
    );
}

#[test]
fn audit_failure_cannot_abort_settlement_and_sampling_is_silent() {
    use crate::audit::tests::{fixture, quiet};
    let startup = ["boot", "keyboard_fn_lock"];
    fixture(|root, path| {
        let mut h = boot();
        let audit = Audit::new(root);
        let lock = local_files::open(path, 0xc000_0000, true).unwrap();
        h.enable_audit(audit);
        let dropped = quiet(h.audit.as_ref().unwrap());
        assert_eq!(dropped, startup.len() as u64);
        let outcome = h.quick(Quick::Mode(1)).unwrap().outcome;
        assert!(outcome.accepted());
        assert_eq!(quiet(h.audit.as_ref().unwrap()), dropped + 1);
        h.abort();
        assert!(h.core.is_none());
        drop(lock);
    });

    fixture(|root, path| {
        let mut h = boot();
        h.enable_audit(Audit::new(root));
        assert_eq!(quiet(h.audit.as_ref().unwrap()), 0);
        let log = std::fs::read_to_string(path).unwrap();
        assert_eq!(log.lines().count(), startup.len());
        for (line, op) in log.lines().zip(startup) {
            let event: serde_json::Value = serde_json::from_str(line).unwrap();
            assert_eq!(event["op"], op);
            assert_eq!(event["outcome"], "ok");
        }
        connect(&mut h, 1);
        assert_eq!(quiet(h.audit.as_ref().unwrap()), 0);
        let before = std::fs::read(path).unwrap();
        let s = h.current().unwrap();
        let p = SamplingPlan {
            id: 1,
            previous: None,
            profile: s.profile,
            revision: s.revision,
            target: Target::Full,
            fields: Demand(Demand::BATTERY),
        };
        assert!(matches!(
            exchange(&mut h, Wire::SamplingPlan(p)),
            Wire::Board(_)
        ));
        assert_eq!(quiet(h.audit.as_ref().unwrap()), 0);
        assert_eq!(std::fs::read(path).unwrap(), before);
        h.panel(|_| Err(PanelError::Peer("private-failure-detail")))
            .unwrap();
        h.quick(Quick::Mode(1)).unwrap();
        assert_eq!(quiet(h.audit.as_ref().unwrap()), 0);
        h.abort();
        let text = std::fs::read_to_string(path).unwrap();
        assert!(!text.contains("private-failure-detail"));
        for op in ["boot", "attach", "disconnect", "mode", "shutdown"] {
            assert!(text.contains(&format!("\"op\":\"{op}\"")));
        }
    });
}

#[test]
fn runtime_deadlines_ignore_discarded_work_and_resume_queued_policy() {
    use std::time::Duration;
    let (mut h, calls, io) = power_host();
    let gpu = h.gpu.clone().unwrap();
    let lcd = h.display.clone().unwrap();
    assert!(lcd.borrow_mut().start(Some(50)));
    let end = lcd.borrow().deadline().unwrap();
    assert_eq!(h.wait_ms_at(end - Duration::from_millis(789)), Some(789));
    assert_eq!(h.wait_ms_at(end), Some(0));
    lcd.borrow_mut().invalidate();
    assert_eq!(h.wait_ms(), None);
    io.try_recv().unwrap()();
    h.poll_display().unwrap();
    assert!(lcd.borrow().busy());
    io.try_recv().unwrap()();
    h.poll_display().unwrap();
    assert_eq!(&*calls.borrow(), &["read"]);
    let tx = gpu.borrow_mut().pending_read();
    let end = gpu.borrow().deadline().unwrap();
    h.schedule_rates();
    h.schedule_charge_sync();
    assert_eq!(h.wait_ms_at(end - Duration::from_millis(333)), Some(333));
    assert_eq!(h.wait_ms_at(end), Some(0));
    gpu.borrow_mut().cancel();
    assert_eq!(h.wait_ms(), None);
    tx.send(()).unwrap();
    assert_eq!(
        openme_ipc::wait_until(&[gpu.borrow().signal().unwrap()], 5000).unwrap(),
        Some(0)
    );
    h.poll_display().unwrap();
    assert_eq!(&*calls.borrow(), &["read", "charge", "rates"]);
    assert_eq!(h.wait_ms(), None);
}

#[test]
fn last_cancelled_worker_allows_drain_before_another_wait() {
    let mut h = boot();
    let gpu = crate::platform::gpu::Shared::default();
    let tx = gpu.borrow_mut().pending_read();
    h.gpu = Some(gpu.clone());
    gpu.borrow_mut().cancel();
    h.shutdown().unwrap();
    assert!(!h.ready_to_finish());
    tx.send(()).unwrap();
    assert_eq!(
        openme_ipc::wait_until(&[gpu.borrow().signal().unwrap()], 5000).unwrap(),
        Some(0)
    );
    h.poll_display().unwrap();
    assert!(h.ready_to_finish());
}

#[test]
fn late_initial_read_without_panel_proof_schedules_one_immediate_retry() {
    let (mut h, calls, io) = power_host();
    let lcd = h.display.clone().unwrap();
    // The simulated channel cannot complete until we run its closure. Its
    // observation has no verified PanelState, as on a failed initial probe.
    assert_eq!(lcd.borrow_mut().initial().unwrap(), -1);
    let signal = lcd.borrow().signal().unwrap();
    assert_eq!(h.wait_ms(), None);
    io.try_recv().unwrap()();
    assert_eq!(openme_ipc::wait_until(&[signal], 0).unwrap(), Some(0));
    h.poll_display().unwrap();
    assert!(lcd.borrow().signal().is_none());
    assert_eq!(h.wait_ms(), Some(0));
    h.sleeping = true;
    assert_eq!(h.wait_ms(), None);
    h.sleeping = false;
    h.poll_display().unwrap();
    assert_eq!(h.wait_ms(), None);
    io.try_recv().unwrap()();
    h.poll_display().unwrap();
    assert_eq!(&*calls.borrow(), &["read", "read"]);
    assert_eq!(h.wait_ms(), None);
    assert!(!h.display_active() && io.try_recv().is_err());
}

#[test]
fn internal_deadlines_round_up_and_select_each_source() {
    use std::time::{Duration, Instant};
    let now = Instant::now();
    assert_eq!(earliest(now, None, [None; 5]), None);
    for i in 0..5 {
        let mut due = [Some(now + Duration::from_secs(7)); 5];
        due[i] = Some(now + Duration::from_micros(1234));
        assert_eq!(earliest(now, Some(5), due), Some(2));
        assert_eq!(earliest(now, Some(1), due), Some(1));
        assert_eq!(earliest(now + Duration::from_millis(2), None, due), Some(0));
    }
}

#[test]
fn clock_release_respects_dc_protection_and_preserves_normal_exit() {
    struct Owned(Rc<RefCell<Vec<&'static str>>>);
    impl Backend for Owned {
        fn owns_clocks(&self) -> bool {
            !self.0.borrow().contains(&"restore")
        }
        fn restore_clocks(&mut self, allow_wake: bool) -> Checked<()> {
            self.0
                .borrow_mut()
                .push(if allow_wake { "allow" } else { "restore" });
            Ok(())
        }
        fn unplug_protect(&mut self) -> Checked<bool> {
            self.0.borrow_mut().push("balance");
            Ok(true)
        }
        fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
            panic!("panel request")
        }
    }
    for (event, allow) in [
        (None, false),
        (Some(PowerEvent::Unplug), false),
        (Some(PowerEvent::Unplug), true),
        (Some(PowerEvent::Sleep), false),
    ] {
        let log = Rc::new(RefCell::new(Vec::new()));
        let initial = SimHost::isolated(0, ROOT).unwrap().current().clone();
        let mut s = Command::ApplyTuning(initial.book.saved)
            .apply(&initial)
            .unwrap();
        s.prefs.tuning.turbo = true;
        s.prefs.tuning.boost = false;
        s.prefs.tuning.values[6] = 1;
        s.options.battery_performance = allow;
        let mut h = boot_core(Core::new(ROOT, s, Owned(log.clone())).unwrap());
        if let Some(e) = event {
            h.display_power(Some(e)).unwrap();
            assert_eq!(h.core().unwrap().owns_clocks(), allow);
            if allow {
                assert_eq!(h.current().unwrap().mode, 3);
            }
            if matches!(e, PowerEvent::Sleep) {
                assert!(h.current().unwrap().custom.applied.is_none());
            }
        }
        h.close(true).unwrap();
        if event.is_none() || allow {
            assert!(log.borrow().is_empty());
        } else if matches!(event, Some(PowerEvent::Unplug)) {
            assert_eq!(*log.borrow(), ["balance", "restore"]);
        } else {
            assert_eq!(*log.borrow(), ["restore"]);
        }
    }
}

#[test]
fn clock_release_wake_is_scoped_to_explicit_custom_exit() {
    struct Owned(Rc<RefCell<Vec<bool>>>);
    impl Backend for Owned {
        fn owns_clocks(&self) -> bool {
            true
        }
        fn restore_clocks(&mut self, allowed: bool) -> Checked<()> {
            self.0.borrow_mut().push(allowed);
            Err("频偏恢复未确认")
        }
        fn execute(&mut self, r: Request, s: &mut Snapshot) -> Checked<Receipt> {
            *s = r.command.apply(s)?;
            Ok(Receipt {
                tuning: None,
                icc_catalog: None,
                request_id: r.request_id,
                outcome: Outcome::ReadbackConfirmed,
                snapshot: Some(s.clone()),
                trial: None,
                result_facts: None,
                message: None,
            })
        }
    }
    for (custom, cmd, allowed) in [
        (true, Command::PrepareCustomTurbo, false),
        (true, Command::Mode(2), true),
        (true, Command::Mode(1), true),
        (false, Command::Mode(2), false),
    ] {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut s = SimHost::isolated(0, ROOT).unwrap().current().clone();
        if custom {
            s = Command::ApplyTuning(s.book.saved).apply(&s).unwrap();
        }
        let revision = s.revision;
        let mut h = boot_core(Core::new(ROOT, s, Owned(log.clone())).unwrap());
        let Wire::Receipt(r) = h.dispatch(command_request(cmd, revision)).unwrap() else {
            panic!("mode")
        };
        assert_eq!(r.message.as_deref(), Some("频偏恢复未确认"));
        assert_eq!(*log.borrow(), [allowed]);
        h.abort();
        assert_eq!(*log.borrow(), [allowed, false]);
    }
}

#[test]
fn q50_wake_publishes_only_final_confirmed_pending_or_dc_snapshot() {
    struct Resident(Checked<usize>);
    impl Backend for Resident {
        fn wake_mode(&mut self, _: &Snapshot) -> Checked<usize> {
            self.0
        }
        fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
            panic!("borrowed request")
        }
    }
    for result in [Ok(3), Ok(1), Err("foreign offset")] {
        let initial = SimHost::isolated(0, ROOT).unwrap().current().clone();
        let mut s = Command::ApplyTuning(initial.book.saved)
            .apply(&initial)
            .unwrap();
        s.prefs.tuning.turbo = true;
        s.prefs.tuning.boost = false;
        s.prefs.tuning.values[6..8].copy_from_slice(&[1, 5]);
        s.book.saved = s.prefs.tuning;
        s.custom_targets.pl1 = Some(75);
        let mut core = Core::new(ROOT, s.clone(), Resident(result)).unwrap();
        let mut ui = Session::attach(
            &core.attached(Target::Full, WakeSequence(1)).unwrap(),
            ROOT,
            SessionGeneration(0),
        )
        .unwrap();
        let last = core.last_id();
        assert!(core.forget_clocks().unwrap());
        ui.adopt(&Frame::new(ROOT, core.current().clone()).encode().unwrap())
            .unwrap();
        assert_eq!(core.wake_mode(true).unwrap(), result.is_ok());
        let mut fake = core.current().clone();
        fake.options.restore_mode = !fake.options.restore_mode;
        assert!(ui.adopt(&Frame::new(ROOT, fake).encode().unwrap()).is_err());
        ui.adopt(&Frame::new(ROOT, core.current().clone()).encode().unwrap())
            .unwrap();
        assert_eq!(ui.snapshot().mode_pending, result.is_err());
        assert_eq!(ui.snapshot().custom.applied.is_some(), result == Ok(3));
        assert_eq!(ui.snapshot().mode, result.unwrap_or(3));
        assert_eq!(ui.snapshot().book.saved, s.book.saved);
        assert_eq!(core.last_id(), last);
    }
}

#[test]
fn q40_unplug_does_not_borrow_panel_ids_or_emit_receipts() {
    struct Dc;
    impl Backend for Dc {
        fn unplug_protect(&mut self) -> Checked<bool> {
            Ok(true)
        }
        fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
            panic!("not a panel request")
        }
    }
    for mode in 0..=2 {
        let mut s = SimHost::isolated(0, ROOT).unwrap().current().clone();
        s.mode = mode;
        let mut h = boot_core(Core::new(ROOT, s, Dc).unwrap());
        h.sys.0.borrow_mut().repairing = true;
        h.display_power(Some(PowerEvent::Unplug)).unwrap();
        assert_eq!(h.current().unwrap().mode, mode.min(1));
        h.close(true).unwrap();
    }
    for phase in [Phase::Panel, Phase::Idle, Phase::Draining] {
        let initial = SimHost::isolated(0, ROOT).unwrap().current().clone();
        let s = Command::ApplyTuning(initial.book.saved)
            .apply(&initial)
            .unwrap();
        assert_eq!(s.mode, 3);
        let mut h = attached(Core::new(ROOT, s.clone(), Dc).unwrap());
        let panel = phase == Phase::Panel;
        h.phase = phase;
        h.sys.0.borrow_mut().packet.clear();
        let id = h.core().unwrap().last_id();
        h.protect_unplug();
        let next = h.current().unwrap().clone();
        assert_eq!(next.mode, 1);
        assert_eq!(next.revision.0, s.revision.0 + 1);
        assert_eq!(h.core().unwrap().last_id(), id);
        assert!((h.phase == Phase::Panel) == panel);
        let bus = h.sys.0.borrow();
        assert!(bus
            .log
            .iter()
            .any(|e| matches!(e,Event::Tray(r) if *r==next.revision)));
        if panel {
            assert!(
                matches!(Wire::parse(&bus.packet,h.lease,1<<20),Ok(Wire::Snapshot(v)) if v.mode==1)
            );
        } else {
            assert!(bus.packet.is_empty());
        }
        drop(bus);
        h.protect_unplug();
        assert_eq!(h.current().unwrap(), &next);
    }
}

#[test]
fn q40_crossed_display_receipt_uses_only_protected_revision() {
    struct Display;
    impl Backend for Display {
        fn authorize_display(&mut self) -> Checked<()> {
            Ok(())
        }
        fn unplug_protect(&mut self) -> Checked<bool> {
            Ok(true)
        }
        fn execute(&mut self, r: Request, s: &mut Snapshot) -> Checked<Receipt> {
            assert_eq!(r.revision, s.revision);
            assert_eq!(s.mode, 1);
            *s = r.command.apply(s)?;
            Ok(Receipt {
                request_id: r.request_id,
                outcome: Outcome::ReadbackConfirmed,
                snapshot: Some(s.clone()),
                tuning: None,
                trial: None,
                icc_catalog: None,
                result_facts: None,
                message: None,
            })
        }
    }
    let mut s = SimHost::isolated(0, ROOT).unwrap().current().clone();
    s.mode = 3;
    assert!(s.valid() && s.custom.applied.is_none());
    let mut core = Core::new(ROOT, s, Display).unwrap();
    let mut ui = Session::attach(
        &core.attached(Target::Full, WakeSequence(1)).unwrap(),
        ROOT,
        SessionGeneration(0),
    )
    .unwrap();
    let req =
        Frame::<Request>::decode(&ui.request(Command::Brightness(61)).unwrap(), ROOT, 1 << 20)
            .unwrap()
            .payload;
    let pending = core.begin_display(ROOT, req).unwrap();
    assert!(core.unplug_protect().unwrap());
    let mut fake = core.current().clone();
    fake.low = !fake.low;
    assert!(ui.adopt(&Frame::new(ROOT, fake).encode().unwrap()).is_err());
    ui.adopt(&Frame::new(ROOT, core.current().clone()).encode().unwrap())
        .unwrap();
    let receipt = core.complete_display(pending).unwrap();
    ui.settle(&Frame::new(ROOT, receipt).encode().unwrap())
        .unwrap();
    assert_eq!(
        (ui.snapshot().mode, ui.snapshot().brightness, ui.last()),
        (1, 61, RequestId(1))
    );
}

#[test]
fn q70_candidate_rejects_isolated_example_catalogue() {
    let mut h = attached(SimHost::isolated(0, ROOT).unwrap());
    let request = page_request(&h, PageKind::Plugins, 0);
    let bytes = Wire::PageRequest(request).bytes(h.lease).unwrap();
    assert!(matches!(
        h.receive(&bytes),
        Err(PanelError::Peer("isolated plugin catalogue unavailable"))
    ));
}

#[test]
fn q70_native_theme_only_advances_revision_on_change() {
    use openme_model::plugin_package::{static_theme, ThemeColor};
    struct Plugins;
    impl Backend for Plugins {
        fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
            panic!("device access")
        }
        fn native_plugins(&mut self, op: NativePluginOp) -> NativePluginState {
            let active_theme = if matches!(op, NativePluginOp::SetEnabled { enabled: false, .. }) {
                None
            } else {
                Some(
                    static_theme(
                        "test",
                        &"A".repeat(64),
                        &["ui.theme".into()],
                        "",
                        "",
                        false,
                        &[ThemeColor {
                            surface: "mini".into(),
                            mode: "dark".into(),
                            token: "border".into(),
                            value: "999999".into(),
                        }],
                    )
                    .unwrap(),
                )
            };
            let items = active_theme
                .iter()
                .map(|t| openme_model::NativePluginInfo {
                    plugin_id: t.plugin_id.clone(),
                    name: "test".into(),
                    digest: t.digest.clone(),
                    version: "1.0".into(),
                    class: PluginPackageClass::StaticTheme,
                    enabled: true,
                    granted: true,
                    active: true,
                    description: None,
                    author: None,
                })
                .collect();
            NativePluginState::Info {
                revision: op.revision(),
                items,
                active_theme,
                rejected: 0,
                duplicates: 0,
            }
        }
    }
    for basic in [false, true] {
        let mut base = initial();
        if basic {
            base.declarative = true;
            base.hardware = openme_protocol::HardwareControl::Unavailable;
            base.mode = openme_model::MODE_UNKNOWN;
            base.mode_pending = true;
            base.brightness = -1;
            base.refresh = 0;
            base.power = PowerSnapshot::system(vec![], String::new(), false);
            base.toggle_caps = [false; 9];
            base.light = 0;
            base.rainbow = false;
            base.book.project_turbo(None, None);
            base = hardware_adapter::projection::project(&base, Default::default()).unwrap();
        }
        let mut h = attached(Core::new(ROOT, base, Plugins).unwrap());
        let lease = h.lease;
        let mut ui = Session::attach(
            &h.core()
                .unwrap()
                .attached(Target::Full, WakeSequence(1))
                .unwrap(),
            lease,
            ROOT.generation,
        )
        .unwrap();
        h.receive(&Wire::Open(OpenTarget::PluginsDir).bytes(lease).unwrap())
            .unwrap();
        assert_eq!(h.sys.0.borrow().opened, [OpenTarget::PluginsDir]);
        h.opening = None;
        let revision = ui.snapshot().revision;
        let inspect = Wire::NativePlugins(NativePluginOp::Inspect { revision })
            .bytes(lease)
            .unwrap();
        h.sys.0.borrow_mut().updating = true;
        h.receive(&inspect).unwrap();
        assert!(matches!(
            Wire::parse(&h.sys.0.borrow().packet, lease, REPLY_LIMIT).unwrap(),
            Wire::NativePluginsState(NativePluginState::Busy)
        ));
        h.sys.0.borrow_mut().updating = false;
        for step in 0..3 {
            let revision = ui.snapshot().revision;
            let op = if step == 2 {
                NativePluginOp::SetEnabled {
                    revision,
                    plugin_id: "test".into(),
                    digest: "A".repeat(64),
                    enabled: false,
                }
            } else {
                NativePluginOp::Refresh { revision }
            };
            h.sys.0.borrow_mut().capture = Some(vec![]);
            h.receive(&Wire::NativePlugins(op).bytes(lease).unwrap())
                .unwrap();
            let packets = h.sys.0.borrow_mut().capture.take().unwrap();
            assert_eq!(packets.len(), if step == 1 { 1 } else { 2 });
            if step != 1 {
                let Wire::Snapshot(next) = Wire::parse(&packets[0], lease, REPLY_LIMIT).unwrap()
                else {
                    panic!()
                };
                assert!(ui.display_update(&next));
                let mut forged = next.clone();
                forged.toggle_caps[0] = !forged.toggle_caps[0];
                assert!(!ui.display_update(&forged));
                let mut jumped = next.clone();
                jumped.revision.0 += 1;
                assert!(!ui.display_update(&jumped));
                ui.adopt(&Frame::new(lease, next).encode().unwrap())
                    .unwrap();
                assert_eq!(ui.snapshot().revision.0, revision.0 + 1);
            }
            let Wire::NativePluginsState(NativePluginState::Info {
                revision,
                active_theme,
                ..
            }) = Wire::parse(packets.last().unwrap(), lease, REPLY_LIMIT).unwrap()
            else {
                panic!()
            };
            assert_eq!(revision, ui.snapshot().revision);
            assert_eq!(active_theme, ui.snapshot().active_theme);
            if basic {
                assert!(!Command::Mode(2).panel_command());
            }
        }
    }
}

mod shutdown_faults {
    use super::*;
    use crate::platform::gpu;

    #[derive(Clone, Default)]
    struct Trace(Rc<RefCell<Vec<&'static str>>>);

    struct Probe {
        trace: Trace,
        gpu: gpu::Shared,
    }

    impl Backend for Probe {
        fn return_mode_key(&mut self) {
            self.trace.0.borrow_mut().push("return key");
        }
        fn authorize_gpu_read(&mut self) -> Checked<()> {
            Ok(())
        }
        fn execute(&mut self, request: Request, _: &mut Snapshot) -> Checked<Receipt> {
            assert_eq!(request.command, Command::ReadGpu);
            assert!(self.gpu.borrow().read_cancelled());
            self.trace.0.borrow_mut().push("cancel");
            Err("injected display settlement failure")
        }
        fn owns_clocks(&self) -> bool {
            true
        }
        fn restore_clocks(&mut self, allow_wake: bool) -> Checked<()> {
            assert!(!allow_wake);
            self.trace.0.borrow_mut().push("restore");
            Err("injected clock failure")
        }
        fn display_trial(
            &mut self,
            request: &Request,
            _: &mut Snapshot,
            _: std::time::Instant,
        ) -> Option<Checked<Receipt>> {
            // Use the simulated BeginRefresh, then fail the restore inside Core::revoke.
            if matches!(request.command, Command::BeginRefresh { .. }) {
                return None;
            }
            self.trace.0.borrow_mut().push("trial restore");
            Some(Err("injected trial failure"))
        }
        fn revoke_panel(&mut self, _: &mut Snapshot) {
            assert!(!self.gpu.borrow().busy());
            self.trace.0.borrow_mut().push("revoke");
        }
    }

    impl Drop for Probe {
        fn drop(&mut self) {
            self.trace.0.borrow_mut().push(if self.gpu.borrow().busy() {
                "drop before join"
            } else {
                "drop after join"
            });
        }
    }

    fn fixture() -> (Runtime<Probe, Mock>, Trace, gpu::Shared) {
        let gpu = gpu::Shared::default();
        let trace = Trace::default();
        let probe = Probe {
            trace: trace.clone(),
            gpu: gpu.clone(),
        };
        let mut h = boot_core(Core::new(ROOT, initial(), probe).unwrap());
        h.gpu = Some(gpu.clone());
        (h, trace, gpu)
    }

    fn pending(h: &mut Runtime<Probe, Mock>, trace: &Trace) {
        let lease = h.next_lease().unwrap();
        h.attach(lease, WakeSequence(1), Target::Full).unwrap();
        h.receive(&Wire::Hello.bytes(lease).unwrap()).unwrap();
        // attach rotates the initial lease. Only count revocations of the new one below.
        assert_eq!(std::mem::take(&mut *trace.0.borrow_mut()), ["revoke"]);
        let req = Request {
            request_id: RequestId(1),
            revision: h.current().unwrap().revision,
            command: Command::ReadGpu,
        };
        h.pending_write = Some(h.core().unwrap().begin_display(lease, req).unwrap());
        h.pending_gpu = true;
        h.pending_op = Some(Op::command(&Command::ReadGpu));
        h.drain.accept(h.drain.reserve().unwrap()).unwrap();
    }

    fn check_shutdown(path: &std::path::Path, bus: &RefCell<Bus>, outcome: &str) {
        let bus = bus.borrow();
        assert!(bus.repair_joined);
        assert_eq!(bus.log.last(), Some(&Event::Released));
        assert_eq!(bus.log.iter().filter(|e| **e == Event::Released).count(), 1);
        let log = std::fs::read_to_string(path).unwrap();
        let records = log
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|record| record["op"] == "shutdown")
            .collect::<Vec<_>>();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["outcome"], outcome);
        assert_eq!(records[0]["dropped"], 0);
    }

    enum Exit {
        Close,
        Abort,
        Drop,
    }

    fn worker_failure(exit: Exit, cancel_error: bool, join_error: bool) {
        crate::audit::tests::fixture(|root, path| {
            let (mut h, trace, gpu) = fixture();
            let bus = h.sys.0.clone();
            if cancel_error {
                pending(&mut h, &trace);
            }
            h.enable_audit(Audit::new(root));
            gpu.borrow_mut().simulate_worker(move || {
                if join_error {
                    std::panic::resume_unwind(Box::new(()));
                }
            });
            if !matches!(exit, Exit::Drop) {
                h.halt();
                assert_eq!(h.finish(), Err("drain pending"));
                assert!(!bus.borrow().repair_joined);
                if matches!(exit, Exit::Abort) {
                    h.abort();
                } else {
                    let first = if cancel_error {
                        "injected display settlement failure"
                    } else {
                        "hardware boundary panic"
                    };
                    assert_eq!(h.close(false), Err(first));
                }
                assert!(h.core.is_none() && h.phase == Phase::Closed);
                assert!(h.pending_write.is_none() && !h.pending_gpu && h.drain.panel_settled());
                assert!(!gpu.borrow().busy());
                assert_eq!(bus.borrow().log.last(), Some(&Event::Released));
            }
            drop(h);
            assert!(!gpu.borrow().busy());
            let mut expected = vec![];
            if cancel_error {
                expected.push("cancel");
            }
            expected.extend(["revoke", "drop after join"]);
            assert_eq!(*trace.0.borrow(), expected);
            check_shutdown(path, &bus, "fatal");
        });
    }

    #[test]
    fn h5_cancel_error_still_joins_and_revokes() {
        for exit in [Exit::Close, Exit::Abort, Exit::Drop] {
            worker_failure(exit, true, false);
        }
    }

    #[test]
    fn h5_gpu_join_error_still_revokes_without_clock_writes() {
        for exit in [Exit::Close, Exit::Abort, Exit::Drop] {
            worker_failure(exit, false, true);
        }
    }

    #[test]
    fn h5_cancel_error_precedes_worker_error() {
        worker_failure(Exit::Close, true, true);
    }

    #[test]
    fn h5_revoke_error_is_fatal_even_after_clock_failure() {
        for normal in [false, true] {
            crate::audit::tests::fixture(|root, path| {
                let (mut h, trace, _) = fixture();
                let bus = h.sys.0.clone();
                let s = h.current().unwrap();
                let request = Request {
                    command: Command::BeginRefresh {
                        display: s.display.clone(),
                        expected_hz: s.refresh,
                        target_hz: 60,
                    },
                    revision: s.revision,
                    request_id: RequestId(1),
                };
                let core = h.core().unwrap();
                let queued = core.enqueue(ROOT, request).unwrap();
                assert_eq!(core.execute(queued).unwrap().outcome, Outcome::TrialStarted);
                h.enable_audit(Audit::new(root));
                h.halt();
                let result = if normal { h.finish() } else { h.close(false) };
                assert_eq!(result, Err("injected trial failure"));
                assert!(h.core.is_none() && h.phase == Phase::Closed);
                drop(h);
                let mut expected = vec![];
                if !normal {
                    expected.push("restore");
                }
                expected.extend(["revoke", "trial restore"]);
                if normal {
                    expected.push("return key");
                }
                expected.push("drop after join");
                assert_eq!(*trace.0.borrow(), expected);
                check_shutdown(path, &bus, "fatal");
            });
        }
    }

    #[test]
    fn h5_clock_failure_is_unknown_and_normal_exit_preserves_offsets() {
        for normal in [false, true] {
            crate::audit::tests::fixture(|root, path| {
                let (mut h, trace, _) = fixture();
                let bus = h.sys.0.clone();
                h.enable_audit(Audit::new(root));
                h.halt();
                if normal {
                    h.finish().unwrap();
                } else {
                    h.close(false).unwrap();
                }
                drop(h);
                if normal {
                    assert_eq!(
                        *trace.0.borrow(),
                        ["revoke", "return key", "drop after join"]
                    );
                    check_shutdown(path, &bus, "ok");
                } else {
                    assert_eq!(*trace.0.borrow(), ["restore", "revoke", "drop after join"]);
                    check_shutdown(path, &bus, "unknown");
                }
            });
        }
    }
}

#[test]
fn q72_busy_precedes_handoff_and_released_power_never_replays() {
    let mut h = boot();
    let q = Quick::Hardware {
        active: false,
        expected: h.current().unwrap().revision,
    };
    for n in 0..6 {
        h.sys.0.borrow_mut().screen_pending = n == 0;
        h.charge_pending = n == 1;
        h.sys.0.borrow_mut().repairing = n == 2;
        h.sleeping = n == 3;
        h.wake_due = (n == 4).then(std::time::Instant::now);
        h.update = n == 5;
        assert!(h.control_blocked());
        assert_eq!(h.quick(q).unwrap().outcome, Outcome::Busy);
        assert!(!h.current().unwrap().released());
    }
    let mut released = boot();
    released.quick(q).unwrap();
    assert!(released.current().unwrap().released());
    for event in [
        Some(PowerEvent::Sleep),
        Some(PowerEvent::Resume),
        Some(PowerEvent::Unplug),
        Some(PowerEvent::Plug),
        None,
    ] {
        released.display_power(event).unwrap();
        released.schedule_charge_sync();
        released.schedule_rates();
        assert!(
            released.rates_due.is_none() && !released.charge_pending && released.wake_due.is_none()
        );
        assert!(!released.can_refresh());
        assert_eq!(released.press(0, 123), Press::Obsolete);
        assert!(released
            .key(0, 124, [true; 3], || Some(true))
            .unwrap()
            .is_none());
    }
    connect(&mut released, 1);
    assert!(released.current().unwrap().released());
}

#[test]
fn q72_real_pending_slots_and_uncertain_tuning_block_control() {
    let mut h = boot();
    let slot = crate::platform::lcd::Shared::default();
    let io = slot.borrow_mut().simulate_io();
    h.display = Some(slot.clone());
    assert!(!h.control_blocked());
    assert!(slot.borrow_mut().start(None));
    assert!(h.control_blocked());
    io.recv().unwrap()();
    slot.borrow_mut().poll().unwrap();
    assert!(slot.borrow().read_ready() && h.control_blocked());
    slot.borrow_mut().take(None);
    let gpu = crate::platform::gpu::Shared::default();
    h.gpu = Some(gpu.clone());
    let done = gpu.borrow_mut().pending_read();
    assert!(h.control_blocked());
    done.send(()).unwrap();
    gpu.borrow_mut().drain().unwrap();
    assert!(!h.control_blocked());
    h.core().unwrap().mark_tuning_uncertain();
    assert!(h.control_blocked());
}

#[test]
fn r27_default_report_has_exact_observations_and_rejects_forgery() {
    use openme_protocol::diagnostics::{CurveSource::*, FactoryReport, SupportReport};
    let host = boot();
    let mut s = initial();
    s.hardware = HardwareControl::Active;
    let PagePayload::Diagnostics { text, .. } = host.diagnostics.page(&s, 0, None).unwrap() else {
        panic!()
    };
    let mut report: SupportReport = serde_json::from_str(&text).unwrap();
    report.machine.ec_features = Some([26, 7, 161, 151]);
    report.summary.mode = Some(2);
    report.summary.mode_pending = false;
    report.machine.factory = Some(FactoryReport {
        limits: Some([35; 9]),
        limits_source: Live,
        limits_valid_mask: 7,
        limits_ordered_mask: 7,
        curves: [Some("af".repeat(96)), None, Some("01".repeat(96))],
        sources: [ObservedCache, Missing, Live],
        observed_mask: 5,
        complete: false,
    });
    let text =
        String::from_utf8(SupportReport::jsonl(report.page().unwrap(), false).unwrap()).unwrap();
    assert!(
        text.contains(&"af".repeat(96))
            && text.contains("observed_cache")
            && !text.contains("device_key")
    );
    let original = report.machine.factory.clone();
    let f = report.machine.factory.as_mut().unwrap();
    f.limits = Some([0, 0, 0, 30, 40, 50, 60, 70, 80]);
    assert!(report.page().is_err());
    report.machine.factory.as_mut().unwrap().limits_valid_mask = 6;
    assert!(report.page().is_err());
    report.machine.factory.as_mut().unwrap().limits_ordered_mask = 6;
    let text =
        String::from_utf8(SupportReport::jsonl(report.page().unwrap(), false).unwrap()).unwrap();
    assert!(text.contains("[0,0,0,30,40,50,60,70,80]"));
    report.machine.factory.as_mut().unwrap().mark_cached();
    assert!(report.page().is_ok());
    report.machine.factory = original.clone();
    for bad in [
        "1".repeat(191),
        "A".repeat(192),
        "z".repeat(192),
        "0".repeat(192),
    ] {
        report.machine.factory.as_mut().unwrap().curves[0] = Some(bad);
        assert!(report.page().is_err());
    }
    report.machine.factory = original.clone();
    report.machine.factory.as_mut().unwrap().sources[1] = Live;
    assert!(report.page().is_err());
    report.machine.factory = original;
    report.summary.control = HardwareControl::Released;
    assert!(report.page().is_err());
    report.summary.control = HardwareControl::Active;
    report.summary.basic_panel = true;
    assert!(report.page().is_err());
}

#[test]
fn r28_jiguang_export_retains_channel_evidence_in_both_scopes() {
    use openme_protocol::diagnostics::*;
    crate::audit::tests::fixture(|root, _| {
        let mut audit = Audit::new(root);
        let mut s = initial();
        s.hardware = HardwareControl::Active;
        s.mode = openme_model::MODE_UNKNOWN;
        s.mode_pending = true;
        s.native_modes = true;
        s.fans = openme_protocol::FanTopology::Dual;
        s.toggle_caps[6] = false;
        s.book.project_turbo(None, None);
        let raw = [0, 16, 16, 0, 0, 0, 64, 0, 0, 8, 128];
        audit.machine.ec_features = Some([26, 7, 161, 180]);
        audit.machine.startup_mode_gap = Some(ModeGap::ConflictingFlags);
        audit.machine.startup_flags = Some(ModeFlags::from(raw));
        audit.machine.startup_charge = Some(ChargeCheck::ManualOnly);
        audit.unrecognized.replace(Some(UnrecognizedMode::capture(
            ModeOrigin::Startup,
            raw,
            Some(raw),
            Some(&[9; 96]),
        )));
        // Synthetic unknown lower/selector: never substitute these for the missing report bytes.
        let mut trace = NativeReport {
            ec_cpu_043e: Some(EcCpuTrace {
                first: EcCpuSample::Invalid(255),
                second: Some(EcCpuSample::ReadFailed),
            }),
            last_mode_check: Some(ModeCheck {
                target: 2,
                before: Some(raw),
                ec_power: Some(0),
                gate: ModeGateReason::Entered,
            }),
            startup_charge: ChargeBytes::from_read(Some([0, 8]), Some(55)),
            startup_admission: Some(ChargeAdmission::ManualUnrecognized),
            startup_mode: Some(raw),
            support6: Some(8),
            nvram_bytes: Some(180),
            ..Default::default()
        };
        assert!(s.valid());
        trace.startup_gate = Some(GateBytes {
            slot: Some(255),
            gate: Some(0),
            storage: None,
            power: Some(1),
        });
        audit.turbo.replace(Some(TurboReport {
            probe_status: TurboProbe::Invalid,
            probe_detail: Some(ProbeDetail::Signature),
            probe_low_byte: None,
            ec_1832: None,
            active: None,
            variant_changed: false,
        }));
        trace.battery.after_7s = Some(BatteryEffect {
            elapsed_ms: 7025,
            before_release: None,
            reason: EffectReason::NoSignal,
            target: 80,
            holds_slot: false,
            storage_verified: true,
            raw: ChargeBytes::from_read(Some([80, 17]), Some(75)),
            gate: Some(0),
            slot: Some(255),
            storage: Some(80),
            power: Some(1),
            phase: openme_protocol::ChargePhase::Failed,
            ownership_saved: None,
        });
        let effect = trace.battery.after_7s.unwrap();
        let sample = BatterySample {
            explicit: true,
            before: trace.startup_charge,
            recheck: Some(trace.startup_charge),
            recheck_support6: Some(8),
            after: effect.raw,
            target: Some(80),
            threshold_readback: Some(80),
            admission: ChargeAdmission::ManualUnrecognized,
            result: ChargeOutcome::Verified,
            issue: None,
            preference_saved: Some(true),
            support6: Some(8),
            gate: Some(0),
            slot: Some(255),
            storage: Some(80),
            power: Some(1),
            lower_sent: Some(true),
            restored: false,
            owned: false,
            mailbox: Some(MailboxOutcome::Verified),
            mailbox_step: Some(MailboxStep::ReadLimit),
            mailbox_detail: Some(ProbeDetail::ReturnValue),
            gate_result: Some(GateOutcome::Unowned),
        };
        trace.battery.read = Some(BatterySample {
            explicit: false,
            result: ChargeOutcome::ReadOnly,
            target: None,
            recheck: None,
            recheck_support6: None,
            preference_saved: None,
            threshold_readback: None,
            after: trace.startup_charge,
            lower_sent: None,
            mailbox: None,
            mailbox_step: None,
            mailbox_detail: None,
            gate_result: None,
            ..sample
        });
        for attempt in 0..5 {
            trace.battery.begin(BatterySample {
                power: Some(attempt),
                ..sample
            });
            assert!(trace.battery.after_7s.is_none() && trace.battery.after_2s.is_none());
            trace.battery.after_2s = Some(BatteryEffect {
                elapsed_ms: 2010,
                reason: EffectReason::Waiting,
                phase: openme_protocol::ChargePhase::Observing,
                ..effect
            });
            if attempt == 3 {
                trace.battery.write.as_mut().unwrap().mailbox = None;
                trace.battery.write.as_mut().unwrap().mailbox_step = None;
                trace.battery.write.as_mut().unwrap().mailbox_detail = None;
                trace.battery.write.as_mut().unwrap().gate_result = Some(GateOutcome::Owned);
                trace.battery.after_2s = None;
                trace.battery.closing = Some(BatteryEffect {
                    elapsed_ms: 625,
                    holds_slot: true,
                    storage_verified: false,
                    before_release: Some(BeforeRelease {
                        raw: effect.raw,
                        gate: 2,
                        slot: 4,
                    }),
                    reason: EffectReason::InactiveReleased,
                    phase: openme_protocol::ChargePhase::RolledBack,
                    ..effect
                });
            } else {
                trace.battery.after_7s = Some(effect);
            }
        }
        // Synthetic history captured before a reset. It must survive a full
        // event buffer without granting write access or filling factory slots.
        for (n, mode) in [
            [1, 160, 0, 131, 0, 0, 64, 0, 0, 8, 128],
            [1, 0, 0, 131, 0, 0, 64, 0, 0, 8, 128],
            [1, 16, 16, 129, 0, 0, 64, 0, 0, 8, 128],
        ]
        .into_iter()
        .enumerate()
        {
            hardware_adapter::board::FactoryImage {
                mode: hardware_adapter::board::ModeEvidence(mode),
                limits: [45, 45, 145, 75, 85, 145, 145, 155, 145],
                table: [n as u8 + 1; 96],
            }
            .report_sample(&mut trace, n == 2, false);
        }
        trace.tuning = TuningTrace {
            passes: [Some(TuningPass {
                custom: Some([120, 145, 175, 137]),
                factory: Some([45, 45, 145, 75, 85, 145, 145, 155, 145]),
                turbo_tcc: Some(10),
                gpu_ec: Some([7, 40, 255, 15]),
                fan_shape: Some(true),
            }); 2],
            range_source: Some(RangeSource::NvmlDerived),
            custom_pl: Some([120, 145, 175]),
            custom_tcc: Some(137),
            turbo_tcc: Some(10),
            gpu_ec: Some([7, 40, 255, 15]),
            generation: Some(50),
            fresh: true,
            nvml_range: Some(openme_model::baseline::GpuRange {
                floor: 55,
                base_max: 115,
                boost_max: 25,
                configurable_base: true,
                base: Some(95),
                boost: Some(15),
            }),
            mode: Some(raw),
            power: Some(1),
            latch: Some(4),
            isolated: Some(8),
            shape_valid: Some(true),
            recovery_source: RecoverySource::PersistedFactory,
            recovery_pinned: true,
            last_apply: ApplyResult::CoolingConfirmed,
            last_rejection: None,
            refusal_cooling: None,
            prior_clocks_restored: None,
            clock_failure: None,
            failed_stage: Some(openme_protocol::TuningStage::Gpu),
        };
        let observation = GpuObservation {
            support_high: true,
            state_high: true,
            acpi_valid: true,
            unexpected_display_count: 2,
            route_evidence: RouteEvidence::AcpiAndTopology,
            cold: Eligibility::Eligible,
            hot: Eligibility::Eligible,
            reason: GpuProbeReason::Confirmed,
            firmware_error: None,
            variable: FirmwareVariable::UniWill,
            topology_reason: TopologyReason::Ok,
            cpu_class: Some(CpuClass::Intel),
            bytes: Some(180),
            ap67: Some(1),
            mode98: Some(2),
            support: Some(85),
            state: Some(170),
            stable: true,
            native_dual: true,
            source: PanelSource::Nvidia,
            nvidia: Some(true),
            other: Some(false),
            d_before: Some(3),
            d_after: Some(0),
            selected: Some(2),
            running: Some(2),
            writable: 6,
        };
        trace.startup_gpu = Some(observation);
        trace.last_gpu = Some(GpuObservation {
            unexpected_display_count: 3,
            ..observation
        });
        trace.capabilities.gpu_power = Eligibility::EcImage;
        assert!(audit.factory.borrow().is_none());
        audit.factory.replace(Some(FactoryReport {
            limits: Some([45, 45, 145, 75, 85, 145, 145, 155, 145]),
            limits_valid_mask: 7,
            limits_ordered_mask: 3,
            limits_source: CurveSource::ObservedCache,
            observed_mask: 7,
            complete: true,
            curves: std::array::from_fn(|i| FactoryReport::encode_curve(&[i as u8 + 4; 96])),
            sources: [CurveSource::ObservedCache; 3],
        }));
        audit.native.replace(trace);
        audit.previous_exit = Some(ExitTrace {
            kind: ExitKind::EndSession,
            sleep_office_enabled: Some(true),
            last_sleep_office_attempted: Some(true),
            last_sleep_office_confirmed: Some(false),
            ap_owned_before: Some(true),
            return_key_called: true,
            shutdown_recorded: true,
        });
        for _ in 0..HISTORY {
            audit.record(Op::Mode, Status::Confirmed);
        }
        for scope in [0, 1] {
            s.options.panel.scope = scope;
            s.options.panel.log_level = 3;
            s.options.panel.module = 0;
            let mut diag = crate::diagnostics::Diagnostics::new(&"a".repeat(32), s.options.panel);
            diag.mode_key_worker = Some(true);
            diag.mode_key_events = 3;
            for _ in 0..HISTORY {
                diag.trace(Activity::Present, ResultCode::Confirmed);
            }
            let page = diag.page(&s, 0, Some(&audit)).unwrap();
            let bytes = SupportReport::jsonl(page, scope == 1).unwrap();
            let output = String::from_utf8(bytes).unwrap();
            assert!(output.contains("\"mode_key_worker\":true"));
            assert!(output.contains("\"mode_key_events\":3"));
            assert_eq!(output.contains("\"previous_exit\""), scope == 1);
            assert!(output.len() < 48 * 1024 && !output.contains("PNP0C14"));
            let row: serde_json::Value =
                serde_json::from_str(output.lines().nth(1).unwrap()).unwrap();
            let m = &row["machine"];
            assert_eq!(m["native"]["last_mode_check"]["ec_power"], 0);
            assert_eq!(m["native"]["last_mode_check"]["before"], json!(raw));
            assert_eq!(m["native"]["ap_exist_owned"], false);
            assert_eq!(
                m["native"]["startup_charge"],
                json!({"upper_raw":0,"lower":55,"mode":8})
            );
            assert_eq!(m["native"]["tuning"]["gpu_ec"], json!([7, 40, 255, 15]));
            assert_eq!(
                m["native"]["tuning"]["passes"][1]["gpu_ec"],
                json!([7, 40, 255, 15])
            );
            assert_eq!(m["native"]["tuning"]["range_source"], json!("nvml_derived"));
            assert_eq!(m["native"]["tuning"]["nvml_range"]["floor"], json!(55));
            assert!(m["native"]["tuning"].get("last_rejection").is_none());
            let original = audit.native.borrow().tuning;
            audit.native.borrow_mut().tuning.last_rejection = Some(TuningRejection::GpuRoute);
            assert!(diag.page(&s, 0, Some(&audit)).is_err());
            {
                let mut native = audit.native.borrow_mut();
                native.tuning.last_apply = ApplyResult::Rejected;
                native.tuning.failed_stage = None;
            }
            let rejected = diag.page(&s, 0, Some(&audit)).unwrap();
            let bytes = SupportReport::jsonl(rejected, scope == 1).unwrap();
            assert!(bytes.len() < 48 * 1024);
            let row: serde_json::Value =
                serde_json::from_slice(bytes.split(|b| *b == b'\n').nth(1).unwrap()).unwrap();
            assert_eq!(
                row["machine"]["native"]["tuning"]["last_rejection"],
                "gpu_route"
            );
            audit.native.borrow_mut().tuning = original;
            assert_eq!(m["native"]["capabilities"]["gpu_power"], json!("ec_image"));
            let _: Machine = serde_json::from_value(m.clone()).unwrap();
            let battery = &m["native"]["battery"];
            assert_eq!(
                m["native"]["startup_admission"],
                json!("manual_unrecognized")
            );
            assert_eq!(battery["write"]["recheck"]["lower"], json!(55));
            assert_eq!(battery["write"]["preference_saved"], json!(true));
            assert_eq!(battery["write"]["power"], json!(4));
            assert_eq!(battery["write"]["mailbox_step"], "read_limit");
            assert_eq!(battery["write"]["mailbox_detail"], "return_value");
            assert_eq!(m["startup_charge"], json!("manual_only"));
            assert_eq!(battery["previous"][0]["write"]["power"], json!(3));
            let closing = &battery["previous"][0]["closing"];
            assert_eq!(closing["elapsed_ms"], json!(625));
            assert_eq!(closing["before_release"]["slot"], json!(4));
            assert_eq!(closing["slot"], json!(255));
            assert!(battery["previous"][0]["after_7s"].is_null());
            assert_eq!(battery["after_7s"]["elapsed_ms"], json!(7025));
            assert_eq!(battery["previous"][2]["write"]["power"], json!(1));
            assert_eq!(
                battery["previous"][2]["after_2s"]["reason"],
                json!("waiting")
            );
            assert_eq!(
                battery["previous"][2]["after_7s"]["reason"],
                json!("no_signal")
            );
            assert_eq!(m["native"]["battery"]["after_7s"]["storage"], json!(80));
            assert_eq!(m["native"]["startup_gate"]["slot"], json!(255));
            assert!(m["native"]["startup_gate"]["storage"].is_null());
            assert_eq!(
                m["native"]["battery"]["after_7s"]["reason"],
                json!("no_signal")
            );
            assert_eq!(m["turbo_submode"]["probe_detail"], json!("signature"));
            assert_eq!(m["native"]["sampling"]["native_cpu"], json!("not_sampled"));
            assert_eq!(
                m["native"]["ec_cpu_043e"],
                json!({"first":{"invalid":255},"second":"read_failed"})
            );
            assert_eq!(m["unrecognized_mode"]["table_status"], json!("captured"));
            assert_eq!(m["native"]["presets"][2]["variant_isolated"], json!(true));
            for n in 0..3 {
                assert_eq!(
                    m["native"]["presets"][n]["table_hex"]
                        .as_str()
                        .unwrap()
                        .len(),
                    192
                );
            }
            assert_eq!(m["factory"]["limits_valid_mask"], json!(7));
            assert_eq!(m["factory"]["limits_ordered_mask"], json!(3));
            assert_eq!(
                m["native"]["startup_gpu"]["unexpected_display_count"],
                json!(2)
            );
            assert_eq!(
                m["native"]["last_gpu"]["unexpected_display_count"],
                json!(3)
            );
            assert!(
                output.len() < 48 * 1024,
                "scope={scope} bytes={}",
                output.len()
            );
            assert_eq!(output.matches("\"debug\":").count(), scope * HISTORY);
            assert!(!output.contains("device_key"));
            let mut invalid = audit.native.borrow().clone();
            invalid.battery.previous[1]
                .as_mut()
                .unwrap()
                .after_7s
                .as_mut()
                .unwrap()
                .target = 60;
            let good = audit.native.replace(invalid);
            assert!(diag.page(&s, 0, Some(&audit)).is_err());
            audit.native.replace(good);
            let original = audit.native.borrow().last_mode_check.unwrap();
            let set_check = |check| audit.native.borrow_mut().last_mode_check = Some(check);
            set_check(ModeCheck {
                target: 3,
                ..original
            });
            assert!(diag.page(&s, 0, Some(&audit)).is_err());
            set_check(ModeCheck {
                gate: ModeGateReason::Supply,
                before: None,
                ..original
            });
            assert!(diag.page(&s, 0, Some(&audit)).is_err());
            set_check(original);
            let mut malformed = m.clone();
            malformed["native"]["serial"] = json!("private");
            assert!(serde_json::from_value::<Machine>(malformed).is_err());
        }
    });
}

#[test]
fn r27_conflict_snapshot_is_read_only_bounded_and_separate() {
    use openme_protocol::diagnostics::{
        ModeFlags, ModeGap, ModeOrigin::*, ModeStability::*, SupportReport, UnrecognizedMode,
    };
    crate::audit::tests::fixture(|root, _| {
        let mut audit = Audit::new(root);
        let mut s = initial();
        s.hardware = HardwareControl::Active;
        s.mode = openme_model::MODE_UNKNOWN;
        s.mode_pending = true;
        let raw = [129, 16, 16, 131, 0, 1, 64, 0, 4, 0, 0];
        audit.machine.ec_features = Some([26, 7, 161, 151]);
        let table = std::array::from_fn(|i| i as u8);
        use openme_protocol::diagnostics::{CurveSource, FactoryReport};
        audit.factory.replace(Some(FactoryReport {
            limits: Some([0, 0, 0, 0, 0, 0, 60, 70, 90]),
            limits_valid_mask: 4,
            limits_ordered_mask: 4,
            limits_source: CurveSource::Live,
            curves: Default::default(),
            sources: [CurveSource::Missing; 3],
            observed_mask: 0,
            complete: false,
        }));
        for origin in [Startup, Reacquire] {
            audit.machine.startup_mode_gap =
                (origin == Startup).then_some(ModeGap::ConflictingFlags);
            audit.machine.startup_flags = (origin == Startup).then_some(ModeFlags::from(raw));
            let good = UnrecognizedMode::capture(origin, raw, Some(raw), Some(&table));
            audit.unrecognized.replace(Some(good.clone()));
            for scope in [0, 1] {
                s.options.panel.scope = scope;
                let diag = crate::diagnostics::Diagnostics::new(&"a".repeat(32), s.options.panel);
                let page = diag.page(&s, 0, Some(&audit)).unwrap();
                let PagePayload::Diagnostics { text, .. } = &page else {
                    panic!()
                };
                assert!(text.len() <= 48 * 1024);
                let mut r: SupportReport = serde_json::from_str(text).unwrap();
                assert_eq!(r.machine.unrecognized_mode.as_ref(), Some(&good));
                let factory = r.machine.factory.as_ref().unwrap();
                assert_eq!(factory.limits, Some([0, 0, 0, 0, 0, 0, 60, 70, 90]));
                assert_eq!(factory.limits_valid_mask, 4);
                assert_eq!(factory.observed_mask, 0);
                assert_eq!(factory.curves, [None, None, None]);
                r.machine.factory = None;
                let bytes = SupportReport::jsonl(page, scope == 1).unwrap();
                assert!(bytes.len() <= 48 * 1024);
                let output = String::from_utf8(bytes).unwrap();
                assert!(!output.contains("device_key"));
                let machine: serde_json::Value =
                    serde_json::from_str(output.lines().nth(1).unwrap()).unwrap();
                let evidence = &machine["machine"]["unrecognized_mode"];
                assert_eq!(
                    evidence["addresses"],
                    json!([1857, 1873, 1963, 1927, 1895, 1115, 1798, 1989, 1990, 1830, 1831])
                );
                assert_eq!(evidence["registers"], json!(raw));
                assert_eq!(
                    evidence["table_hex"],
                    json!(table.iter().map(|x| format!("{x:02x}")).collect::<String>())
                );
                for bad in [
                    "0".repeat(192),
                    "f".repeat(192),
                    "1".repeat(191),
                    "aa".repeat(97),
                    "A".repeat(192),
                    "g".repeat(192),
                ] {
                    r.machine.unrecognized_mode.as_mut().unwrap().table_hex = Some(bad);
                    assert!(r.page().is_err());
                    let forged = PagePayload::Diagnostics {
                        text: serde_json::to_string(&r).unwrap(),
                        more: false,
                    };
                    assert!(SupportReport::jsonl(forged, scope == 1).is_err());
                }
                for (repeat, label) in [(None, Single), (Some([1; 11]), Unstable)] {
                    let weak = UnrecognizedMode::capture(origin, raw, repeat, Some(&table));
                    assert_eq!(weak.stability, label);
                    assert_eq!(weak.table_hex, None);
                    r.machine.unrecognized_mode = Some(weak);
                    assert_eq!(r.page().is_ok(), origin == Startup);
                    r.machine.unrecognized_mode.as_mut().unwrap().table_hex =
                        good.table_hex.clone();
                    assert!(r.page().is_err());
                }
                r.machine.unrecognized_mode = Some(good.clone());
                r.machine
                    .unrecognized_mode
                    .as_mut()
                    .unwrap()
                    .addresses
                    .swap(0, 1);
                assert!(r.page().is_err());
                r.machine.unrecognized_mode = Some(good.clone());
                if origin == Startup {
                    r.machine.unrecognized_mode.as_mut().unwrap().registers[5] = 0;
                } else {
                    r.machine.unrecognized_mode.as_mut().unwrap().origin = Startup;
                }
                assert!(r.page().is_err());
                r.machine.unrecognized_mode = Some(good.clone());
                r.summary.control = HardwareControl::Released;
                assert!(r.page().is_err());
                r.summary.control = HardwareControl::Active;
                r.summary.basic_panel = true;
                assert!(r.page().is_err());
                let mut released = s.clone();
                released.hardware = HardwareControl::Released;
                let PagePayload::Diagnostics { text, .. } =
                    diag.page(&released, 0, Some(&audit)).unwrap()
                else {
                    panic!()
                };
                assert!(!text.contains("unrecognized_mode"));
            }
        }
    });
}

#[test]
fn r31_shared_discrete_route_retains_live_sensors_with_unknown_mode() {
    use openme_protocol::{Demand, FanTopology, GpuStatus, GpuSwitch};
    let mut s = initial();
    s.hardware = HardwareControl::Active;
    s.fans = FanTopology::Dual;
    s.mode = openme_model::MODE_UNKNOWN;
    s.mode_pending = true;
    s.toggle_caps[6] = false;
    s.prefs.running_gpu = 2;
    s.switching = GpuSwitch {
        epoch: 1,
        status: GpuStatus::Ready,
        writable: 7,
        paths: GpuSwitch::HYBRID,
        ..Default::default()
    };
    for selected in [1, 2] {
        s.gpu = selected;
        assert!(s.valid());
        for target in [Target::Mini, Target::Full] {
            let plan = s.permission(target, Demand(Demand::ALL), 1);
            assert!(plan.sample_gpu && plan.fields.has(Demand::GPU_FIELDS));
            assert!(plan.fields.has(Demand::CPU_FAN) && plan.fields.has(Demand::SECOND_FAN));
            assert!(!plan.fields.has(Demand::FACTORY));
        }
    }
}

#[test]
fn r29_running_only_report_never_invents_a_boot_selector() {
    use openme_protocol::{diagnostics::SupportReport, GpuStatus, GpuSwitch};
    crate::audit::tests::fixture(|root, _| {
        let audit = Audit::new(root);
        let mut s = initial();
        s.hardware = HardwareControl::Active;
        s.gpu = 1;
        s.prefs.running_gpu = 1;
        s.switching = GpuSwitch {
            epoch: 1,
            status: GpuStatus::RunningOnly,
            ..Default::default()
        };
        assert!(s.valid());
        for scope in [0, 1] {
            s.options.panel.scope = scope;
            let diag = crate::diagnostics::Diagnostics::new(&"a".repeat(32), s.options.panel);
            let page = diag.page(&s, 0, Some(&audit)).unwrap();
            let PagePayload::Diagnostics { text, .. } = &page else {
                panic!()
            };
            let mut report: SupportReport = serde_json::from_str(text).unwrap();
            assert_eq!(report.summary.gpu_selected, None);
            assert_eq!(report.summary.gpu_running, Some(1));
            SupportReport::jsonl(page, scope == 1).unwrap();
            report.summary.gpu_selected = Some(1);
            assert!(report.page().is_err());
            report.summary.gpu_selected = None;
            report.summary.gpu_running = None;
            assert!(report.page().is_err());
            report.summary.gpu_status = Some(GpuStatus::Ready);
            report.summary.gpu_running = Some(1);
            assert!(report.page().is_err());
            report.summary.gpu_selected = Some(2);
            assert!(report.page().is_ok());
        }
    })
}

#[test]
fn r33_ec_cpu_evidence_survives_both_exports_without_becoming_package_temperature() {
    use openme_protocol::{
        diagnostics::{NativeCpu, SupportReport},
        BoardFrame, BoardValues, Demand,
    };
    crate::audit::tests::fixture(|root, _| {
        let mut audit = Audit::new(root);
        audit.machine.ec_features = Some([26, 7, 161, 151]);
        let mut s = initial();
        s.hardware = HardwareControl::Active;
        for scope in [0, 1] {
            s.options.panel.scope = scope;
            let mut diag = crate::diagnostics::Diagnostics::new(&"a".repeat(32), s.options.panel);
            let ack = s.permission(Target::Full, Demand(Demand::ALL), 1);
            diag.probes
                .remember(&BoardFrame::project(&s, ack, BoardValues::default()));
            let mut native = serde_json::to_value(&*audit.native.borrow()).unwrap();
            native.as_object_mut().unwrap().remove("ec_cpu_043e");
            audit
                .native
                .replace(serde_json::from_value(native.clone()).unwrap());
            let old = diag.page(&s, 0, Some(&audit)).unwrap();
            assert!(
                !String::from_utf8(SupportReport::jsonl(old, scope == 1).unwrap())
                    .unwrap()
                    .contains("ec_cpu_043e")
            );
            native["ec_cpu_043e"] = json!({"first":{"celsius":52},"second":{"celsius":76}});
            audit
                .native
                .replace(serde_json::from_value(native).unwrap());
            let page = diag.page(&s, 0, Some(&audit)).unwrap();
            let PagePayload::Diagnostics { text, .. } = &page else {
                panic!()
            };
            let report: SupportReport = serde_json::from_str(text).unwrap();
            let samples = report.machine.native.as_ref().unwrap().sampling;
            assert_eq!(samples.native_cpu, NativeCpu::NativeReaderUnavailable);
            assert_eq!((samples.cpu_missing, samples.last_cpu_c), (1, None));
            let original: serde_json::Value = serde_json::from_str(text).unwrap();
            let bytes = SupportReport::jsonl(page, scope == 1).unwrap();
            let line = std::str::from_utf8(&bytes).unwrap().lines().nth(1).unwrap();
            let row: serde_json::Value = serde_json::from_str(line).unwrap();
            assert_eq!(
                row["machine"]["native"]["ec_cpu_043e"],
                json!({"first":{"celsius":52},"second":{"celsius":76}})
            );
            for bad in [
                json!({"celsius":0}),
                json!({"celsius":125}),
                json!({"invalid":42}),
            ] {
                let mut forged = original.clone();
                forged["machine"]["native"]["ec_cpu_043e"]["second"] = bad;
                assert!(serde_json::from_value::<SupportReport>(forged)
                    .unwrap()
                    .page()
                    .is_err());
            }
        }
    })
}

#[test]
fn r30_panel_report_never_invents_a_route_or_cpu_temperature() {
    use openme_protocol::{
        diagnostics::{NativeCpu, SupportReport},
        BoardFrame, BoardValues, Demand, GpuStatus, GpuSwitch,
    };
    crate::audit::tests::fixture(|root, _| {
        let mut audit = Audit::new(root);
        audit.machine.ec_features = Some([26, 7, 161, 148]);
        let mut s = initial();
        s.hardware = HardwareControl::Active;
        s.gpu = 0;
        s.prefs.running_gpu = 0;
        s.switching = GpuSwitch {
            epoch: 1,
            status: GpuStatus::PanelOnly,
            ..Default::default()
        };
        assert!(s.valid());
        for scope in [0, 1] {
            s.options.panel.scope = scope;
            let mut diag = crate::diagnostics::Diagnostics::new(&"a".repeat(32), s.options.panel);
            let ack = s.permission(Target::Full, Demand(Demand::ALL), 1);
            diag.probes
                .remember(&BoardFrame::project(&s, ack, BoardValues::default()));
            let page = diag.page(&s, 0, Some(&audit)).unwrap();
            let PagePayload::Diagnostics { text, .. } = &page else {
                panic!()
            };
            let mut report: SupportReport = serde_json::from_str(text).unwrap();
            assert_eq!(report.summary.gpu_status, Some(GpuStatus::PanelOnly));
            assert_eq!(
                (report.summary.gpu_running, report.summary.gpu_selected),
                (None, None)
            );
            assert_eq!(
                report.machine.native.as_ref().unwrap().sampling.native_cpu,
                NativeCpu::NativeReaderUnavailable
            );
            SupportReport::jsonl(page, scope == 1).unwrap();
            report.summary.gpu_switch_mask = 6;
            assert!(report.page().is_err());
            report.summary.gpu_switch_mask = 0;
            report.summary.gpu_running = Some(2);
            assert!(report.page().is_err());
        }
    })
}

#[test]
fn r30_panel_telemetry_withdrawn_on_topology_and_power_edges() {
    struct Passive;
    impl Backend for Passive {
        fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
            panic!("unexpected command")
        }
        fn sync_charge(&mut self) -> Checked<Option<u8>> {
            Ok(None)
        }
    }
    for event in [None, Some(PowerEvent::Sleep), Some(PowerEvent::Resume)] {
        let mut s = SimHost::isolated(0, ROOT).unwrap().current().clone();
        s.hardware = HardwareControl::Active;
        s.gpu = 0;
        s.prefs.running_gpu = 0;
        s.switching = openme_protocol::GpuSwitch {
            epoch: 4,
            status: GpuStatus::PanelOnly,
            ..Default::default()
        };
        let mut h = boot_core(Core::new(ROOT, s, Passive).unwrap());
        let lease = h.next_lease().unwrap();
        h.attach(lease, WakeSequence(1), Target::Mini).unwrap();
        h.receive(&Wire::Hello.bytes(lease).unwrap()).unwrap();
        h.display = Some(Default::default());
        h.gpu = Some(Default::default());
        h.power_stable_at = Some(std::time::Instant::now() + std::time::Duration::from_secs(60));
        h.display_power(event).unwrap();
        assert_eq!(
            h.current().unwrap().switching.status,
            GpuStatus::Unconfirmed
        );
        assert_eq!(h.current().unwrap().switching.epoch, 5);
        assert!(!h.current().unwrap().discrete_telemetry());
    }
}

#[test]
fn r34_query_freezes_office_sync_keys_and_cancel_discards_queued_work() {
    let (mut h, calls, _io) = configured_power_host(1, true);
    h.schedule_charge_sync();
    assert!(h.charge_pending);
    h.fence.query();
    assert!(!h.rates_ready() && h.quick(Quick::Mode(0)).is_err());
    h.display_power(Some(PowerEvent::Sleep)).unwrap();
    h.schedule_charge_sync();
    h.poll_display().unwrap();
    assert!(!h.sleeping && !h.charge_pending && !calls.borrow().contains(&"office"));
    h.fence.cancel();
    h.poll_display().unwrap();
    assert!(!h.charge_pending && !calls.borrow().contains(&"office"));
    h.display_power(Some(PowerEvent::Sleep)).unwrap();
    assert_eq!(calls.borrow().iter().filter(|&&x| x == "office").count(), 1);
    assert_eq!(h.last_office, Some((true, true)));
}
#[test]
fn r34_unobserved_query_cancel_and_terminal_stop_never_replay() {
    for system in [true, false] {
        let (mut h, calls, _io) = configured_power_host(1, true);
        h.schedule_charge_sync();
        h.fence.query();
        h.fence.cancel();
        assert!(!h.rates_ready());
        h.sync_session();
        assert!(!h.charge_pending);
        h.fence.stop(system);
        h.fence.cancel();
        h.display_power(Some(PowerEvent::Sleep)).unwrap();
        assert!(!h.sleeping && !calls.borrow().contains(&"office"));
        h.shutdown().unwrap();
        assert!(h.stopping() && h.fence.ended() == system);
    }
}

#[test]
fn r34_query_rejects_panel_commands_and_settles_inflight_once() {
    let (mut h, calls, io) = configured_power_host(1, true);
    let send = |h: &mut Runtime<PowerProbe, Mock>, n, command| {
        let req = Request {
            request_id: RequestId(n),
            revision: h.current().unwrap().revision,
            command,
        };
        h.receive(&Wire::Request(req).bytes(h.lease).unwrap())
            .unwrap();
    };
    send(&mut h, 1, Command::Brightness(45));
    let late = io.try_recv().unwrap();
    h.fence.query();
    h.poll_display().unwrap();
    assert!(h.pending_write.is_none() && h.drain.panel_settled());
    for (n, cmd) in [
        (2, Command::Mode(0)),
        (3, Command::Brightness(30)),
        (4, Command::Battery(80)),
    ] {
        send(&mut h, n, cmd);
        assert!(
            matches!(Wire::parse(&h.sys.0.borrow().packet,h.lease,REPLY_LIMIT),Ok(Wire::Receipt(r)) if r.outcome==Outcome::Busy)
        );
    }
    late();
    h.fence.cancel();
    h.poll_display().unwrap();
    assert_eq!(h.current().unwrap().mode, 1);
    assert_eq!(&*calls.borrow(), &["interrupted"]);
}
#[test]
fn r34_exit_checkpoint_survives_a_resident_restart() {
    crate::audit::tests::fixture(|root, _| {
        for system in [false, true] {
            let mut h = boot();
            h.enable_audit(Audit::new(root));
            if system {
                h.fence.query();
                h.sync_session();
                h.fence.stop(true);
            }
            h.shutdown().unwrap();
            h.finish().unwrap();
            let trace = Audit::new(root).previous_exit.unwrap();
            assert_eq!(
                trace.kind,
                if system {
                    diagnostics::ExitKind::EndSession
                } else {
                    diagnostics::ExitKind::Stop
                }
            );
            assert!(trace.return_key_called && trace.shutdown_recorded);
        }
    });
}

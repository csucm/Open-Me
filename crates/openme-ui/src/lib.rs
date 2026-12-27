//! The pipe worker and UI share only this bounded, ordered delivery queue.
//! No window is created and no I/O occurs in this module.
#![forbid(unsafe_code)]
pub mod files;
use openme_protocol::{wire::Wire, Checked};
use std::collections::VecDeque;
const LIMIT: usize = 64;

#[derive(Default)]
pub struct Inbox {
    items: VecDeque<Wire>,
    closed: bool,
}
impl Inbox {
    pub fn push(&mut self, frame: Wire) -> Checked<()> {
        if self.closed {
            return Err("closed inbox");
        }
        if let Wire::Snapshot(next) = &frame {
            if !next.valid() {
                return Err("invalid notification");
            }
            if let Some(Wire::Snapshot(last)) = self.items.back() {
                if next.revision <= last.revision {
                    return Err("non-monotonic notification");
                }
                // Candidate Session authenticates individual resident transitions
                // against the immediately preceding revision.
                if !cfg!(feature = "candidate")
                    && next.trial == last.trial
                    && next.last_trial == last.last_trial
                    && next.refresh == last.refresh
                    && next.rates == last.rates
                    && next.brightness == last.brightness
                    && next.display == last.display
                    && next.switching == last.switching
                    && next.percent == last.percent
                    && next.charge == last.charge
                {
                    self.items.pop_back();
                }
            }
        }
        if self.items.len() >= LIMIT {
            return Err("inbox full");
        }
        self.items.push_back(frame);
        Ok(())
    }
    // Complete frames already delivered (including the final ExitAck) precede EOF.
    pub fn close(&mut self) {
        self.closed = true;
    }
    pub fn take(&mut self) -> Checked<Option<Wire>> {
        match self.items.pop_front() {
            Some(msg) => Ok(Some(msg)),
            None if self.closed => Err("disconnected"),
            None => Ok(None),
        }
    }
}

// The single reader binds every non-notification to the one submission that
// preceded it. A control frame can neither steal nor satisfy a business wait.
use openme_protocol::{OperationLease, Outcome, PageRequest, RequestId, WakeSequence};
#[derive(Clone, Copy)]
enum Expected {
    Open(openme_protocol::OpenTarget),
    Storage(openme_protocol::wire::StorageOp),
    NativePlugins(openme_protocol::Revision),
    Repair,
    Community,
    TrayDone(bool),
    #[cfg(feature = "candidate")]
    Presented(WakeSequence),
    #[cfg(feature = "candidate")]
    Startup,
    Attach,
    Receipt(RequestId),
    Plan(u64),
    Release(u64),
    Drain(u64),
    Exit(WakeSequence),
    Page(PageRequest),
}
#[derive(Default)]
pub struct Reader {
    expected: Option<Expected>,
    attached: bool,
    exited: bool,
}
impl Reader {
    pub fn submit(&mut self, msg: &Wire) -> Checked<()> {
        if self.expected.is_some() || self.exited {
            return Err("reader busy or closed");
        }
        if !self.attached && !matches!(msg, Wire::Hello) {
            return Err("not attached");
        }
        // Classify every wire variant explicitly. Adding a new command must also
        // update the live pipe reader, even if in-memory dispatch already works.
        self.expected = Some(match msg {
            Wire::Open(target) if cfg!(feature = "candidate") => Expected::Open(*target),
            Wire::Open(_) | Wire::Opened(..) => return Err("invalid open request"),
            Wire::Storage(op) => {
                if !cfg!(feature = "candidate") {
                    return Err("storage requires candidate host");
                }
                Expected::Storage(*op)
            }
            Wire::StorageState(_) => return Err("unexpected storage response"),
            Wire::NativePlugins(op) => {
                if !cfg!(feature = "candidate") {
                    return Err("native plugins require candidate host");
                }
                Expected::NativePlugins(op.revision())
            }
            Wire::NativePluginsState(_) => return Err("unexpected native plugin response"),
            Wire::Repair(_) => {
                if !cfg!(feature = "candidate") {
                    return Err("repair requires candidate host");
                }
                Expected::Repair
            }
            Wire::Community(_) => Expected::Community,
            #[cfg(feature = "candidate")]
            Wire::Presented(seq) => Expected::Presented(*seq),
            #[cfg(feature = "candidate")]
            Wire::StartupQuery => Expected::Startup,
            #[cfg(feature = "candidate")]
            Wire::StartupChecked => return Err("unexpected startup response"),
            Wire::TrayDone(ok) => Expected::TrayDone(*ok),
            Wire::Hello if !self.attached => Expected::Attach,
            Wire::Request(r) => Expected::Receipt(r.request_id),
            Wire::SamplingPlan(p) => Expected::Plan(p.id),
            Wire::ReleasePage(r) => Expected::Release(r.id),
            Wire::Drain(r) => Expected::Drain(r.id),
            Wire::CommitExit(s) => Expected::Exit(*s),
            Wire::PageRequest(r) => Expected::Page(*r),
            Wire::Hello
            | Wire::RepairState(_)
            | Wire::Desktop(_)
            | Wire::CommunityState(_)
            | Wire::Attached(_)
            | Wire::Wake { .. }
            | Wire::PageData(_)
            | Wire::Receipt(_)
            | Wire::Snapshot(_)
            | Wire::PlanAck(_)
            | Wire::Board(_)
            | Wire::Released(..)
            | Wire::Draining(_)
            | Wire::Resume(..)
            | Wire::ExitAck(..) => return Err("invalid outbound frame"),
        });
        Ok(())
    }
    pub fn receive(&mut self, lease: OperationLease, msg: &Wire) -> Checked<bool> {
        if self.exited {
            return Err("closed reader");
        }
        if self.attached
            && matches!(
                msg,
                Wire::Desktop(_) | Wire::Snapshot(_) | Wire::Wake { .. }
            )
        {
            return Ok(false);
        }
        match (self.expected, msg) {
            (Some(Expected::Open(target)), Wire::Opened(actual, _)) if target == *actual => {}
            (Some(Expected::Storage(op)), Wire::StorageState(status)) => {
                use openme_protocol::{
                    wire::{StorageOp::*, StorageState::*},
                    DataAction,
                };
                match (op, status) {
                    (Inspect, Info(info))
                        if !info.root.is_empty()
                            && info.root.encode_utf16().count() < 32768
                            && !info.root.chars().any(char::is_control) => {}
                    (
                        Confirm {
                            action: DataAction::Backup,
                            ..
                        },
                        Saved,
                    ) => {}
                    (Confirm { action, .. }, ExitRequired { .. })
                        if action != DataAction::Backup => {}
                    (_, Busy | Stale | Failed) => {}
                    _ => return Err("invalid storage response"),
                }
            }
            (Some(Expected::NativePlugins(op)), Wire::NativePluginsState(status)) => {
                use openme_protocol::wire::NativePluginState::*;
                match status {
                    Info {
                        revision,
                        items,
                        active_theme,
                        rejected,
                        duplicates,
                    } if op.0 > 0
                        && (*revision == op || op.0.checked_add(1) == Some(revision.0))
                        && items.len() + usize::from(*rejected) + usize::from(*duplicates)
                            <= 128
                        && items.iter().all(|item| item.valid())
                        && items
                            .iter()
                            .map(|item| &item.plugin_id)
                            .collect::<std::collections::HashSet<_>>()
                            .len()
                            == items.len()
                        && items.iter().filter(|i| i.active).count()
                            == usize::from(active_theme.is_some())
                        && active_theme.as_ref().is_none_or(|t| {
                            t.valid()
                                && items.iter().any(|i| {
                                    i.active && i.plugin_id == t.plugin_id && i.digest == t.digest
                                })
                        }) => {}
                    Busy | Stale | Failed => {}
                    _ => return Err("invalid native plugin response"),
                }
            }
            (Some(Expected::Repair), Wire::RepairState(status)) => {
                if let openme_protocol::wire::RepairState::Finished { backup, .. } = status {
                    if backup.is_empty()
                        || backup.encode_utf16().count() >= 32768
                        || backup.chars().any(char::is_control)
                    {
                        return Err("invalid repair backup display path");
                    }
                }
            }
            (Some(Expected::Community), Wire::CommunityState(v))
                if v.key.len() <= 128 && v.notes.len() <= 16384 && v.percent <= 100 =>
            {
                ()
            }
            #[cfg(feature = "candidate")]
            (Some(Expected::Presented(a)), Wire::Presented(b)) if a == *b => (),
            #[cfg(feature = "candidate")]
            (Some(Expected::Startup), Wire::StartupChecked) => (),
            (Some(Expected::TrayDone(a)), Wire::TrayDone(b)) if a == *b => (),
            (Some(Expected::Attach), Wire::Attached(_)) => self.attached = true,
            (Some(Expected::Receipt(id)), Wire::Receipt(r)) if id == r.request_id => (),
            #[cfg(feature = "candidate")]
            (Some(Expected::Plan(id)), Wire::Board(a)) if id == a.ack.id => (),
            (Some(Expected::Plan(id)), Wire::PlanAck(a)) if id == a.id => (),
            (Some(Expected::Release(id)), Wire::Released(a, _)) if id == a.returned.id => (),
            (Some(Expected::Drain(id)), Wire::Draining(a)) if id == a.returned.id => (),
            (Some(Expected::Exit(s)), Wire::Resume(seq, _)) if *seq > s => (),
            (Some(Expected::Exit(s)), Wire::ExitAck(seq, Outcome::Detached)) if *seq == s => {
                self.exited = true
            }
            (Some(Expected::Page(r)), Wire::PageData(data)) => data.check(lease, &r)?,
            _ => return Err("unsolicited or mismatched response"),
        }
        self.expected = None;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openme_core_domain::SimHost;
    use openme_protocol::{wire::*, *};
    const KEY: OperationLease = OperationLease {
        generation: SessionGeneration(1),
        serial: 4,
    };
    fn host() -> SimHost {
        let mut host = SimHost::isolated(0, KEY).unwrap();
        if cfg!(feature = "candidate") {
            host.revoke_gpu_grant().unwrap();
        }
        host
    }
    fn attach(reader: &mut Reader, h: &SimHost) {
        reader.submit(&Wire::Hello).unwrap();
        let a = Frame::<Attached>::decode(
            &h.attached(Target::Full, WakeSequence(1)).unwrap(),
            KEY,
            REPLY_LIMIT,
        )
        .unwrap()
        .payload;
        assert!(reader.receive(KEY, &Wire::Attached(a)).unwrap());
    }
    #[cfg(feature = "candidate")]
    #[test]
    fn q58_frame_and_query_receipts_do_not_cross() {
        let mut r = Reader::default();
        attach(&mut r, &host());
        assert!(r.submit(&Wire::StartupChecked).is_err());
        let ack = Wire::Presented(WakeSequence(4));
        r.submit(&ack).unwrap();
        assert!(r.receive(KEY, &Wire::Presented(WakeSequence(5))).is_err());
        assert!(r.receive(KEY, &Wire::StartupChecked).is_err());
        assert!(r.receive(KEY, &ack).unwrap());
        r.submit(&Wire::StartupQuery).unwrap();
        assert!(r.receive(KEY, &ack).is_err());
        assert!(r.receive(KEY, &Wire::StartupChecked).unwrap());
    }
    fn receipt(id: u64) -> Wire {
        Wire::Receipt(Receipt {
            tuning: None,
            icc_catalog: None,
            request_id: RequestId(id),
            outcome: Outcome::Applied,
            result_facts: None,
            trial: None,
            message: None,
            snapshot: None,
        })
    }
    #[test]
    fn unsolicited_desktop_events_do_not_consume_replies() {
        let mut r = Reader::default();
        attach(&mut r, &host());
        r.submit(&Wire::TrayDone(true)).unwrap();
        for event in [
            Desktop::Run(Quick::Charge(80)),
            Desktop::Settings,
            Desktop::Shutdown,
        ] {
            let wire =
                Wire::parse(&Wire::Desktop(event).bytes(KEY).unwrap(), KEY, REPLY_LIMIT).unwrap();
            assert!(!r.receive(KEY, &wire).unwrap());
        }
        assert!(r.receive(KEY, &Wire::TrayDone(false)).is_err());
        assert!(r.receive(KEY, &Wire::TrayDone(true)).unwrap());
        assert!(r.receive(KEY, &Wire::TrayDone(true)).is_err());
    }
    #[test]
    #[cfg(feature = "candidate")]
    fn q55_settings_poll_update_and_power_share_one_reader() {
        let mut reader = Reader::default();
        attach(&mut reader, &host());
        for id in 7..=8 {
            for (request, reply) in [
                (
                    Wire::Repair(RepairOp::Poll),
                    Wire::RepairState(RepairState::Idle),
                ),
                (
                    Wire::Community(CommunityOp::Poll),
                    Wire::CommunityState(Community::default()),
                ),
                (
                    Wire::Request(Request {
                        request_id: RequestId(id),
                        revision: Revision(1),
                        command: Command::Power(PowerCommand::ReadPower),
                    }),
                    receipt(id),
                ),
            ] {
                reader
                    .submit(&request)
                    .expect("settings request rejected by UI worker");
                Wire::parse(&request.bytes(KEY).unwrap(), KEY, REQUEST_LIMIT).unwrap();
                let reply = Wire::parse(&reply.bytes(KEY).unwrap(), KEY, REPLY_LIMIT).unwrap();
                assert!(reader.receive(KEY, &reply).unwrap());
            }
        }
    }
    #[test]
    fn q70_native_reader_is_candidate_only_and_binds_revisions() {
        let mut reader = Reader::default();
        let refresh = || {
            Wire::NativePlugins(NativePluginOp::Refresh {
                revision: Revision(3),
            })
        };
        let request = refresh();
        assert!(reader.submit(&request).is_err());
        attach(&mut reader, &host());
        let parsed = Wire::parse(&refresh().bytes(KEY).unwrap(), KEY, REQUEST_LIMIT);
        if !cfg!(feature = "candidate") {
            assert!(parsed.is_err());
            assert!(reader.submit(&request).is_err());
            return;
        }
        assert!(parsed.is_ok());
        reader.submit(&request).unwrap();
        let reply = |r, n| {
            Wire::NativePluginsState(NativePluginState::Info {
                revision: Revision(r),
                items: vec![],
                rejected: n,
                duplicates: 0,
                active_theme: None,
            })
        };
        for invalid in [reply(2, 0), reply(5, 0), reply(3, 129)] {
            assert!(reader.receive(KEY, &invalid).is_err());
        }
        assert!(reader.receive(KEY, &reply(3, 1)).unwrap());
        assert!(reader.receive(KEY, &reply(3, 1)).is_err());
    }
    #[test]
    fn q67_only_matching_candidate_open_replies() {
        for target in [
            OpenTarget::DataRoot,
            OpenTarget::ConfigDir,
            OpenTarget::BackupDir,
            OpenTarget::PluginsDir,
            OpenTarget::GitHubIssues,
        ] {
            let mut reader = Reader::default();
            let ask = Wire::Open(target);
            assert!(reader.submit(&ask).is_err());
            attach(&mut reader, &host());
            let reply = Wire::Opened(target, OpenResult::Accepted);
            assert!(reader.submit(&reply).is_err());
            if !cfg!(feature = "candidate") {
                assert!(reader.submit(&ask).is_err());
                continue;
            }
            reader.submit(&ask).unwrap();
            let other = if target == OpenTarget::GitHubIssues {
                OpenTarget::BackupDir
            } else {
                OpenTarget::GitHubIssues
            };
            assert!(reader
                .receive(KEY, &Wire::Opened(other, OpenResult::Failed))
                .is_err());
            let mut reader = Reader::default();
            attach(&mut reader, &host());
            reader.submit(&ask).unwrap();
            assert!(reader.receive(KEY, &reply).unwrap());
            assert!(reader.receive(KEY, &reply).is_err());
        }
    }
    #[test]
    fn q66_storage_requires_matching_candidate_request() {
        let mut r = Reader::default();
        attach(&mut r, &host());
        let inspect = Wire::Storage(StorageOp::Inspect);
        let saved = Wire::StorageState(StorageState::Saved);
        assert!(r.submit(&saved).is_err());
        if !cfg!(feature = "candidate") {
            assert!(r.submit(&inspect).is_err());
            return;
        }
        r.submit(&inspect).unwrap();
        assert!(r.receive(KEY, &saved).is_err());
        let mut r = Reader::default();
        attach(&mut r, &host());
        r.submit(&Wire::Storage(StorageOp::Confirm {
            action: openme_protocol::DataAction::Backup,
            revision: Revision(1),
            ticket: 1,
        }))
        .unwrap();
        assert!(r.receive(KEY, &saved).unwrap());
        assert!(r.receive(KEY, &saved).is_err());
    }
    #[test]
    #[cfg(feature = "candidate")]
    fn q55_repair_replies_are_ordered_and_bounded() {
        let mut reader = Reader::default();
        let poll = Wire::Repair(RepairOp::Poll);
        let idle = Wire::RepairState(RepairState::Idle);
        assert!(reader.submit(&poll).is_err());
        attach(&mut reader, &host());
        assert!(reader.receive(KEY, &idle).is_err());
        reader.submit(&poll).unwrap();
        assert!(reader.submit(&poll).is_err());
        assert!(!reader
            .receive(KEY, &Wire::Desktop(Desktop::Settings))
            .unwrap());
        assert!(reader
            .receive(KEY, &Wire::CommunityState(Community::default()))
            .is_err());
        assert!(reader.receive(KEY, &receipt(1)).is_err());
        let done = |backup: &str| {
            Wire::RepairState(RepairState::Finished {
                result: RepairResult::default(),
                backup: backup.into(),
            })
        };
        for invalid in ["", "bad\npath", "nul\0path", &"x".repeat(32768)] {
            assert!(reader.receive(KEY, &done(invalid)).is_err());
        }
        assert!(reader.receive(KEY, &idle).unwrap());
        assert!(reader.receive(KEY, &idle).is_err());
        reader
            .submit(&Wire::Repair(RepairOp::Confirm {
                revision: Revision(3),
                active: "plan".into(),
            }))
            .unwrap();
        assert!(reader
            .receive(KEY, &Wire::RepairState(RepairState::Running))
            .unwrap());
        for reply in [
            Wire::RepairState(RepairState::Busy),
            Wire::RepairState(RepairState::Stale),
            Wire::RepairState(RepairState::BackupFailed),
            done(r"D:\Open-Me\state\maintenance\方案备份"),
        ] {
            reader.submit(&poll).unwrap();
            assert!(reader.receive(KEY, &reply).unwrap());
        }
        reader.submit(&Wire::Community(CommunityOp::Poll)).unwrap();
        assert!(reader.receive(KEY, &idle).is_err());
    }
    #[test]
    fn one_reader_waits_through_notifications_and_rejects_wrong_reply() {
        let mut reader = Reader::default();
        let h = host();
        attach(&mut reader, &h);
        let send = Wire::Request(Request {
            request_id: RequestId(3),
            revision: Revision(1),
            command: Command::Brightness(40),
        });
        reader.submit(&send).unwrap();
        assert!(reader.submit(&send).is_err());
        assert!(!reader
            .receive(
                KEY,
                &Wire::Wake {
                    sequence: WakeSequence(2),
                    target: Target::Mini
                }
            )
            .unwrap());
        assert!(!reader
            .receive(KEY, &Wire::Snapshot(h.current().clone()))
            .unwrap());
        assert!(reader.receive(KEY, &receipt(2)).is_err());
        assert!(reader
            .receive(KEY, &Wire::ExitAck(WakeSequence(2), Outcome::Detached))
            .is_err());
        assert!(reader.receive(KEY, &receipt(3)).unwrap());
        assert!(reader.receive(KEY, &receipt(3)).is_err());
    }
    #[test]
    #[cfg(feature = "candidate")]
    fn q56_queued_clock_and_color_withdrawals_reach_session_in_order() {
        use openme_core_domain::{Backend, Core};
        struct Passive;
        impl Backend for Passive {
            fn execute(&mut self, _: Request, _: &mut Snapshot) -> Checked<Receipt> {
                panic!("no writes")
            }
        }
        let base = host().current().clone();
        let mut s = Command::ApplyTuning(base.book.saved).apply(&base).unwrap();
        s.prefs.tuning.turbo = true;
        s.prefs.tuning.boost = false;
        s.prefs.tuning.values[6..8].copy_from_slice(&[1, 5]);
        s.book.saved = s.prefs.tuning;
        s.prefs.filter = true;
        s.color_status.matrix = serde_json::from_str(r#""Confirmed""#).unwrap();
        s.color_status.gamma = s.color_status.matrix;
        let mut core = Core::new(KEY, s, Passive).unwrap();
        let mut ui = Session::attach(
            &core.attached(Target::Full, WakeSequence(1)).unwrap(),
            KEY,
            SessionGeneration(0),
        )
        .unwrap();
        let mut q = Inbox::default();
        assert!(core.forget_clocks().unwrap());
        q.push(Wire::Snapshot(core.current().clone())).unwrap();
        assert!(core.invalidate_color().unwrap());
        q.push(Wire::Snapshot(core.current().clone())).unwrap();
        let encode = |s: &Snapshot| Frame::new(KEY, s.clone()).encode().unwrap();
        assert!(ui.adopt(&encode(core.current())).is_err());
        for _ in 0..2 {
            let Some(Wire::Snapshot(s)) = q.take().unwrap() else {
                panic!("lost revision")
            };
            ui.adopt(&encode(&s)).unwrap();
        }
        assert_eq!(ui.snapshot().revision, core.current().revision);
        assert!(ui.snapshot().custom.applied.is_none());
        assert_eq!(ui.snapshot().color_status, core.current().color_status);
    }

    #[test]
    fn coalescing_never_crosses_receipts_control_or_page_frames() {
        let mut q = Inbox::default();
        let snap = |n| {
            let mut s = host().current().clone();
            s.revision = Revision(n);
            Wire::Snapshot(s)
        };
        q.push(snap(1)).unwrap();
        q.push(snap(2)).unwrap();
        q.push(receipt(1)).unwrap();
        q.push(receipt(2)).unwrap();
        q.push(snap(3)).unwrap();
        let mut h = host();
        let mut session = Session::attach(
            &h.attached(Target::Full, WakeSequence(1)).unwrap(),
            KEY,
            SessionGeneration(0),
        )
        .unwrap();
        let plan = SamplingPlan {
            id: 1,
            previous: None,
            target: Target::Full,
            profile: 0,
            revision: Revision(1),
            fields: Demand(Demand::BATTERY),
        };
        let ack = h.plan(KEY, plan).unwrap();
        session.replace_sampling(KEY, None, 1).unwrap();
        let r = session.request_page(PageKind::Tuning, 0).unwrap();
        let page = h
            .dispatch(KEY, WakeSequence(1), Wire::PageRequest(r))
            .unwrap();
        let ret = session.begin_return(false, None).unwrap();
        let a = h.accept_return(KEY, ret.clone(), false).unwrap();
        session.returned(handoff(&a)).unwrap();
        let drain = session.begin_return(true, None).unwrap();
        let da = h.accept_return(KEY, drain.clone(), true).unwrap();
        let frames = [
            Wire::SamplingPlan(plan),
            Wire::PlanAck(ack),
            page,
            Wire::ReleasePage(ret),
            Wire::Released(a, None),
            Wire::Drain(drain),
            Wire::Draining(da),
            Wire::CommitExit(WakeSequence(1)),
            Wire::Resume(WakeSequence(2), None),
            Wire::ExitAck(WakeSequence(2), Outcome::Detached),
        ];
        let mut expected = vec![];
        for m in frames {
            expected.push(Frame::new(KEY, &m).encode().unwrap());
            q.push(m).unwrap();
        }
        if cfg!(feature = "candidate") {
            assert!(matches!(q.take(),Ok(Some(Wire::Snapshot(s))) if s.revision.0==1));
        }
        assert!(matches!(q.take(),Ok(Some(Wire::Snapshot(s))) if s.revision.0==2));
        for id in 1..=2 {
            assert!(matches!(q.take(),Ok(Some(Wire::Receipt(r))) if r.request_id.0==id));
        }
        assert!(matches!(q.take(),Ok(Some(Wire::Snapshot(s))) if s.revision.0==3));
        for bytes in expected {
            assert_eq!(q.take().unwrap().unwrap().bytes(KEY).unwrap(), bytes);
        }
        assert!(q.take().unwrap().is_none());
    }
    #[test]
    fn charge_notifications_keep_consecutive_revisions() {
        let mut q = Inbox::default();
        for (rev, percent) in [(1, Some(60)), (2, None), (3, Some(80))] {
            let mut s = host().current().clone();
            s.revision = Revision(rev);
            s.percent = percent;
            q.push(Wire::Snapshot(s)).unwrap();
        }
        for rev in 1..=3 {
            assert!(matches!(q.take(),Ok(Some(Wire::Snapshot(s))) if s.revision == Revision(rev)));
        }
    }
    fn handoff(a: &ReturnAck) -> ReturnAck {
        Frame::<ReturnAck>::decode(&Frame::new(KEY, a).encode().unwrap(), KEY, REPLY_LIMIT)
            .unwrap()
            .payload
    }
    #[test]
    fn bounded_fifo_and_orderly_disconnect() {
        let mut q = Inbox::default();
        for n in 1..=64 {
            q.push(receipt(n)).unwrap()
        }
        assert!(q.push(receipt(65)).is_err());
        q.close();
        assert!(q.push(receipt(66)).is_err());
        for n in 1..=64 {
            assert!(matches!(q.take(),Ok(Some(Wire::Receipt(r))) if r.request_id.0==n))
        }
        assert!(q.take().is_err());
        let mut s = Session::attach(
            &host().attached(Target::Mini, WakeSequence(1)).unwrap(),
            KEY,
            SessionGeneration(0),
        )
        .unwrap();
        s.request(Command::Brightness(50)).unwrap();
        assert_eq!(s.disconnect().unknown, Some(RequestId(1)));
        assert!(s.request(Command::Brightness(50)).is_err());
    }
}

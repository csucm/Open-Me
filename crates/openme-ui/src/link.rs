//! Serial UI continuations consume the worker's FIFO. No UI-thread pipe I/O.
mod worker;
use crate::Probe;
#[cfg(any(test, not(feature = "candidate")))]
use openme_core_domain::SimHost;
use openme_ipc::Namespace;
use openme_ipc::{Image, Pipe, Result, CORE};
use openme_protocol::{wire::*, *};
use std::collections::VecDeque;
use windows::Win32::Foundation::HANDLE;
use worker::Channel;

pub enum Link {
    #[cfg(not(feature = "candidate"))]
    Memory(SimHost),
    Named(Remote),
}
pub struct Remote {
    #[cfg(feature = "candidate")]
    core_pid: u32,
    channel: Channel,
    pending: Option<Pending>,
    completed: Option<Box<Completion>>,
    lease: OperationLease,
    seen: WakeSequence,
    queued: VecDeque<std::result::Result<(WakeSequence, Target), Desktop>>,
}
pub fn connect(probe: &mut Probe) -> Result<Client<Link>> {
    let target = if probe.full {
        Target::Full
    } else {
        Target::Mini
    };
    let args: Vec<_> = std::env::args().skip(1).collect();
    let private = ["--tag", "--pipe", "--gen", "--lease", "--parent", "--birth"];
    if !args
        .iter()
        .any(|a| private.contains(&a.split('=').next().unwrap_or_default()))
    {
        #[cfg(feature = "candidate")]
        return Err("candidate requires authenticated host".into());
        #[cfg(not(feature = "candidate"))]
        {
            let ns = openme_protocol::isolation::Namespace::memory(&format!(
                "p1a-{}",
                std::process::id()
            ))?;
            let (session, host) =
                SimHost::connect(probe.profile as usize, target, &ns)?.into_parts();
            return Ok(Client::new(session, Link::Memory(host)));
        }
    }
    let mut opts = std::collections::BTreeMap::new();
    for arg in &args {
        let (key, value) = arg.split_once('=').ok_or("invalid IPC arguments")?;
        if value.is_empty() || opts.insert(key, value).is_some() {
            return Err("duplicate or missing argument".into());
        }
    }
    if opts.len() != 8
        || !probe.manual()
        || !private
            .iter()
            .chain(["--start", "--profile"].iter())
            .all(|k| opts.contains_key(k))
    {
        return Err("incomplete IPC arguments".into());
    }
    let ns = Namespace::paired(opts["--tag"])?;
    let (mutex, _, root) = ns.names();
    if !ns.allows(mutex, opts["--pipe"], root) {
        return Err("invalid pipe name".into());
    }
    let lease = OperationLease {
        generation: SessionGeneration(opts["--gen"].parse()?),
        serial: opts["--lease"].parse()?,
    };
    let expected = (opts["--parent"].parse()?, opts["--birth"].parse()?);
    let tag = ns.tag().to_owned();
    let channel = Channel::start(ns, expected, lease)?;
    let Wire::Attached(a) = crate::drive(Some(channel.handle()), channel.next())?? else {
        return Err("expected attachment".into());
    };
    if a.target != target || a.snapshot.profile != probe.profile as usize {
        return Err("unexpected attachment".into());
    }
    probe.tag = Some(tag);
    let seen = a.wake_sequence;
    let session = Session::attach(&Frame::new(lease, a).encode()?, lease, SessionGeneration(0))?;
    Ok(Client::new(
        session,
        Link::Named(Remote {
            // The worker checked the named pipe peer against both PID and birth time before Attached.
            #[cfg(feature = "candidate")]
            core_pid: expected.0,
            channel,
            pending: None,
            completed: None,
            lease,
            seen,
            queued: Default::default(),
        }),
    ))
}

impl Link {
    fn remote(&mut self) -> Option<&mut Remote> {
        match self {
            Self::Named(remote) => Some(remote),
            #[cfg(not(feature = "candidate"))]
            Self::Memory(_) => None,
        }
    }
}

pub fn handle(client: &mut Client<Link>) -> Option<HANDLE> {
    client.transport_mut().remote().map(|r| r.channel.handle())
}

impl Remote {
    fn enqueue(&mut self, sequence: WakeSequence, target: Target) -> Checked<()> {
        self.seen.observe(sequence)?;
        if self.queued.len() >= 64 {
            return Err("too many outstanding wakes");
        }
        self.queued.push_back(Ok((sequence, target)));
        Ok(())
    }
}
async fn request(client: &mut Client<Link>, frame: Wire) -> Checked<Wire> {
    let (session, link) = client.split_mut();
    let lease = session.lease();
    match link {
        #[cfg(not(feature = "candidate"))]
        Link::Memory(host) => {
            let reply = host
                .dispatch(lease, session.sequence(), frame)
                .map_err(openme_protocol::DomainError::reason)?;
            Wire::parse(&reply.bytes(lease)?, lease, REPLY_LIMIT)
        }
        Link::Named(remote) => {
            #[cfg(feature = "candidate")]
            let sampling = matches!(frame, Wire::SamplingPlan(_));
            remote.channel.submit(frame)?;
            loop {
                match remote.channel.next().await? {
                    Wire::Desktop(event) if remote.queued.len() < 64 => {
                        remote.queued.push_back(Err(event))
                    }
                    Wire::Wake { sequence, target } => remote.enqueue(sequence, target)?,
                    Wire::Snapshot(s) => {
                        #[cfg(feature = "candidate")]
                        if sampling && !session.display_update(&s) {
                            return Err("sampling context changed");
                        }
                        session.adopt(&Frame::new(lease, s).encode()?)?;
                    }
                    reply => return Ok(reply),
                }
            }
        }
    }
}
pub async fn send(client: &mut Client<Link>, cmd: Command) -> Checked<Receipt> {
    let lease = client.session.lease();
    finish_read(client).await?;
    let icc = cmd.icc();
    // A foreground refresh supersedes an auto-read still waiting for projection.
    if matches!(cmd, Command::ReadTuning) {
        if let Some(r) = client.transport_mut().remote() {
            if r.completed
                .as_ref()
                .is_some_and(|c| matches!(c.pending.read, Read::Tuning(_)))
            {
                r.completed = None;
            }
        }
    }
    let bytes = client.session.request(cmd)?;
    if icc {
        if let Some(r) = client.transport_mut().remote() {
            // The foreground ICC operation supplies its own newer catalogue.
            if r.completed
                .as_ref()
                .is_some_and(|c| c.pending.read == Read::Icc)
            {
                r.completed = None
            }
        }
    }
    let result = async {
        let r = Frame::<Request>::decode(&bytes, lease, REQUEST_LIMIT)?.payload;
        let Wire::Receipt(reply) = request(client, Wire::Request(r)).await? else {
            return Err("expected receipt");
        };
        client.session.settle(&Frame::new(lease, reply).encode()?)
    }
    .await;
    if result.is_err() {
        client.unknown = client.session.disconnect().unknown;
    }
    result
}
pub async fn tuning(client: &mut Client<Link>) -> Checked<()> {
    page(client, PageKind::Tuning, 0).await.map(|_| ())
}
pub async fn open_target(
    client: &mut Client<Link>,
    target: openme_protocol::OpenTarget,
) -> Checked<openme_protocol::OpenResult> {
    finish_read(client).await?;
    // Best effort, only for a user-initiated folder request on the authenticated channel.
    // Windows may decline if focus has already moved to another application.
    #[cfg(feature = "candidate")]
    if target != OpenTarget::GitHubIssues {
        if let Some(remote) = client.transport_mut().remote() {
            if !matches!(remote.core_pid, 0 | u32::MAX) {
                let _ = unsafe {
                    windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
                        remote.core_pid,
                    )
                };
            }
        }
    }
    match request(client, Wire::Open(target)).await? {
        Wire::Opened(actual, result) if actual == target => Ok(result),
        _ => Err("invalid open response"),
    }
}
pub async fn storage(
    client: &mut Client<Link>,
    op: openme_protocol::wire::StorageOp,
) -> Checked<openme_protocol::wire::StorageState> {
    finish_read(client).await?;
    let Wire::StorageState(status) = request(client, Wire::Storage(op)).await? else {
        return Err("invalid storage response");
    };
    Ok(status)
}
#[cfg(feature = "candidate")]
pub async fn native_plugins(
    client: &mut Client<Link>,
    op: openme_protocol::wire::NativePluginOp,
) -> Checked<openme_protocol::wire::NativePluginState> {
    finish_read(client).await?;
    let Wire::NativePluginsState(status) = request(client, Wire::NativePlugins(op)).await? else {
        return Err("invalid native plugin response");
    };
    if let NativePluginState::Info {
        revision,
        active_theme,
        ..
    } = &status
    {
        let s = client.session.snapshot();
        if *revision != s.revision || *active_theme != s.active_theme {
            return Err("native plugin snapshot mismatch");
        }
    }
    Ok(status)
}
pub async fn repair(
    client: &mut Client<Link>,
    op: openme_protocol::wire::RepairOp,
) -> Checked<openme_protocol::wire::RepairState> {
    finish_read(client).await?;
    let Wire::RepairState(status) = request(client, Wire::Repair(op)).await? else {
        return Err("invalid repair response");
    };
    Ok(status)
}
pub async fn community(client: &mut Client<Link>, op: CommunityOp) -> Checked<Community> {
    finish_read(client).await?;
    let Wire::CommunityState(view) = request(client, Wire::Community(op)).await? else {
        return Err("invalid update response");
    };
    Ok(view)
}
pub async fn page(client: &mut Client<Link>, kind: PageKind, part: u32) -> Checked<PagePayload> {
    let lease = client.session.lease();
    finish_read(client).await?;
    let r = client.session.request_page(kind, part)?;
    let Wire::PageData(data) = request(client, Wire::PageRequest(r)).await? else {
        return Err("expected page");
    };
    client.session.receive_page(lease, data)
}
pub async fn sampling(
    client: &mut Client<Link>,
    plan: SamplingPlan,
) -> Checked<(PlanAck, Option<BoardFrame>)> {
    finish_read(client).await?;
    if client.session.snapshot().revision != plan.revision {
        return Err("obsolete sampling plan");
    }
    let expected = client
        .session
        .snapshot()
        .permission(plan.target, plan.fields, plan.id);
    #[cfg(feature = "candidate")]
    let before = client.session.snapshot().switching;
    let (ack, extra) = match request(client, Wire::SamplingPlan(plan)).await? {
        #[cfg(feature = "candidate")]
        Wire::PlanAck(a) if plan.fields.0 != 0 => {
            let now = client.session.snapshot();
            if before.status == GpuStatus::PanelOnly
                && now.switching.status == GpuStatus::Unconfirmed
                && now.switching.epoch > before.epoch
                && plan.revision < now.revision
                && expected.fields == plan.fields
                && now.permission(plan.target, plan.fields, plan.id).fields != plan.fields
                && a == now.permission(plan.target, Demand::default(), plan.id)
            {
                return Ok((a, None));
            }
            return Err("unexpected sampling withdrawal");
        }
        #[cfg(feature = "candidate")]
        Wire::Board(b) => {
            let snapshot = client.session.snapshot();
            b.validate(
                snapshot,
                SamplingPlan {
                    revision: snapshot.revision,
                    ..plan
                },
            )?;
            (b.ack, Some(b))
        }
        Wire::PlanAck(a) if !cfg!(feature = "candidate") || plan.fields.0 == 0 => (a, None),
        _ => return Err("expected sampling grant"),
    };
    if expected != ack || ack.fields != plan.fields {
        return Err("unexpected sampling acknowledgement");
    }
    Ok((ack, extra))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read {
    Release,
    Catalogue,
    #[cfg(not(feature = "candidate"))]
    Plugins(u32),
    Update,
    Power,
    Icc,
    Tuning(bool),
}
// Match the authority checks used by the UI projection, including withdrawal
// without a device switch. Never carry data between different visits.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Topology(usize, FanTopology, usize, GpuSwitch);
impl From<&Snapshot> for Topology {
    fn from(s: &Snapshot) -> Self {
        Self(s.profile, s.fans, s.prefs.running_gpu, s.switching)
    }
}
#[derive(Clone, Copy)]
struct Pending {
    topology: Topology,
    lease: OperationLease,
    revision: Revision,
    page: crate::Page,
    navigation: u64,
    read: Read,
}
impl Pending {
    fn migrate(&mut self, lease: OperationLease, previous: Revision, s: &Snapshot) {
        if self.lease == lease && self.revision == previous && self.topology == Topology::from(s) {
            self.revision = s.revision;
        }
    }
    fn current(
        self,
        lease: OperationLease,
        s: &Snapshot,
        page: crate::Page,
        navigation: u64,
    ) -> bool {
        self.lease == lease
            && self.topology == Topology::from(s)
            && self.page == page
            && self.navigation == navigation
    }
}

// The authenticated session owns revision migration and receipt validation.
// Check the base before settlement, since a receipt may itself advance it.
struct Completion {
    pending: Pending,
    #[cfg(not(feature = "candidate"))]
    last: RequestId,
    data: Option<Loaded>,
}
impl Completion {
    fn settle(session: &mut Session, pending: Pending, msg: Wire) -> Checked<Self> {
        let valid = pending.lease == session.lease()
            && pending.revision == session.snapshot().revision
            && pending.topology == Topology::from(session.snapshot());
        let data = settle_read(session, pending, msg)?;
        Ok(Self {
            pending,
            #[cfg(not(feature = "candidate"))]
            last: session.last(),
            data: valid.then_some(data),
        })
    }
    fn deliver(self, session: &Session, page: crate::Page, navigation: u64) -> Poll {
        let p = self.pending;
        if !p.current(session.lease(), session.snapshot(), page, navigation) {
            return Poll::Loaded(p.read, None);
        }
        // Any intervening command consumes the protocol's pagination key.
        #[cfg(not(feature = "candidate"))]
        if matches!(p.read, Read::Plugins(_)) && self.data.is_some() && self.last != session.last()
        {
            return Poll::RestartPlugins;
        }
        Poll::Loaded(p.read, self.data)
    }
}

fn adopt_read(session: &mut Session, pending: &mut Option<Pending>, s: Snapshot) -> Checked<bool> {
    let changed = Topology::from(session.snapshot()) != Topology::from(&s);
    let previous = session.snapshot().revision;
    let lease = session.lease();
    session.adopt(&Frame::new(lease, s).encode()?)?;
    if let Some(p) = pending {
        p.migrate(lease, previous, session.snapshot())
    }
    Ok(changed)
}

pub enum Loaded {
    Released,
    Page(PagePayload),
    Reply(Receipt),
}
pub fn busy(client: &mut Client<Link>) -> bool {
    client
        .transport_mut()
        .remote()
        .is_some_and(|r| r.pending.is_some() || r.completed.is_some())
}

// At most one page transaction shares the existing authenticated FIFO with
// foreground commands. No new thread, pipe, wake source or polling timer.
pub fn start_read(
    client: &mut Client<Link>,
    page: crate::Page,
    navigation: u64,
    read: Read,
    draft: Option<TileOrder>,
) -> Checked<Option<Loaded>> {
    let (session, link) = client.split_mut();
    let lease = session.lease();
    let pending = Pending {
        topology: Topology::from(session.snapshot()),
        lease,
        revision: session.snapshot().revision,
        page,
        navigation,
        read,
    };
    let frame = match read {
        Read::Release => Wire::ReleasePage(session.begin_return(false, draft)?),
        Read::Catalogue => Wire::PageRequest(session.request_page(PageKind::Tuning, 0)?),
        #[cfg(not(feature = "candidate"))]
        Read::Plugins(part) => Wire::PageRequest(session.request_page(PageKind::Plugins, part)?),
        Read::Update => Wire::PageRequest(session.request_page(PageKind::Update, 0)?),
        _ => {
            let cmd = match read {
                Read::Power => Command::Power(PowerCommand::ReadPower),
                Read::Icc => Command::ReadIcc,
                Read::Tuning(true) => Command::ReadTuning,
                Read::Tuning(false) => Command::ReadTuningAuto,
                _ => unreachable!(),
            };
            let bytes = session.request(cmd)?;
            Wire::Request(Frame::<Request>::decode(&bytes, lease, REQUEST_LIMIT)?.payload)
        }
    };
    match link {
        Link::Named(remote) => {
            remote.channel.submit(frame)?;
            remote.pending = Some(pending);
            Ok(None)
        }
        #[cfg(not(feature = "candidate"))]
        Link::Memory(host) => {
            let reply = host
                .dispatch(lease, session.sequence(), frame)
                .map_err(openme_protocol::DomainError::reason)?;
            settle_read(
                session,
                pending,
                Wire::parse(&reply.bytes(lease)?, lease, REPLY_LIMIT)?,
            )
            .map(Some)
        }
    }
}

fn settle_read(session: &mut Session, p: Pending, msg: Wire) -> Checked<Loaded> {
    match (p.read, msg) {
        (Read::Release, Wire::Released(ack, plugin)) => {
            session.returned(ack)?;
            session.reacquire(plugin)?;
            Ok(Loaded::Released)
        }
        #[cfg(not(feature = "candidate"))]
        (Read::Plugins(_), Wire::PageData(data)) => {
            session.receive_page(p.lease, data).map(Loaded::Page)
        }
        (Read::Catalogue | Read::Update, Wire::PageData(data)) => {
            session.receive_page(p.lease, data).map(Loaded::Page)
        }
        (Read::Tuning(_) | Read::Power | Read::Icc, Wire::Receipt(r)) => session
            .settle(&Frame::new(p.lease, r).encode()?)
            .map(Loaded::Reply),
        _ => Err("unexpected background response"),
    }
}

// Foreground transactions and teardown may not overtake a submitted read.
// Settle ownership even when the page that requested the data no longer exists.
async fn finish_read(client: &mut Client<Link>) -> Checked<()> {
    let (session, link) = client.split_mut();
    let Some(r) = link.remote() else {
        return Ok(());
    };
    while let Some(p) = r.pending {
        match r.channel.next().await? {
            Wire::Desktop(e) if r.queued.len() < 64 => r.queued.push_back(Err(e)),
            Wire::Wake { sequence, target } => r.enqueue(sequence, target)?,
            Wire::Snapshot(s) => {
                adopt_read(session, &mut r.pending, s)?;
            }
            msg => {
                r.pending = None;
                // busy() excludes a new read until the outer pump drains this slot.
                r.completed = Some(Box::new(Completion::settle(session, p, msg)?));
            }
        }
    }
    Ok(())
}

pub enum Poll {
    Loaded(Read, Option<Loaded>),
    Progress,
    #[cfg(not(feature = "candidate"))]
    RestartPlugins,
    #[cfg(not(feature = "candidate"))]
    Memory,
    Wait(HANDLE),
    Wake(Target),
    Desktop(Desktop),
    Snapshot(bool),
}
fn wake(client: &mut Client<Link>) -> Checked<Poll> {
    let r = client.transport_mut().remote().ok_or("not remote")?;
    let (seq, target) = match r.queued.pop_front().ok_or("missing wake")? {
        Ok(x) => x,
        Err(event) => return Ok(Poll::Desktop(event)),
    };
    let lease = r.lease;
    client.session.wake(lease, seq, target)?;
    Ok(Poll::Wake(target))
}
pub fn poll(client: &mut Client<Link>, page: crate::Page, navigation: u64) -> Checked<Poll> {
    if *client.session.phase() != Phase::Active {
        return Err("not active");
    }
    let (session, link) = client.split_mut();
    let r = match link {
        Link::Named(r) => r,
        #[cfg(not(feature = "candidate"))]
        Link::Memory(_) => return Ok(Poll::Memory),
    };
    if let Some(done) = r.completed.take() {
        return Ok(done.deliver(session, page, navigation));
    }
    if r.pending.is_some() || r.queued.is_empty() {
        match r.channel.take()? {
            None => return Ok(Poll::Wait(r.channel.handle())),
            Some(Wire::Desktop(event)) if r.pending.is_some() && r.queued.len() < 64 => {
                r.queued.push_back(Err(event));
                return Ok(Poll::Progress);
            }
            Some(Wire::Desktop(event)) => return Ok(Poll::Desktop(event)),
            Some(Wire::Wake { sequence, target }) => {
                r.enqueue(sequence, target)?;
                if r.pending.is_some() {
                    return Ok(Poll::Progress);
                }
            }
            Some(Wire::Snapshot(s)) => {
                return Ok(Poll::Snapshot(adopt_read(session, &mut r.pending, s)?));
            }
            Some(msg) => {
                let p = r.pending.take().ok_or("unsolicited response")?;
                return Ok(Completion::settle(session, p, msg)?.deliver(session, page, navigation));
            }
        }
    }
    wake(client)
}
pub async fn leave(client: &mut Client<Link>, draft: Option<TileOrder>) -> Checked<()> {
    finish_read(client).await?;
    if draft.is_none() && !client.session.holds_page() {
        return Ok(());
    }
    let r = client.session.begin_return(false, draft)?;
    let Wire::Released(ack, plugin) = request(client, Wire::ReleasePage(r)).await? else {
        return Err("release not acknowledged");
    };
    client.session.returned(ack)?;
    client.session.reacquire(plugin)
}
pub async fn finish(
    client: &mut Client<Link>,
    draft: Option<TileOrder>,
) -> Checked<Option<Target>> {
    finish_read(client).await?;
    let sequence = client.session.sequence();
    let r = client.session.begin_return(true, draft)?;
    let Wire::Draining(ack) = request(client, Wire::Drain(r)).await? else {
        return Err("drain not acknowledged");
    };
    client.session.returned(ack)?;
    let reply = request(client, Wire::CommitExit(sequence)).await?;
    let seen = client.transport_mut().remote().map_or(sequence, |r| r.seen);
    match reply {
        Wire::ExitAck(s, Outcome::Detached) if s == sequence && seen == s => {
            client.session.finish_exit()?;
            Ok(None)
        }
        Wire::Resume(s, plugin) if s.resumes(seen, sequence) => {
            // Only the latest target is visible, but account for every intervening sequence.
            let mut deferred = VecDeque::new();
            while client.session.sequence() < s {
                if let Poll::Desktop(event) = wake(client)? {
                    deferred.push_back(Err(event));
                }
            }
            if let Some(remote) = client.transport_mut().remote() {
                deferred.append(&mut remote.queued);
                remote.queued = deferred;
            }
            client.session.reacquire(plugin)?;
            Ok(Some(client.session.target()))
        }
        _ => Err("invalid exit acknowledgment"),
    }
}

#[cfg(feature = "candidate")]
pub async fn presented(client: &mut Client<Link>, seq: WakeSequence) -> Checked<()> {
    finish_read(client).await?;
    match request(client, Wire::Presented(seq)).await? {
        Wire::Presented(s) if s == seq => Ok(()),
        _ => Err("presentation receipt mismatch"),
    }
}
#[cfg(feature = "candidate")]
pub async fn query_startup(client: &mut Client<Link>) -> Checked<()> {
    finish_read(client).await?;
    match request(client, Wire::StartupQuery).await? {
        Wire::StartupChecked => Ok(()),
        _ => Err("startup receipt mismatch"),
    }
}

pub async fn tray_done(client: &mut Client<Link>, ok: bool) -> Checked<()> {
    finish_read(client).await?;
    match request(client, Wire::TrayDone(ok)).await? {
        Wire::TrayDone(v) if v == ok => Ok(()),
        _ => Err("tray receipt mismatch"),
    }
}

#[test]
fn navigation_requires_same_lease_revision_and_visit() {
    let lease = OperationLease {
        generation: SessionGeneration(9),
        serial: 5,
    };
    let page = crate::Page::Tuning;
    let mut s = SimHost::isolated(0, lease).unwrap().current().clone();
    for read in [
        Read::Catalogue,
        Read::Icc,
        Read::Tuning(false),
        Read::Tuning(true),
        Read::Power,
        Read::Update,
        #[cfg(not(feature = "candidate"))]
        Read::Plugins(0),
    ] {
        let mut p = Pending {
            lease,
            revision: s.revision,
            navigation: 2,
            page,
            read,
            topology: Topology::from(&s),
        };
        let old = s.revision;
        s.percent = if s.percent == Some(80) {
            Some(60)
        } else {
            Some(80)
        };
        s.revision.0 += 1;
        p.migrate(lease, old, &s);
        assert_eq!(p.revision, s.revision);
        assert!(p.current(lease, &s, page, 2));
        assert!(!p.current(lease, &s, crate::Page::Power, 2));
        assert!(!p.current(lease, &s, page, 4));
        assert!(!p.current(OperationLease { serial: 6, ..lease }, &s, page, 2));
        assert!(!p.current(
            OperationLease {
                generation: SessionGeneration(10),
                ..lease
            },
            &s,
            page,
            2
        ));
        for field in 0..4 {
            let mut changed = s.clone();
            changed.revision.0 += 1;
            match field {
                0 => changed.profile += 1,
                1 => {
                    changed.fans = if s.fans == FanTopology::Single {
                        FanTopology::Dual
                    } else {
                        FanTopology::Single
                    }
                }
                2 => changed.prefs.running_gpu += 1,
                _ => changed.switching.epoch += 1,
            }
            p.migrate(lease, s.revision, &changed);
            assert_eq!(p.revision, s.revision);
            assert!(!p.current(lease, &changed, page, 2));
        }
    }
}

#[cfg(all(test, not(feature = "candidate")))]
#[test]
fn foreground_settlement_delivers_once_to_same_visit_only() {
    let lease = OperationLease {
        generation: SessionGeneration(1),
        serial: 1,
    };
    use crate::Page;
    for (page, read, kind, visit) in [
        (Page::Tuning, Read::Catalogue, PageKind::Tuning, 1),
        (Page::Tuning, Read::Catalogue, PageKind::Tuning, 3),
        (Page::Plugins, Read::Plugins(0), PageKind::Plugins, 1),
        (Page::Plugins, Read::Plugins(0), PageKind::Plugins, 3),
    ] {
        let mut host = SimHost::isolated(0, lease).unwrap();
        let seq = WakeSequence(1);
        let mut session = Session::attach(
            &host.attached(Target::Full, seq).unwrap(),
            lease,
            SessionGeneration(0),
        )
        .unwrap();
        let p = Pending {
            lease,
            revision: session.snapshot().revision,
            navigation: 1,
            page,
            read,
            topology: Topology::from(session.snapshot()),
        };
        let req = session.request_page(kind, 0).unwrap();
        let msg = host.dispatch(lease, seq, Wire::PageRequest(req)).unwrap();
        let mut completed = Some(Box::new(Completion::settle(&mut session, p, msg).unwrap()));
        let before = session.snapshot().revision;
        let bytes = session.request(Command::Brightness(50)).unwrap();
        let response = host.exchange(&bytes).unwrap();
        session.settle(&response).unwrap();
        assert!(session.snapshot().revision > before);
        let delivery = completed.take().unwrap().deliver(&session, page, visit);
        assert!(completed.is_none());
        match (read, visit) {
            (_, 3) => assert!(matches!(delivery, Poll::Loaded(r, None) if r == read)),
            (Read::Plugins(_), _) => assert!(matches!(delivery, Poll::RestartPlugins)),
            _ => assert!(matches!(
                delivery,
                Poll::Loaded(Read::Catalogue, Some(Loaded::Page(PagePayload::Tuning(_))))
            )),
        }
    }
}

#[cfg(all(test, not(feature = "candidate")))]
#[test]
fn adopted_snapshot_migrates_only_a_verified_in_flight_revision() {
    let lease = OperationLease {
        generation: SessionGeneration(1),
        serial: 1,
    };
    let mut host = SimHost::isolated(0, lease).unwrap();
    let page = crate::Page::Tuning;
    let mut session = Session::attach(
        &host.attached(Target::Full, WakeSequence(1)).unwrap(),
        lease,
        SessionGeneration(0),
    )
    .unwrap();
    let mut p = Some(Pending {
        lease,
        revision: session.snapshot().revision,
        navigation: 1,
        page,
        read: Read::Tuning(false),
        topology: Topology::from(session.snapshot()),
    });
    let req = session.request(Command::ReadTuningAuto).unwrap();
    let reply = host.exchange(&req).unwrap();
    let receipt = Frame::<Receipt>::decode(&reply, lease, REPLY_LIMIT)
        .unwrap()
        .payload;
    let mut bad = host.current().clone();
    bad.revision = session.snapshot().revision;
    assert!(adopt_read(&mut session, &mut p, bad).is_err());
    assert_eq!(p.unwrap().revision, session.snapshot().revision);
    assert!(!adopt_read(&mut session, &mut p, host.current().clone()).unwrap());
    let c = Completion::settle(&mut session, p.unwrap(), Wire::Receipt(receipt)).unwrap();
    assert!(matches!(
        c.deliver(&session, page, 1),
        Poll::Loaded(Read::Tuning(false), Some(Loaded::Reply(_)))
    ));
}

//! Inert until the caller provides an authenticated endpoint and an owner.
//! Installed roles are rejected by the candidate entry point.
use crate::{
    audit::{Audit, Op, Status},
    cli::{self, Entry},
    drain::Drain,
    pairing,
};
use hardware_adapter::{HardwareAdapter, HardwareCore};
use openme_core_domain::{
    resident::{ModeKey, Policy, PowerEvent, Press, SettingsNavigation, Settlement},
    Backend, Core,
};
use openme_protocol::{wire::*, *};
mod maintenance;
mod power_events;
mod telemetry;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    Tray(Revision),
    Osd(usize, ResidentPrefs),
    TurboOsd(openme_model::TurboSubmode),
    TestOsd,
    Feature(&'static str, bool),
    PanelClosed,
    StopAccepting,
    Cleanup,
    Released,
}
impl Event {
    fn confirmed_by(self, reply: &Wire) -> bool {
        let Wire::Receipt(r) = reply else {
            return false;
        };
        if matches!(self, Self::Osd(3, _)) {
            r.outcome == Outcome::ReadbackConfirmed
                && !r
                    .result_facts
                    .as_ref()
                    .and_then(|f| f.tuning.as_ref())
                    .is_some_and(|t| t.clocks.incomplete())
                && r.snapshot.as_ref().is_some_and(|s| s.mode == 3)
        } else {
            r.outcome.accepted()
        }
    }
}
// Transport faults can retire one panel. All other errors default to fatal:
// in particular a failed device transaction must never be treated as a lost pipe.
#[derive(Debug, PartialEq)]
pub enum PanelError {
    Peer(&'static str),
    Fatal(&'static str),
}
impl From<&'static str> for PanelError {
    fn from(reason: &'static str) -> Self {
        Self::Fatal(reason)
    }
}
impl From<DomainError> for PanelError {
    fn from(error: DomainError) -> Self {
        match error {
            DomainError::Peer(reason) => Self::Peer(reason),
            DomainError::Fatal(reason) => Self::Fatal(reason),
        }
    }
}
pub type PanelResult = Result<(), PanelError>;

pub(crate) fn earliest<const N: usize>(
    now: std::time::Instant,
    relative: Option<u32>,
    deadlines: [Option<std::time::Instant>; N],
) -> Option<u32> {
    // Reserve INFINITE for a genuinely idle host, round finite waits up.
    deadlines
        .into_iter()
        .flatten()
        .map(|at| {
            at.saturating_duration_since(now)
                .as_nanos()
                .div_ceil(1_000_000)
                .min(u128::from(u32::MAX - 1)) as u32
        })
        .chain(relative)
        .min()
}

pub trait System {
    fn ac_online(&self) -> Option<bool> {
        None
    }
    fn screen_pending(&self) -> bool {
        false
    }
    fn begin_open(&mut self, _target: OpenTarget) -> bool {
        false
    }
    fn poll_open(&mut self) -> Option<OpenResult> {
        Some(OpenResult::Failed)
    }
    fn update_preparing(&self) -> bool {
        false
    }
    fn update_active(&self) -> bool {
        false
    }
    fn repair_active(&self) -> bool {
        false
    }
    fn join_repair(&mut self) -> Option<RepairState> {
        None
    }
    fn query_startup(&mut self) -> Option<bool> {
        None
    }
    fn repair(&mut self, _request: Option<(Revision, PowerSnapshot)>) -> RepairState {
        RepairState::Idle
    }
    fn community(&mut self, _op: CommunityOp) -> Community {
        Community::default()
    }
    fn discard_panel(&mut self);
    fn send(&mut self, bytes: &[u8]) -> Checked<()>;
    fn event(&mut self, e: Event);
    fn installer(&mut self) -> bool;
}
#[derive(PartialEq)]
enum Phase {
    Idle,
    Hello,
    Panel,
    Draining,
    Closed,
}
pub struct Runtime<B: Backend, S: System> {
    telemetry: telemetry::Hover,
    core: Option<Core<B>>,
    pub(crate) sys: S,
    drain: Drain,
    lease: OperationLease,
    phase: Phase,
    rotate_idle: bool,
    wake: WakeSequence,
    first_wake: WakeSequence,
    presented: Option<WakeSequence>,
    settings: SettingsNavigation,
    target: Target,
    keys: ModeKey,
    policy: Policy,
    update: bool,
    stopping: bool,
    pub(crate) fence: crate::tray::SessionFence,
    session_stamp: usize,
    last_office: Option<(bool, bool)>,
    storage_offer: Option<(Revision, u64)>,
    opening: Option<OpenTarget>,
    pub(crate) display: Option<crate::platform::lcd::Shared>,
    pub(crate) gpu: Option<crate::platform::gpu::Shared>,
    audit: Option<Audit>,
    pub(crate) diagnostics: crate::diagnostics::Diagnostics,
    pending_op: Option<Op>,
    pending_gpu: bool,
    pending_write: Option<openme_core_domain::PendingDisplay>,
    brightness_pending: bool,
    charge_pending: bool,
    charge_plug_seen: bool,
    rates_due: Option<std::time::Instant>,
    power_stable_at: Option<std::time::Instant>,
    sleep_mode: Option<(usize, bool)>,
    wake_due: Option<std::time::Instant>,
    reread_level: bool,
    sleeping: bool,
    pub(crate) tray_pending: bool,
    pub(crate) tray_error: bool,
}
impl<S: System> Runtime<HardwareAdapter, S> {
    /// The store and device binding are acquired by HardwareCore::assemble
    /// inside the factory, only after verification succeeds.
    pub fn start(
        args: &[&str],
        build: &str,
        files: &[(&str, &[u8])],
        lease: OperationLease,
        sys: S,
        make: impl FnOnce(Entry) -> Checked<HardwareCore>,
    ) -> Checked<Self> {
        Self::boot(args, build, files, lease, sys, |entry| {
            make(entry)?.into_domain(lease)
        })
    }
}
impl<B: Backend, S: System> Runtime<B, S> {
    fn boot(
        args: &[&str],
        build: &str,
        files: &[(&str, &[u8])],
        lease: OperationLease,
        sys: S,
        make: impl FnOnce(Entry) -> Checked<Core<B>>,
    ) -> Checked<Self> {
        let entry = cli::parse(args)?;
        if matches!(entry, Entry::Stop | Entry::Inspect(_)) {
            return Err("not a resident entry");
        }
        pairing::verify(build, files)?;
        let core = make(entry)?;
        let target = Activation::Preferred
            .target(core.current().options)
            .ok_or("no wake target")?;
        Ok(Self {
            telemetry: Default::default(),
            diagnostics: crate::diagnostics::Diagnostics::new(build, core.current().options.panel),
            core: Some(core),
            sys,
            drain: Drain::default(),
            lease,
            phase: Phase::Idle,
            wake: WakeSequence(0),
            first_wake: WakeSequence(0),
            presented: None,
            settings: SettingsNavigation::default(),
            target,
            rotate_idle: false,
            keys: ModeKey::default(),
            policy: Policy::default(),
            update: false,
            stopping: false,
            fence: Default::default(),
            session_stamp: 0,
            last_office: None,
            storage_offer: None,
            opening: None,
            display: None,
            gpu: None,
            audit: None,
            pending_op: None,
            pending_gpu: false,
            pending_write: None,
            brightness_pending: false,
            charge_pending: false,
            charge_plug_seen: false,
            rates_due: None,
            power_stable_at: None,
            sleep_mode: None,
            wake_due: None,
            reread_level: false,
            sleeping: false,
            tray_pending: false,
            tray_error: false,
        })
    }
    pub(crate) fn enable_audit(&mut self, mut audit: Audit) {
        audit.record(Op::Boot, Status::Ok);
        if let Ok(s) = self.current() {
            if s.lighting.white() {
                audit.record(Op::KeyboardWhite, Status::Ok);
            } else if s.lighting.keyboard == openme_model::KeyboardCapability::SingleZone {
                audit.record(Op::KeyboardSingleZone, Status::Ok);
            }
            if s.toggle_caps[2] {
                audit.record(Op::KeyboardFnLock, Status::Ok);
            }
            if s.declarative {
                audit.record(
                    Op::DeclarativePanel,
                    if s.lighting.white()
                        || s.toggle_caps[2]
                        || !s.mode_unknown()
                        || s.panel_route.is_some()
                    {
                        Status::Ok
                    } else {
                        Status::ReadOnly
                    },
                );
                self.audit = Some(audit);
                return;
            }
            if s.fans == FanTopology::Unknown {
                audit.record(Op::FanDetection, Status::Unknown);
            }
            if s.switching.status == openme_protocol::GpuStatus::PanelOnly {
                audit.record(Op::GpuDetection, Status::ReadOnly);
            } else if !s.switching.status.confirmed() {
                audit.record(Op::GpuDetection, Status::Unknown);
            }
            if s.brightness < 0 {
                audit.record(Op::Brightness, Status::Unknown);
            }
            if s.prefs.filter {
                audit.record(Op::Color, Status::Applied);
            } else if s.color_status.matrix == openme_model::ColorStage::Unconfirmed {
                audit.record(Op::Color, Status::Unknown);
            }
        }
        self.audit = Some(audit);
    }
    pub(crate) fn record(&mut self, op: Op, status: Status) {
        self.diagnostics.record(op, status);
        if let Some(audit) = &mut self.audit {
            audit.record(op, status);
        }
    }
    fn core(&mut self) -> Checked<&mut Core<B>> {
        self.core.as_mut().ok_or("host closed")
    }
    pub fn current(&self) -> Checked<&Snapshot> {
        Ok(self.core.as_ref().ok_or("host closed")?.current())
    }
    fn emit(&mut self, msg: Wire) -> PanelResult {
        let bytes = msg.bytes(self.lease)?;
        self.sys.send(&bytes).map_err(PanelError::Peer)
    }
    // All platform paths (including writes initiated by tray, wake and stop)
    // use this boundary. Failure never retries the request or acknowledges it.
    pub(crate) fn panel(&mut self, action: impl FnOnce(&mut Self) -> PanelResult) -> Checked<()> {
        match action(self) {
            Ok(()) => Ok(()),
            Err(PanelError::Fatal(reason)) => {
                self.record(Op::Panel, Status::Fatal);
                Err(reason)
            }
            Err(PanelError::Peer(reason)) => self.disconnect(reason),
        }
    }
    pub(crate) fn disconnect(&mut self, reason: &'static str) -> Checked<()> {
        eprintln!("Panel disconnected: {reason}; unacknowledged results unknown; no replay");
        if self.awaiting_frame() {
            self.record(Op::Panel, Status::PeerDisconnect);
        }
        // Revoke first: reaping a hung child may take seconds. Never defer
        // trial restoration until after that wait or route a late reply.
        self.cancel_display()?;
        let result = self.retire_panel();
        self.sys.discard_panel();
        self.record(
            Op::Disconnect,
            if result.is_ok() {
                Status::PeerDisconnect
            } else {
                Status::Fatal
            },
        );
        result
    }
    fn retire_panel(&mut self) -> Checked<()> {
        if !self.drain.panel_settled() {
            return Err("unsettled panel transaction");
        }
        match self.phase {
            Phase::Idle => return Ok(()),
            Phase::Closed => return Err("host closed"),
            Phase::Hello | Phase::Panel | Phase::Draining => (),
        }
        let trial = self.current()?.trial.is_some();
        self.core()?.revoke()?;
        if trial {
            self.after_rate();
        }
        self.panel_closed();
        Ok(())
    }
    fn panel_closed(&mut self) {
        self.opening = None;
        self.storage_offer = None;
        self.phase = Phase::Idle;
        self.tray_error |= self.tray_pending;
        self.tray_pending = false;
        self.settings.cancel();
        self.presented = None;
        self.rotate_idle = true;
        self.sys.event(Event::PanelClosed);
    }
    pub(crate) fn idle(&self) -> bool {
        self.phase == Phase::Idle
    }
    pub fn next_lease(&self) -> Checked<OperationLease> {
        Ok(OperationLease {
            serial: self.lease.serial.checked_add(1).ok_or("lease exhausted")?,
            generation: SessionGeneration(
                self.lease
                    .generation
                    .0
                    .checked_add(1)
                    .ok_or("generation exhausted")?,
            ),
        })
    }
    pub fn attach(
        &mut self,
        next: OperationLease,
        seq: WakeSequence,
        target: Target,
    ) -> Checked<()> {
        if self.stopping || self.phase != Phase::Idle || seq <= self.wake {
            return Err("not accepting a session");
        }
        if self.pending_gpu {
            self.cancel_display()?;
        }
        self.core()?.rotate(next)?;
        self.rotate_idle = false;
        self.lease = next;
        self.target = target;
        self.wake = seq;
        self.first_wake = seq;
        self.presented = None;
        self.phase = Phase::Hello;
        if self.brightness_pending && !self.sleeping && !self.released() {
            self.brightness_pending = !self.core()?.refresh_brightness()?;
        }
        Ok(())
    }
    pub(crate) fn connecting(&self) -> bool {
        self.phase == Phase::Hello
    }
    pub(crate) fn awaiting_frame(&self) -> bool {
        !self.idle() && self.presented.is_none() && !self.stopping
    }
    pub(crate) fn open_result(&self, expired: bool) -> Option<bool> {
        if self.stopping || self.idle() || expired {
            Some(false)
        } else if self.phase == Phase::Panel && self.presented == Some(self.wake) {
            Some(true)
        } else {
            None
        }
    }
    // Wake protects the intent across Drain/CommitExit. During Hello the
    // initial reveal itself will unlock delivery, even for a Mini launch.
    pub(crate) fn request_settings(&mut self) -> Option<Activation> {
        if self.stopping {
            return None;
        }
        self.settings.request(self.connecting())
    }
    pub(crate) fn flush_settings(&mut self) -> PanelResult {
        if self.idle() || self.stopping {
            self.settings.cancel();
        } else if let Some(event) = self
            .settings
            .take(self.open_result(false) == Some(true), self.tray_pending)
        {
            self.desktop(event)?;
        }
        Ok(())
    }
    pub fn wake(&mut self, next: WakeSequence, target: Target) -> PanelResult {
        if self.stopping || !matches!(self.phase, Phase::Panel | Phase::Draining) {
            return Err(PanelError::Peer("panel not connected"));
        }
        self.wake.observe(next)?;
        self.target = target;
        self.emit(Wire::Wake {
            sequence: next,
            target,
        })
    }

    fn released(&self) -> bool {
        self.core.as_ref().is_some_and(|c| c.current().released())
    }
    fn exit_trace(&self, kind: diagnostics::ExitKind) -> diagnostics::ExitTrace {
        let active = self
            .current()
            .ok()
            .filter(|s| !s.declarative && !s.released());
        diagnostics::ExitTrace {
            kind,
            sleep_office_enabled: active.and_then(|s| s.power.supply[3].enabled),
            last_sleep_office_attempted: self.last_office.map(|v| v.0),
            last_sleep_office_confirmed: self
                .last_office
                .and_then(|(attempted, ok)| attempted.then_some(ok)),
            ap_owned_before: active
                .and_then(|_| self.audit.as_ref())
                .and_then(|a| a.native.try_borrow().ok().map(|t| t.ap_exist_owned)),
            return_key_called: false,
            shutdown_recorded: false,
        }
    }
    pub(crate) fn sync_session(&mut self) {
        use diagnostics::ExitKind::*;
        let stamp = self.fence.stamp();
        if stamp == self.session_stamp {
            return;
        }
        self.session_stamp = stamp;
        self.telemetry = Default::default();
        // A complete query/cancel cycle can pass while the actor is busy.
        // Drop old policy work even if we missed the frozen interval.
        self.keys.clear_pending();
        self.charge_pending = false;
        self.rates_due = None;
        self.power_stable_at = None;
        self.wake_due = None;
        self.sleep_mode = None;
        self.reread_level = false;
        let kind = if self.fence.ended() {
            EndSession
        } else if self.fence.stopped() {
            Stop
        } else if self.fence.frozen() {
            Query
        } else {
            Cancelled
        };
        self.record(Op::Exit(self.exit_trace(kind)), Status::ReadOnly);
    }
    fn writes_frozen(&self) -> bool {
        self.stopping || !self.fence.accepts(self.session_stamp)
    }
    fn preparing_blocks(&self, command: &Command) -> bool {
        // Existing trials must remain confirmable and reversible while the helper waits.
        self.writes_frozen()
            || self.sys.update_preparing()
                && !matches!(
                    command,
                    Command::ConfirmRefresh { .. } | Command::RestoreRefresh { .. }
                )
    }
    fn control_blocked(&self) -> bool {
        self.sys.update_active() || self.update_conflict()
    }
    pub(crate) fn update_conflict(&self) -> bool {
        self.sleeping
            || self.wake_due.is_some()
            || self.writes_frozen()
            || self.update
            || self.sys.repair_active()
            || self.sys.screen_pending()
            || self.charge_pending
            || self.pending_write.is_some()
            || self.gpu_busy()
            || self.gpu.as_ref().is_some_and(|s| s.borrow().unsettled())
            || self.display.as_ref().is_some_and(|s| {
                let slot = s.borrow();
                slot.busy() || slot.write_ready() || slot.read_ready()
            })
            || self.core.as_ref().is_none_or(|c| {
                c.display_reserved()
                    || c.charge_deadline().is_some()
                    || c.current().trial.is_some()
                    || c.tuning_uncertain()
            })
    }
    fn clear_control_queue(&mut self) {
        if let Some(gpu) = &self.gpu {
            gpu.borrow_mut().withdraw();
        }
        self.keys.clear_pending();
        self.sleep_mode = None;
        self.wake_due = None;
        self.power_stable_at = None;
        self.charge_pending = false;
        self.rates_due = None;
        self.brightness_pending = false;
        self.reread_level = false;
        self.telemetry = Default::default();
    }
    fn dispatch(&mut self, mut msg: Wire) -> DomainResult<Wire> {
        if let Wire::SamplingPlan(p) = msg {
            let lease = self.lease;
            let reply = self.core()?.plan_board(lease, p)?;
            if let Wire::Board(frame) = &reply {
                self.diagnostics.probes.remember(frame);
                if self.current()?.options.resident.live {
                    self.telemetry.remember(*frame);
                }
            }
            return Ok(reply);
        }
        let lease = self.lease;
        let wake = WakeSequence(self.wake.0.max(1));
        // Observe the original request before silent preparation becomes Mode(2).
        // This Windows observation is never a power grant for the EC transaction.
        let requested = match &msg {
            Wire::Request(r) => match r.command {
                Command::Mode(n @ 0..=2) => Some(n as u8),
                Command::TurboSubmode { .. } | Command::PrepareCustomTurbo => Some(2),
                Command::ApplyCpuFans { .. } | Command::ApplyTuning(_) => Some(3),
                _ => None,
            },
            _ => None,
        };
        if let Some(target) = requested {
            self.diagnostics.probes.last_mode_request = Some(diagnostics::ModeRequest {
                rel_ms: self.diagnostics.elapsed_ms(),
                target,
                ac_online: self.sys.ac_online(),
                outcome: diagnostics::ResultCode::Failed,
            });
        }
        let handoff =
            matches!(&msg, Wire::Request(r) if matches!(r.command, Command::Hardware { .. }));
        let crossed = matches!(&msg, Wire::Request(r) if self.core.as_ref().is_some_and(|c| c.display_race(r.revision)));
        if !crossed
            && ((handoff && self.control_blocked())
                || matches!(&msg, Wire::Request(r) if self.preparing_blocks(&r.command) || self.repair_blocks(&r.command)))
        {
            let Wire::Request(r) = msg else {
                unreachable!()
            };
            let op = Op::command(&r.command);
            let mut reply = self.core()?.busy_operation(lease, r)?;
            if handoff {
                reply.message = Some("仍有设备操作或保护待确认，请完成后重试".into());
            }
            self.record(op, Status::Busy);
            if requested.is_some() {
                if let Some(last) = &mut self.diagnostics.probes.last_mode_request {
                    last.outcome = diagnostics::ResultCode::Busy;
                }
            }
            return Ok(Wire::Receipt(reply));
        }
        // Capture intent before silent turbo preparation becomes Mode(2).
        let leaving_custom = matches!(&msg, Wire::Request(r) if matches!(r.command, Command::Mode(0..=2) | Command::TurboSubmode { .. }))
            && self.current()?.mode == 3
            && !self.sleeping;
        let notice = match &mut msg {
            Wire::Request(r) => match r.command {
                Command::TestOsd => Some(Event::TestOsd),
                Command::PrepareCustomTurbo
                    if !self.current()?.declarative && !self.current()?.tuning_read_only() =>
                {
                    // Keep the request id, revision, mode audit and tray update.
                    if !self.current()?.turbo_submode.supported && !self.current()?.linked_fans_only
                    {
                        r.command = Command::Mode(2);
                    }
                    None
                }
                Command::ApplyCpuFans { .. } => {
                    Some(Event::Osd(3, self.current()?.options.resident))
                }
                Command::Mode(i @ 0..=2) => Some(Event::Osd(i, self.current()?.options.resident)),
                Command::TurboSubmode { .. } => {
                    Some(Event::Osd(2, self.current()?.options.resident))
                }
                Command::Toggle(i @ (0..=4 | 6 | 7)) => Some(Event::Feature(
                    [
                        "touchpad",
                        "win_key",
                        "fn_lock",
                        "camera",
                        "mic",
                        "",
                        "fan_boost",
                        "keep_awake",
                    ][i],
                    !self.current()?.toggles[i],
                )),
                _ => None,
            },
            _ => None,
        };
        let transaction = matches!(msg, Wire::Request(_) | Wire::PageRequest(_));
        if transaction {
            self.drain.accept(self.drain.reserve()?)?;
        }
        let trial = self.current()?.trial.is_some();
        let low = self.current()?.low;
        let finish = matches!(&msg,Wire::Request(r) if r.command.finish_trial());
        let op = match &msg {
            Wire::Request(r) => Some(Op::command(&r.command)),
            _ => None,
        };
        let mode = matches!(&msg, Wire::Request(r) if matches!(r.command, Command::Mode(0..=2) | Command::TurboSubmode { .. } | Command::PrepareCustomTurbo));
        let overrides_wake = matches!(&msg, Wire::Request(r) if matches!(r.command,
            Command::Mode(_) | Command::TurboSubmode { .. } | Command::PrepareCustomTurbo | Command::ApplyCpuFans { .. } | Command::Manage { .. }
            | Command::Toggle(6) | Command::ApplyTuning(_)));
        let diagnostics = &self.diagnostics;
        let audit = self.audit.as_ref();
        let core = self.core.as_mut().ok_or("host closed")?;
        let sys = &self.sys;
        let mut result = core.dispatch_with_diagnostics(lease, wake, msg, |snapshot, part| {
            diagnostics.page_on_power(snapshot, part, audit, sys.ac_online())
        });
        if let (Some(_), Ok(Wire::Receipt(r)), Some(last)) = (
            requested,
            &result,
            &mut self.diagnostics.probes.last_mode_request,
        ) {
            last.outcome = crate::diagnostics::event(0, Op::Mode, r.outcome.into(), 0).outcome;
        }
        if matches!(result, Ok(Wire::Receipt(_))) {
            self.diagnostics.configure(core.current().options.panel);
            if handoff && matches!(&result,Ok(Wire::Receipt(r)) if r.snapshot.is_some()) {
                self.diagnostics.probes = Default::default();
            }
        }
        if overrides_wake
            && matches!(&result, Ok(Wire::Receipt(r)) if matches!(r.outcome,
            Outcome::ReadbackConfirmed | Outcome::ConfigurationSaved | Outcome::Unknown))
        {
            self.cancel_wake();
        }
        // Settle on the same owner before publishing the mode or ending the
        // transaction. Silent preparation may only use an already awake GPU.
        if let Ok(Wire::Receipt(r)) = &mut result {
            let main_confirmed = r.outcome == Outcome::ReadbackConfirmed
                || (r.outcome == Outcome::Unknown
                    && r.snapshot.as_ref().is_some_and(|s| {
                        s.mode == 2 && !s.mode_pending && s.turbo_submode.pending
                    }));
            if mode && main_confirmed && self.core()?.owns_clocks() {
                let restored = self.restore_clocks(leaving_custom);
                if !restored || r.message.is_none() {
                    r.message = Some(
                        if restored {
                            "频偏已恢复"
                        } else {
                            "频偏恢复未确认"
                        }
                        .into(),
                    );
                }
            }
        }
        if transaction {
            self.drain.settled()?;
        }
        if let Some(op) = op {
            match &result {
                Ok(Wire::Receipt(r)) => {
                    let clocks = r
                        .result_facts
                        .as_ref()
                        .and_then(|f| f.tuning.as_ref())
                        .map(|t| t.clocks)
                        .unwrap_or(ClockResult::Idle);
                    self.record(
                        op,
                        if clocks.incomplete() {
                            Status::Unknown
                        } else {
                            r.outcome.into()
                        },
                    );
                    if let Some(b) = r.tuning {
                        let status = match b.sample {
                            Ok(o) if o.gpu_power_ready => Status::Confirmed,
                            Ok(o) if o.cached_gpu() => Status::Cached,
                            Ok(o) if o.editor_gpu().is_some() => Status::ReadOnly,
                            _ => Status::Unknown,
                        };
                        self.record(Op::GpuEditor, status);
                    }
                    if let Some(t) = r.result_facts.as_ref().and_then(|f| f.tuning.as_ref()) {
                        if r.outcome == Outcome::ReadbackConfirmed {
                            self.record(
                                Op::GpuPowerApply,
                                if t.gpu_power == GpuPower::Keep {
                                    Status::Skipped
                                } else {
                                    Status::Confirmed
                                },
                            );
                        }
                        if let Some(stage) = t.failed_stage {
                            use TuningStage::*;
                            self.record(
                                match stage {
                                    Seed => Op::TuneSeed,
                                    Mode => Op::TuneMode,
                                    Fans => Op::TuneFans,
                                    Cpu => Op::TuneCpu,
                                    Thermal => Op::TuneThermal,
                                    Ramp => Op::TuneRamp,
                                    Gpu => Op::TuneGpu,
                                    Trigger => Op::TuneTrigger,
                                    Verify => Op::TuneVerify,
                                },
                                Status::Unknown,
                            );
                        }
                        if t.recovery != 0 {
                            self.record(
                                Op::CoolingRecovery,
                                if t.recovery == 1 {
                                    Status::Confirmed
                                } else {
                                    Status::Unknown
                                },
                            );
                        }
                    }
                }
                Err(DomainError::Fatal(_)) => self.record(op, Status::Fatal),
                _ => {}
            }
        }
        let reply = result?;
        if handoff
            && matches!(&reply, Wire::Receipt(r) if r.snapshot.is_some() && (r.outcome == Outcome::ReadbackConfirmed || self.released()))
        {
            self.clear_control_queue();
        }
        if finish || (trial && self.current()?.trial.is_none()) {
            self.after_rate();
        }
        if low != self.current()?.low {
            self.schedule_rates();
        }
        if let Some(event) = notice {
            if self.current()?.toggles[5] && event.confirmed_by(&reply) {
                let event = match (event, self.current()?.turbo_submode.active) {
                    (Event::Osd(2, _), Some(v)) => Event::TurboOsd(v),
                    _ => event,
                };
                self.sys.event(event)
            }
        }
        match &reply {
            Wire::Released(a, _) | Wire::Draining(a) => {
                let r = &a.returned.release;
                self.drain.close_panel(Resources {
                    sampling: r.stopped_sampling,
                    trial: r.return_trial.clone(),
                    plugin: r.revoke_plugin,
                    draft: r.draft.clone(),
                    tail: r.unknown,
                })?;
                self.drain.returned(r)?;
                use openme_protocol::diagnostics::{Activity, ResultCode};
                self.diagnostics.trace(
                    if matches!(reply, Wire::Draining(_)) {
                        Activity::Drain
                    } else {
                        Activity::Release
                    },
                    ResultCode::Ok,
                );
                if matches!(reply, Wire::Draining(_)) {
                    self.phase = Phase::Draining;
                }
            }
            Wire::Resume(..) => self.phase = Phase::Panel,
            Wire::ExitAck(..) => self.panel_closed(),
            Wire::Receipt(r) if r.snapshot.is_some() => {
                self.sys.event(Event::Tray(self.current()?.revision))
            }
            _ => {}
        }
        Ok(reply)
    }
    pub(crate) fn poll_open(&mut self) -> PanelResult {
        if let Some(target) = self.opening {
            if let Some(result) = self.sys.poll_open() {
                self.opening = None;
                self.emit(Wire::Opened(target, result))?;
            }
        }
        Ok(())
    }
    pub fn receive(&mut self, bytes: &[u8]) -> PanelResult {
        if self.opening.is_some() {
            return Err(PanelError::Peer("overlapping open request"));
        }
        if self.pending_write.is_some() {
            return Err(PanelError::Peer("overlapping panel request"));
        }
        let wire = Wire::parse(bytes, self.lease, REQUEST_LIMIT).map_err(PanelError::Peer)?;
        if self.phase == Phase::Hello && matches!(wire, Wire::Hello) {
            let bytes = self
                .core
                .as_ref()
                .ok_or("closed")?
                .attached(self.target, self.wake)?;
            let a = Frame::<Attached>::decode(&bytes, self.lease, REPLY_LIMIT)?.payload;
            self.phase = Phase::Panel;
            self.emit(Wire::Attached(a))?;
            self.record(Op::Attach, Status::Ok);
            if self.stopping {
                self.emit(Wire::Desktop(Desktop::Shutdown))?
            }
            return Ok(());
        }
        if let Wire::Presented(seq) = wire {
            if self.phase != Phase::Panel
                || seq < self.first_wake
                || seq > self.wake
                || self.presented.is_some_and(|last| seq <= last)
            {
                return Err(PanelError::Peer("unexpected presentation"));
            }
            self.emit(Wire::Presented(seq))?;
            if self.presented.replace(seq).is_none() {
                self.record(Op::Panel, Status::Confirmed);
            }
            return Ok(());
        }
        if let Wire::TrayDone(ok) = wire {
            if !self.tray_pending {
                return Err(PanelError::Peer("unexpected tray reply"));
            }
            self.tray_pending = false;
            self.tray_error = !ok;
            return self.emit(Wire::TrayDone(ok));
        }
        if !matches!(self.phase, Phase::Panel | Phase::Draining)
            || (self.stopping
                && !matches!(
                    wire,
                    Wire::ReleasePage(_)
                        | Wire::Drain(_)
                        | Wire::CommitExit(_)
                        | Wire::Community(CommunityOp::Poll)
                        | Wire::Repair(RepairOp::Poll)
                ))
        {
            return Err(PanelError::Peer("inactive panel"));
        }
        if matches!(wire, Wire::StartupQuery) {
            if self.phase != Phase::Panel
                || self.current()?.startup_access == StartupAccess::NotInstalled
            {
                return Err(PanelError::Peer("startup unavailable"));
            }
            // A crossed read may already have settled. Never issue a write.
            if self.current()?.startup_access == StartupAccess::Unconfirmed {
                let observed = self.sys.query_startup();
                if self.core()?.observe_startup(observed)? {
                    self.emit(Wire::Snapshot(self.current()?.clone()))?;
                }
            }
            return self.emit(Wire::StartupChecked);
        }
        if let Wire::Open(target) = wire {
            if self.phase != Phase::Panel
                || self.sleeping
                || self.tray_pending
                || self.update
                || self.sys.repair_active()
                || self.sys.update_active()
                || self.gpu_busy()
                || self.wake_due.is_some()
                || self.current()?.trial.is_some()
                || self.core()?.display_reserved()
                || !self.sys.begin_open(target)
            {
                return self.emit(Wire::Opened(target, OpenResult::Failed));
            }
            self.opening = Some(target);
            return Ok(());
        }
        if let Wire::Storage(op) = wire {
            return self.manage_storage(op);
        }
        // The sample catalogue belongs to the isolated test host only.
        if matches!(&wire, Wire::PageRequest(request) if request.kind == PageKind::Plugins) {
            return Err(PanelError::Peer("isolated plugin catalogue unavailable"));
        }
        if let Wire::NativePlugins(op) = wire {
            return self.manage_native_plugins(op);
        }
        if let Wire::Repair(op) = wire {
            return self.plan_repair(op);
        }
        if let Wire::Community(op) = wire {
            return self.community_request(op);
        }
        // Cover asynchronous brightness and GPU requests before they bypass dispatch.
        if matches!(&wire, Wire::Request(r) if self.preparing_blocks(&r.command)) {
            let Wire::Request(req) = wire else {
                unreachable!()
            };
            let lease = self.lease;
            let reply = self.core()?.busy_operation(lease, req)?;
            return self.emit(Wire::Receipt(reply));
        }
        // A timed-out stage can still be inside firmware. A new panel
        // must not interleave hardware commands until the worker is joined.
        if self.sleeping
            && matches!(&wire,Wire::Request(r) if r.command.display_edit() || matches!(r.command,Command::Panel{..}|Command::PrepareCustomTurbo|Command::ApplyCpuFans{..}|Command::ReadTuning|Command::ReadTuningAuto))
        {
            let Wire::Request(req) = wire else {
                unreachable!()
            };
            let lease = self.lease;
            let reply = self.core()?.busy_operation(lease, req)?;
            return self.emit(Wire::Receipt(reply));
        }
        if self.gpu.as_ref().is_some_and(|g| g.borrow().staging()) {
            if let Wire::Request(r) = &wire {
                if !matches!(r.command, Command::ReadGpu | Command::Brightness(_))
                    && !self.core()?.display_race(r.revision)
                {
                    let Wire::Request(req) = wire else {
                        unreachable!()
                    };
                    let lease = self.lease;
                    let op = Op::command(&req.command);
                    let reply = self.core()?.busy_operation(lease, req)?;
                    self.record(op, reply.outcome.into());
                    return self.emit(Wire::Receipt(reply));
                }
            }
        }
        if let Wire::Request(request) = &wire {
            if matches!(
                request.command,
                Command::ReadGpu | Command::Gpu { .. } | Command::Brightness(_)
            ) && !self.core()?.display_race(request.revision)
                && (self.gpu.is_some() || self.sleeping)
            {
                if matches!(request.command, Command::ReadGpu | Command::Gpu { .. }) {
                    let Wire::Request(r) = wire else {
                        unreachable!()
                    };
                    return self.begin_gpu(r);
                }
                if self.sleeping || self.gpu_busy() {
                    let lease = self.lease;
                    let Wire::Request(r) = wire else {
                        unreachable!()
                    };
                    let reply = self.core()?.busy_display(lease, r)?;
                    self.record(Op::Brightness, reply.outcome.into());
                    return self.emit(Wire::Receipt(reply));
                }
            }
        }
        if let Wire::Request(Request {
            revision,
            command: Command::Brightness(level),
            ..
        }) = &wire
        {
            if let Some(slot) = self.display.clone().filter(|_| {
                !self
                    .core
                    .as_ref()
                    .is_some_and(|c| c.display_race(*revision))
            }) {
                let lease = self.lease;
                let value = *level as u8;
                let Wire::Request(request) = wire else {
                    unreachable!()
                };
                let pending = self.core()?.begin_display(lease, request)?;
                self.drain.accept(self.drain.reserve()?)?;
                self.pending_write = Some(pending);
                if self.writes_frozen() || !slot.borrow_mut().start(Some(value)) {
                    return self.finish_display();
                }
                return Ok(());
            }
        }
        // Full/Mini transitions within the same authenticated UI need no
        // external wake. Core::plan checks the target-specific permission,
        // previous registration, revision, plan ID, profile and lease.
        let startup = matches!(&wire, Wire::Request(r) if matches!(r.command, Command::Preference(Preference::Startup)));
        let reply = self.dispatch(wire)?;
        // Withdraw authority before sending anything, even if the peer has
        // already gone. Preserve receipt ordering for the pending request.
        let withdrawn = startup
            && matches!(&reply, Wire::Receipt(r) if r.outcome == Outcome::ConfigurationSaveFailed)
            && self.core()?.observe_startup(None)?;
        let resumed = matches!(reply, Wire::Resume(..));
        self.emit(reply)?;
        if withdrawn {
            self.emit(Wire::Snapshot(self.current()?.clone()))?;
        }
        if self.brightness_pending
            && !self.writes_frozen()
            && matches!(self.phase, Phase::Panel | Phase::Idle)
        {
            self.refresh_display()?;
        }
        if resumed && self.stopping {
            self.emit(Wire::Desktop(Desktop::Shutdown))?
        }
        Ok(())
    }
    pub fn expire_at(&mut self, now: std::time::Instant) -> Checked<bool> {
        let expired = self.core()?.expire_at(now)?;
        if let Some(audit) = &mut self.audit {
            audit.expire(now);
        }
        if expired {
            self.after_rate();
        }
        Ok(expired)
    }
    pub(crate) fn schedule_charge_sync(&mut self) {
        if self.writes_frozen() || self.current().is_ok_and(|s| s.declarative) || self.released() {
            return;
        }
        self.charge_pending = true;
    }
    fn sync_charge_if_idle(&mut self) -> PanelResult {
        if self.charge_pending && self.rates_ready() {
            // A foreground click may have overtaken a queued supply event.
            // Leave its 2s/7s observation and generation intact.
            if self.core()?.charge_deadline().is_some() {
                self.charge_pending = false;
                return Ok(());
            }
            if self.idle() {
                self.prepare_idle()?
            }
            // Consume before I/O. A failure is not a new resume notification.
            self.charge_pending = false;
            if self.writes_frozen() {
                return Ok(());
            }
            let changed = self.core()?.sync_charge()?;
            self.record(Op::ChargeSync, Status::Ok);
            if changed {
                self.sys.event(Event::Tray(self.current()?.revision));
                if self.phase == Phase::Panel {
                    self.emit(Wire::Snapshot(self.current()?.clone()))?
                }
            }
        }
        Ok(())
    }
    pub(crate) fn schedule_rates(&mut self) {
        if self.display.is_some() {
            self.schedule_policy(std::time::Instant::now(), false);
        }
    }
    // Coalesced topology and LCD completions must not bypass the supply transition.
    fn schedule_policy(&mut self, now: std::time::Instant, supply_changed: bool) {
        if self.released() {
            return;
        }
        if supply_changed {
            self.power_stable_at = Some(now + std::time::Duration::from_millis(450));
        }
        self.rates_due = Some(self.power_stable_at.map_or(now, |at| at.max(now)));
    }
    fn after_rate(&mut self) {
        self.schedule_rates();
        self.reread_level = true;
        if let Ok(snapshot) = self.current() {
            self.sys.event(Event::Tray(snapshot.revision));
        }
    }
    pub(crate) fn gpu_busy(&self) -> bool {
        self.pending_gpu || self.gpu.as_ref().is_some_and(|s| s.borrow().busy())
    }
    fn gpu_available(&self) -> bool {
        self.rates_ready()
            && !self.reread_level
            && !self
                .rates_due
                .is_some_and(|t| t <= std::time::Instant::now())
    }
    pub(crate) fn tray_gpu(&mut self, command: Command) -> PanelResult {
        if self.released() {
            return Ok(());
        }
        if !self.idle()
            || self.gpu_busy()
            || self.preparing_blocks(&command)
            || self.repair_blocks(&command)
        {
            return Ok(());
        }
        if command.balance_before_igpu(self.current()?) {
            let r = self.quick(Quick::Mode(1))?;
            if r.outcome != Outcome::ReadbackConfirmed
                || self.current()?.mode != 1
                || !command.candidate_for(self.current()?)
            {
                return Ok(());
            }
        }
        self.prepare_idle()?;
        let request = Request {
            command,
            revision: self.current()?.revision,
            request_id: RequestId(
                self.core()?
                    .last_id()
                    .0
                    .checked_add(1)
                    .ok_or("id exhausted")?,
            ),
        };
        self.begin_gpu(request)
    }
    fn begin_gpu(&mut self, request: Request) -> PanelResult {
        if !request.command.candidate_for(self.current()?)
            || !matches!(request.command, Command::Gpu { .. } | Command::ReadGpu)
        {
            return Err(PanelError::Peer("unauthorized GPU request"));
        }
        let command = request.command.clone();
        let lease = self.lease;
        if !self.gpu_available()
            || (matches!(command, Command::Gpu { .. })
                && (self.core()?.tuning_uncertain() || self.core()?.owns_clocks()))
        {
            let reply = self.core()?.busy_display(lease, request)?;
            self.record(Op::command(&command), reply.outcome.into());
            if self.idle() {
                crate::platform::report_quick(reply);
                return Ok(());
            }
            return self.emit(Wire::Receipt(reply));
        }
        let pending = self.core()?.begin_display(lease, request)?;
        self.drain.accept(self.drain.reserve()?)?;
        self.pending_write = Some(pending);
        if matches!(command, Command::Gpu { .. }) {
            self.cancel_wake();
        }
        self.pending_gpu = true;
        self.pending_op = Some(Op::command(&command));
        let started = !self.writes_frozen()
            && self
                .gpu
                .as_ref()
                .ok_or("missing GPU slot")?
                .borrow_mut()
                .start(command, self.current()?);
        if !started {
            return self.finish_display();
        }
        Ok(())
    }
    fn rates_ready(&self) -> bool {
        if self.released() {
            return false;
        }
        !self.gpu_busy()
            && !self.writes_frozen()
            && !self.sleeping
            && self.pending_write.is_none()
            && matches!(self.phase, Phase::Panel | Phase::Idle)
            && (self.rotate_idle || self.core.as_ref().is_some_and(|c| !c.display_reserved()))
            && self.display.as_ref().is_some_and(|s| !s.borrow().busy())
    }
    pub fn wait_ms(&self) -> Option<u32> {
        self.wait_ms_at(std::time::Instant::now())
    }
    fn wait_ms_at(&self, now: std::time::Instant) -> Option<u32> {
        let core = self.core.as_ref()?;
        let ready = self.rates_ready();
        // Consuming an initial failed read can uncover a deferred retry after
        // refresh() has already run. Do not sleep until an unrelated message.
        if (self.charge_pending && ready)
            || (self.can_refresh()
                && self
                    .display
                    .as_ref()
                    .is_some_and(|s| s.borrow().needs_refresh()))
        {
            return Some(0);
        }
        earliest(
            now,
            core.wait_ms(),
            [
                core.charge_deadline().filter(|_| ready),
                self.rates_due.filter(|_| ready),
                self.wake_deadline()
                    .filter(|_| ready && !self.mode_changes_blocked()),
                self.audit.as_ref().and_then(Audit::deadline),
                self.telemetry.deadline(),
                self.display.as_ref().and_then(|s| s.borrow().deadline()),
                self.gpu.as_ref().and_then(|s| s.borrow().deadline()),
            ],
        )
    }
    fn can_refresh(&self) -> bool {
        if self.released() {
            return false;
        }
        !self.gpu_busy()
            && !self.writes_frozen()
            && !self.sleeping
            && !self.reread_level
            && (self.rotate_idle || self.core.as_ref().is_some_and(|c| !c.display_reserved()))
            && self.pending_write.is_none()
    }
    pub fn configure_policy(&mut self, p: Policy) {
        self.policy = p;
    }
    fn finish_display(&mut self) -> PanelResult {
        let pending = self
            .pending_write
            .take()
            .ok_or("missing display reservation")?;
        let private = std::mem::take(&mut self.pending_gpu) && self.idle();
        let op = self.pending_op.take().unwrap_or(Op::Brightness);
        let result = self.core()?.complete_display(pending);
        self.drain.settled()?;
        self.record(
            op,
            result.as_ref().map_or(Status::Fatal, |r| r.outcome.into()),
        );
        let receipt = result?;
        // Power/topology changes already queued their own evaluation. A level
        // change alone must not enumerate all display modes.
        if receipt.snapshot.is_some() {
            self.sys.event(Event::Tray(self.current()?.revision));
        }
        if private {
            crate::platform::report_quick(receipt);
            return Ok(());
        }
        self.emit(Wire::Receipt(receipt))
    }
    fn cancel_display(&mut self) -> Checked<()> {
        let gpu = std::mem::take(&mut self.pending_gpu);
        if gpu {
            self.gpu
                .as_ref()
                .ok_or("missing GPU slot")?
                .borrow_mut()
                .cancel();
        }
        if let Some(pending) = self.pending_write.take() {
            let op = self.pending_op.take().unwrap_or(Op::Brightness);
            if gpu {
                // The cancelled slot has no observation. Settle Unknown on the old
                // lease to clear both caches, without sending to the departed peer.
                let result = self.core()?.complete_display(pending);
                self.drain.settled()?;
                self.core()?.revoke_gpu_grant()?;
                self.record(op, result?.outcome.into());
                self.sys.event(Event::Tray(self.current()?.revision));
            } else {
                if let Some(slot) = &self.display {
                    slot.borrow_mut().invalidate();
                }
                self.drain.settled()?;
                self.record(op, Status::Unknown);
            }
        }
        Ok(())
    }
    pub(crate) fn display_active(&self) -> bool {
        self.gpu_busy()
            || self.display.as_ref().is_some_and(|s| {
                if self.stopping {
                    s.borrow().busy()
                } else {
                    s.borrow().busy()
                        || (!self.released()
                            && !self.sleeping
                            && !self.reread_level
                            && s.borrow().active()
                            && (self.rotate_idle
                                || self.core.as_ref().is_some_and(|c| !c.display_reserved())))
                }
            })
    }
    fn withdraw_gpu(&mut self) -> PanelResult {
        if let Some(gpu) = &self.gpu {
            gpu.borrow_mut().withdraw()
        } else {
            return Ok(());
        }
        if self.core()?.revoke_gpu_grant()? {
            self.sys.event(Event::Tray(self.current()?.revision));
            if self.phase == Phase::Panel {
                self.emit(Wire::Snapshot(self.current()?.clone()))?;
            }
        }
        Ok(())
    }
    fn cancel_wake(&mut self) {
        self.sleep_mode = None;
        self.wake_due = None;
    }
    fn wake_deadline(&self) -> Option<std::time::Instant> {
        let due = self.wake_due?;
        Some(self.power_stable_at.map_or(due, |at| due.max(at)))
    }
    fn poll_wake(&mut self, now: std::time::Instant) -> PanelResult {
        if self.mode_changes_blocked()
            || !self.rates_ready()
            || !self.wake_deadline().is_some_and(|at| now >= at)
        {
            return Ok(());
        }
        let Some((mode, applied)) = self.sleep_mode else {
            self.cancel_wake();
            return Ok(());
        };
        self.cancel_wake();
        if self.current()?.mode != mode {
            return Ok(());
        }
        if self.idle() {
            self.prepare_idle()?;
        }
        let before = self.current()?.revision;
        if self.writes_frozen() {
            return Ok(());
        }
        let confirmed = self.core()?.wake_mode(applied)?;
        if confirmed
            && mode <= 2
            && self.current()?.turbo_submode.supported
            && self.current()?.mode == mode
        {
            self.core()?.refresh_turbo(true)?;
        }
        self.record(
            Op::ResumeMode,
            if confirmed {
                Status::Confirmed
            } else {
                Status::Unknown
            },
        );
        if before != self.current()?.revision {
            self.sys.event(Event::Tray(self.current()?.revision));
            if self.phase == Phase::Panel {
                self.emit(Wire::Snapshot(self.current()?.clone()))?;
            }
        }
        Ok(())
    }
    pub(crate) fn poll_display(&mut self) -> PanelResult {
        self.sync_session();
        if self.writes_frozen() {
            self.interrupt_pending()?;
        }
        if let Some(gpu) = self.gpu.clone() {
            let ready = gpu.borrow_mut().poll(std::time::Instant::now())?;
            if ready {
                let checked = gpu.borrow_mut().finish_panel_check();
                if let Some(result) = checked {
                    if let Some(epoch) = result {
                        if !self.sleeping
                            && !self.writes_frozen()
                            && matches!(self.phase, Phase::Panel | Phase::Idle)
                            && self.core()?.renew_panel(epoch)?
                        {
                            self.sys.event(Event::Tray(self.current()?.revision));
                            if self.phase == Phase::Panel {
                                self.emit(Wire::Snapshot(self.current()?.clone()))?;
                            }
                        } else {
                            gpu.borrow_mut().withdraw();
                        }
                    }
                } else {
                    self.finish_display()?;
                }
            }
            if self.gpu_busy() {
                return Ok(());
            }
        }
        let Some(slot) = self.display.clone() else {
            return Ok(());
        };
        slot.borrow_mut().poll()?;
        if self.pending_write.is_some() && slot.borrow().write_ready() {
            self.finish_display()?;
        }
        if self.released() {
            // A timed-out observation from a failed recheck may complete later.
            // Consume that read only. Never schedule another one while released.
            if slot.borrow().read_ready() {
                slot.borrow_mut().take(None);
            }
            return Ok(());
        }
        self.sync_charge_if_idle()?;
        self.poll_wake(std::time::Instant::now())?;
        if self.rates_ready()
            && self
                .core
                .as_ref()
                .and_then(|c| c.charge_deadline())
                .is_some_and(|t| std::time::Instant::now() >= t)
        {
            if self.idle() {
                self.prepare_idle()?;
            }
            if self.core()?.poll_charge_effect(std::time::Instant::now())?
                && self.phase == Phase::Panel
            {
                self.sys.event(Event::Tray(self.current()?.revision));
                self.emit(Wire::Snapshot(self.current()?.clone()))?
            }
        }
        if self.rates_ready()
            && self
                .rates_due
                .is_some_and(|at| std::time::Instant::now() >= at)
        {
            if self.idle() {
                self.prepare_idle()?;
            }
            let before = self.current()?.revision;
            self.power_stable_at = None;
            if self.writes_frozen() {
                return Ok(());
            }
            self.rates_due = self.core()?.evaluate_display()?;
            if self.current()?.revision != before {
                self.reread_level = true;
                self.sys.event(Event::Tray(self.current()?.revision));
                if self.phase == Phase::Panel {
                    self.emit(Wire::Snapshot(self.current()?.clone()))?;
                }
            }
            if self.reread_level {
                slot.borrow_mut().invalidate();
                self.reread_level = false;
            }
        }
        if self.gpu_available() && !self.mode_changes_blocked() {
            if let Some(gpu) = &self.gpu {
                gpu.borrow_mut().start_panel_check(self.current()?);
            }
        }
        if self.can_refresh() {
            slot.borrow_mut().refresh();
            if slot.borrow().read_ready() {
                self.refresh_display()?;
            }
        }
        Ok(())
    }
    fn restore_clocks(&mut self, allow_wake: bool) -> bool {
        let Some(core) = self.core.as_mut().filter(|c| c.owns_clocks()) else {
            return true;
        };
        core.restore_clocks(allow_wake).is_ok()
    }
    // Only the active internal display level is observed. Do not run the legacy mode policy.
    fn refresh_display(&mut self) -> PanelResult {
        if self.writes_frozen() || self.sleeping {
            return Ok(());
        }
        if self.phase == Phase::Draining {
            self.brightness_pending = true;
            return Ok(());
        }
        if self.phase == Phase::Idle {
            self.prepare_idle()?;
        }
        let before = self.current()?.revision;
        self.brightness_pending = !self.core()?.refresh_brightness()?;
        if self.phase == Phase::Panel && self.current()?.revision != before {
            self.emit(Wire::Snapshot(self.current()?.clone()))?;
        }
        Ok(())
    }
    pub fn power(&mut self, event: PowerEvent) -> Checked<Settlement> {
        if self.released() {
            return Err("hardware released");
        }
        let current = self.current()?.mode;
        let mut policy = std::mem::take(&mut self.policy);
        let status = policy.handle(event, current, |mode| match self.quick(Quick::Mode(mode)) {
            Ok(r) if r.outcome == Outcome::ReadbackConfirmed => (Some(mode), true),
            Ok(r) if r.outcome == Outcome::ConfigurationSaveFailed => (Some(mode), false),
            _ => (None, false),
        });
        self.policy = policy;
        Ok(status)
    }
    pub fn press(&mut self, generation: u64, ms: u64) -> Press {
        if self.writes_frozen() || self.released() {
            return Press::Obsolete;
        }
        self.keys.press(generation, ms)
    }
    pub fn listener_failed(&mut self, generation: u64) -> bool {
        !self.stopping && self.keys.listener_failed(generation)
    }
    pub fn key(
        &mut self,
        generation: u64,
        ms: u64,
        mut available: [bool; 3],
        online: impl FnOnce() -> Option<bool>,
    ) -> Checked<Option<Receipt>> {
        // Consume even a blocked press. Never replay it after a trial, a
        // power transition or a reconnect.
        let s = self.current()?;
        let current = if s.mode_pending || s.mode_unknown() {
            openme_model::MODE_UNKNOWN
        } else {
            s.mode
        };
        let blocked = self.writes_frozen()
            || self.sleeping
            || self.mode_changes_blocked()
            || self.tray_pending
            || self.opening.is_some()
            || self.pending_write.is_some()
            || self.gpu_busy()
            || !matches!(self.phase, Phase::Idle | Phase::Panel)
            || s.trial.is_some()
            || s.released()
            || s.declarative;
        use diagnostics::{KeyDispatch, ModeKeyReport};
        let check_turbo = !blocked && available[2] && current == 1;
        let ac_online = if check_turbo {
            online()
        } else {
            self.sys.ac_online()
        };
        let mut key = ModeKeyReport {
            rel_ms: self.diagnostics.elapsed_ms(),
            ac_online,
            target: None,
            dispatch: if blocked {
                KeyDispatch::Busy
            } else {
                KeyDispatch::NoTarget
            },
        };
        if blocked {
            available = [false; 3];
        } else if check_turbo {
            // The board still rechecks the power source and EC adapter bit.
            available[2] = match ac_online {
                Some(true) => true,
                Some(false) => s.options.battery_performance,
                None => false,
            };
        }
        let Some(q) = self.keys.take(generation, ms, current, available) else {
            self.diagnostics.probes.last_mode_key = Some(key);
            self.record(
                Op::ModeListener,
                if blocked {
                    Status::Busy
                } else {
                    Status::ReadOnly
                },
            );
            return Ok(None);
        };
        if let Quick::Mode(n) = q {
            key.target = Some(n as u8);
        }
        let s = self.current()?;
        if !q.command(s).is_ok_and(|c| c.candidate_for(s)) {
            key.dispatch = KeyDispatch::Rejected;
            self.diagnostics.probes.last_mode_key = Some(key);
            self.record(Op::ModeListener, Status::Rejected);
            return Ok(None);
        }
        if self.phase == Phase::Panel {
            // The attached UI owns the next request ID and revision. Reuse
            // the tray handshake instead of writing behind its snapshot.
            self.panel(|rt| rt.desktop(Desktop::Run(q)))?;
            key.dispatch = if self.tray_pending {
                KeyDispatch::Forwarded
            } else {
                KeyDispatch::Rejected
            };
            self.diagnostics.probes.last_mode_key = Some(key);
            return Ok(None);
        }
        key.dispatch = KeyDispatch::Resident;
        self.diagnostics.probes.last_mode_key = Some(key);
        self.quick(q).map(Some)
    }
    fn prepare_idle(&mut self) -> Checked<()> {
        // Use a private, fresh generation after ExitAck. No old peer may
        // submit frames against it, and the next panel must rotate again.
        if self.rotate_idle {
            let next = self.next_lease()?;
            self.core()?.rotate(next)?;
            self.lease = next;
            self.rotate_idle = false;
        }
        Ok(())
    }
    pub fn quick(&mut self, q: Quick) -> Checked<Receipt> {
        if self.gpu.is_some() && matches!(q, Quick::Gpu { .. } | Quick::ReadGpu) {
            return Err("asynchronous GPU request required");
        }
        if self.phase != Phase::Idle || self.stopping || self.gpu_busy() {
            return Err("resident busy");
        }
        self.prepare_idle()?;
        let request = Request {
            command: q.command(self.current()?)?,
            revision: self.current()?.revision,
            request_id: RequestId(
                self.core()?
                    .last_id()
                    .0
                    .checked_add(1)
                    .ok_or("id exhausted")?,
            ),
        };
        let Wire::Receipt(r) = self
            .dispatch(Wire::Request(request))
            .map_err(DomainError::reason)?
        else {
            return Err("missing receipt");
        };
        Ok(r)
    }

    pub(crate) fn stopping(&self) -> bool {
        self.stopping
    }
    fn interrupt_pending(&mut self) -> PanelResult {
        if self.pending_write.is_some() {
            if self.pending_gpu {
                self.gpu
                    .as_ref()
                    .ok_or("missing GPU slot")?
                    .borrow_mut()
                    .cancel();
            } else if let Some(slot) = &self.display {
                slot.borrow_mut().interrupt();
            }
            self.finish_display()?;
        }
        Ok(())
    }
    pub(crate) fn shutdown(&mut self) -> PanelResult {
        if !self.stopping {
            self.halt();
            self.interrupt_pending()?;
            if self.phase == Phase::Panel {
                self.emit(Wire::Desktop(Desktop::Shutdown))?
            }
        }
        Ok(())
    }
    pub(crate) fn desktop(&mut self, e: Desktop) -> PanelResult {
        if self.phase == Phase::Panel && !self.writes_frozen() && !self.tray_pending {
            self.tray_pending = matches!(e, Desktop::Run(_));
            if self.tray_pending {
                self.tray_error = false;
            }
            self.emit(Wire::Desktop(e))?;
        }
        Ok(())
    }
    pub fn halt(&mut self) {
        if !self.stopping {
            self.fence.stop(false);
            self.sync_session();
            if let Some(c) = &mut self.core {
                c.cancel_charge_effect();
            }
            self.stop_accepting();
        }
    }
    fn stop_accepting(&mut self) {
        if !self.stopping {
            self.stopping = true;
            self.drain.stop();
            self.sys.event(Event::StopAccepting);
        }
    }
    /// Called only by the updater after download/check settlement, never
    /// by panel exit. A failed or denied installer handoff requires cleanup.
    pub fn settle_update(&mut self, install: Option<bool>) -> Checked<()> {
        if !self.update {
            return Err("no update");
        }
        if install.is_some() && (!self.stopping || self.phase != Phase::Idle) {
            return Err("drain pending");
        }
        self.drain.finish_update();
        if let Some(may_start) = install {
            if !self.drain.drained() || !may_start {
                self.sys.event(Event::Cleanup);
            } else {
                self.close(true)?;
                if !self.sys.installer() {
                    self.sys.event(Event::Cleanup);
                }
            }
        }
        self.update = false;
        Ok(())
    }
    fn close(&mut self, normal_exit: bool) -> Checked<()> {
        // On abort this is the last barrier before dropping the Core owner.
        if let Some(status) = self.sys.join_repair() {
            self.record_repair(&status);
        }
        if let Some(slot) = &self.display {
            slot.borrow_mut().drain();
        }
        // Drop may be our only close. A settlement error must not skip the join,
        // and a failed worker has already been joined when drain returns Err.
        let mut first_err = self.cancel_display().err();
        if let Some(gpu) = &self.gpu {
            let gpu_err = gpu.borrow_mut().drain().err();
            first_err = first_err.or(gpu_err);
        }
        // Even without waking the GPU, restoring offsets can write to the device.
        // Preserve the old no-write boundary on display or worker failure.
        let clocks_ok =
            normal_exit || self.released() || (first_err.is_none() && self.restore_clocks(false));
        let mut trace = self.exit_trace(if !normal_exit {
            diagnostics::ExitKind::Abort
        } else if self.fence.ended() {
            diagnostics::ExitKind::EndSession
        } else {
            diagnostics::ExitKind::Stop
        });
        if let Some(mut core) = self.core.take() {
            let revoke_err = core.revoke().err();
            if normal_exit {
                core.return_mode_key();
                trace.return_key_called = true;
            }
            first_err = first_err.or(revoke_err);
            drop(core);
            self.phase = Phase::Closed;
            self.sys.event(Event::Released);
            if let Some(mut audit) = self.audit.take() {
                audit.record(Op::Exit(trace), Status::Ok);
                audit.record(
                    Op::Shutdown,
                    if first_err.is_some() {
                        Status::Fatal
                    } else if !clocks_ok {
                        Status::Unknown
                    } else {
                        Status::Ok
                    },
                );
            }
        }
        first_err.map_or(Ok(()), Err)
    }
    pub(crate) fn io_drained(&self) -> bool {
        self.stopping && self.idle() && self.drain.drained() && !self.display_active()
    }
    pub(crate) fn ready_to_finish(&self) -> bool {
        self.io_drained() && !self.sys.repair_active()
    }
    pub fn finish(&mut self) -> Checked<()> {
        if !self.ready_to_finish() {
            return Err("drain pending");
        }
        self.close(true)
    }
    pub fn abort(&mut self) {
        // Drop also enters here. Only an explicit, orderly halt may settle a pending gate.
        self.stop_accepting();
        if self.update {
            self.drain.finish_update();
            self.update = false;
            self.sys.event(Event::Cleanup);
        }
        let _ = self.close(false);
    }
}
impl<B: Backend, S: System> Drop for Runtime<B, S> {
    fn drop(&mut self) {
        if self.core.is_some() {
            self.abort();
        }
    }
}
#[cfg(test)]
mod tests;

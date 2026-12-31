//! One authoritative actor per resident. No Windows, device or filesystem adapter.
#![forbid(unsafe_code)]
use openme_protocol::{wire::*, *};
use std::time::{Duration, Instant};
pub mod admission;
pub mod legacy;
mod power;
pub mod resident;
mod resources;
mod sampling;
mod settings;
mod sim;
mod updates;
use resources::Deadlines;
use sampling::Registration;
pub use settings::{ConfigStore, LegacyOptions, SaveError, Settings};
pub use sim::SimBackend;
pub type SimHost = Core<SimBackend>;
#[cfg(test)]
mod cases;

pub struct PendingDisplay {
    protectable: bool,
    lease: OperationLease,
    request: Request,
    _accepted: admission::Accepted,
}
pub struct DisplayUpdate {
    pub display: String,
    pub hz: u16,
    pub rates: Vec<u16>,
    pub retry: Option<Instant>,
}
pub trait Backend {
    fn storage(
        &mut self,
        _op: openme_protocol::wire::StorageOp,
    ) -> openme_protocol::wire::StorageState {
        openme_protocol::wire::StorageState::Failed
    }
    fn native_plugins(
        &mut self,
        _op: openme_protocol::wire::NativePluginOp,
    ) -> openme_protocol::wire::NativePluginState {
        openme_protocol::wire::NativePluginState::Failed
    }
    fn sleep_office(&mut self, _s: &Snapshot) -> Checked<()> {
        Err("temporary office unavailable")
    }
    fn refresh_turbo(&mut self, _s: &mut Snapshot) -> Checked<()> {
        Ok(())
    }
    fn wake_mode(&mut self, _s: &Snapshot) -> Checked<usize> {
        Err("no physical wake controller")
    }
    fn invalidate_color(&mut self) {}
    fn charge_deadline(&self) -> Option<Instant> {
        None
    }
    fn cancel_charge_effect(&mut self) {}
    fn charge_state(&self) -> Option<openme_protocol::ChargeState> {
        None
    }
    fn poll_charge_effect(
        &mut self,
        _now: Instant,
    ) -> Checked<Option<openme_protocol::ChargeObservation>> {
        Ok(None)
    }
    fn sync_charge(&mut self) -> Checked<Option<u8>> {
        Err("no physical battery controller")
    }
    fn evaluate_display(&mut self, _low: bool) -> Checked<DisplayUpdate> {
        Err("no physical refresh controller")
    }
    fn trial_deadline(&self) -> Option<Instant> {
        None
    }
    fn end_trial_early(&mut self, _now: Instant) {}
    fn authorize_gpu_read(&mut self) -> Checked<()> {
        Err("no physical GPU")
    }
    fn authorize_display(&mut self) -> Checked<()> {
        Err("no physical display")
    }

    /// Discard any hardware undo tokens bound to the revoked generation.
    fn revoke_panel(&mut self, _state: &mut Snapshot) {}
    /// Invalidate one-shot tuning evidence without revoking the active panel.
    fn invalidate_tuning(&mut self, _state: &mut Snapshot) {}
    fn return_mode_key(&mut self) {}
    fn owns_clocks(&self) -> bool {
        false
    }
    fn restore_clocks(&mut self, _allow_wake: bool) -> Checked<()> {
        Ok(())
    }
    fn unplug_protect(&mut self) -> Checked<bool> {
        Ok(false)
    }
    // Only a physical backend owns the display timer and panel identity.
    // None delegates to the in-memory implementation, never used on device error.
    fn display_trial(
        &mut self,
        _request: &Request,
        _s: &mut Snapshot,
        _now: Instant,
    ) -> Option<Checked<Receipt>> {
        None
    }
    fn board(&mut self, _s: &Snapshot, _fields: Demand) -> Checked<BoardValues> {
        Ok(BoardValues::default())
    }

    // None means no live brightness source, -1 means currently unavailable.
    fn brightness(&mut self) -> Checked<Option<i32>> {
        Ok(None)
    }
    fn update_view(&mut self) -> Checked<Option<UpdateView>> {
        Ok(None)
    }
    fn execute(&mut self, request: Request, snapshot: &mut Snapshot) -> Checked<Receipt>;
}
#[derive(Default)]
struct Barrier {
    draining: Option<WakeSequence>,
    last_drain: WakeSequence,
    closed: bool,
}
pub struct Core<B> {
    backend: B,
    admission: admission::Admission,
    barrier: Barrier,
    deadlines: Deadlines,
    plans: Registration,
    lease: OperationLease,
    plugin_next: Option<PageRequest>,
    // A failed EC transaction can leave the published revision at Turbo.
    // Keep the obligation across panel detach/rotate until verified recovery.
    tuning_uncertain: bool,
    last: RequestId,
    snapshot: Snapshot,
}
impl<B: Backend> Core<B> {
    pub fn rotate(&mut self, lease: OperationLease) -> Checked<()> {
        if lease.generation <= self.lease.generation || lease.serial == 0 {
            return Err("invalid generation");
        }
        self.invalidate_tuning();
        self.revoke()?;
        self.barrier = Barrier::default();
        self.admission.resume()?;
        self.lease = lease;
        let fixture = self.deadlines.fixture;
        self.deadlines = Deadlines::default();
        self.deadlines.serial = self.snapshot.last_trial.map_or(0, |t| t.0);
        if fixture {
            self.boundary(RESOURCES_TAG);
        }
        self.plans = Registration::default();
        self.last = RequestId(0);
        self.plugin_next = None;
        Ok(())
    }
    pub fn display_reserved(&self) -> bool {
        self.barrier.closed || self.barrier.draining.is_some() || self.ticket().is_some()
    }
    pub fn charge_deadline(&self) -> Option<Instant> {
        self.backend.charge_deadline()
    }
    pub fn cancel_charge_effect(&mut self) {
        if self.snapshot.released() {
            return;
        }
        if let Ok(ticket) = self.admission.reserve() {
            if let Ok(_accepted) = self.admission.enter(ticket) {
                self.backend.cancel_charge_effect()
            }
        }
    }
    pub fn poll_charge_effect(&mut self, now: Instant) -> Checked<bool> {
        if self.snapshot.released() {
            return Ok(false);
        }
        if self.display_reserved() || !self.charge_deadline().is_some_and(|at| now >= at) {
            return Ok(false);
        }
        let _accepted = self.admission.enter(self.admission.reserve()?)?;
        let Some(obs) = self.backend.poll_charge_effect(now)? else {
            return Ok(false);
        };
        self.publish_charge(obs.percent, obs.state)
    }
    /// Like a panel update, an unsolicited charge observation must retire
    /// crossed requests instead of applying them against the new revision.
    pub fn sync_charge(&mut self) -> Checked<bool> {
        if self.snapshot.released() {
            return Ok(false);
        }
        if self.display_reserved() {
            return Err("trial pending");
        }
        let _accepted = self.admission.enter(self.admission.reserve()?)?;
        let percent = self.backend.sync_charge()?;
        let state = self.backend.charge_state().unwrap_or(self.snapshot.charge);
        self.publish_charge(percent, state)
    }
    fn publish_charge(
        &mut self,
        percent: Option<u8>,
        state: openme_protocol::ChargeState,
    ) -> Checked<bool> {
        if !self.snapshot.charge.compatible(state) {
            return Err("invalid charge route");
        }
        if self.snapshot.percent == percent && self.snapshot.charge == state {
            return Ok(false);
        }
        let mut next = self.snapshot.clone();
        next.percent = percent;
        next.charge = state;
        self.publish_display(next)?;
        Ok(true)
    }
    /// The task may have changed even if its helper never returned a result.
    /// Only a new observation can grant editing again.
    pub fn observe_startup(&mut self, observed: Option<bool>) -> Checked<bool> {
        if self.snapshot.startup_access == StartupAccess::NotInstalled {
            return Err("startup unavailable");
        }
        let mut next = self.snapshot.clone();
        next.startup_access = match observed {
            Some(enabled) => {
                next.options.startup = enabled;
                StartupAccess::Ready
            }
            None => StartupAccess::Unconfirmed,
        };
        if next.startup_access == self.snapshot.startup_access
            && next.options.startup == self.snapshot.options.startup
        {
            return Ok(false);
        }
        next.revision = Revision(next.revision.0.checked_add(1).ok_or("revision exhausted")?);
        if !next.valid() {
            return Err("invalid startup observation");
        }
        self.deadlines.display_floor = None;
        self.snapshot = next;
        Ok(true)
    }
    pub fn invalidate_color(&mut self) -> Checked<bool> {
        if self.snapshot.released() {
            return Ok(false);
        }
        self.backend.invalidate_color();
        if !self.snapshot.prefs.filter
            || self.snapshot.color_status.gamma == openme_model::ColorStage::Unconfirmed
        {
            return Ok(false);
        }
        let mut next = self.snapshot.clone();
        next.color_status.gamma = openme_model::ColorStage::Unconfirmed;
        self.publish_display(next)?;
        Ok(true)
    }
    pub fn evaluate_display(&mut self) -> Checked<Option<Instant>> {
        if self.snapshot.released() {
            return Err("hardware released");
        }
        if self.display_reserved() {
            return Err("trial pending");
        }
        let _accepted = self.admission.enter(self.admission.reserve()?)?;
        let update = self.backend.evaluate_display(self.snapshot.low)?;
        if self.snapshot.display != update.display
            || self.snapshot.refresh != update.hz
            || self.snapshot.rates != update.rates
        {
            let mut next = self.snapshot.clone();
            next.display = update.display;
            next.refresh = update.hz;
            next.rates = update.rates;
            self.publish_display(next)?;
        }
        Ok(update.retry)
    }
    fn publish_display(&mut self, mut next: Snapshot) -> Checked<()> {
        next.revision = Revision(next.revision.0.checked_add(1).ok_or("revision exhausted")?);
        if !next.valid() {
            return Err("invalid display observation");
        }
        self.deadlines
            .display_floor
            .get_or_insert(self.snapshot.revision);
        self.snapshot = next;
        Ok(())
    }
    /// Withdraw only. Re-grant requires an authenticated GPU read receipt.
    pub fn revoke_gpu_grant(&mut self) -> Checked<bool> {
        let mut next = self.snapshot.clone();
        if !next.withdraw_panel_telemetry()? && next.switching.writable == 0 {
            return Ok(false);
        }
        let withdrawn = (self.snapshot.switching.status == openme_protocol::GpuStatus::PanelOnly)
            .then(|| {
                (
                    self.snapshot.revision,
                    [Target::Mini, Target::Full].map(|target| {
                        self.snapshot
                            .permission(target, Demand(Demand::ALL), 1)
                            .fields
                    }),
                )
            });
        next.switching.revoke();
        self.publish_display(next)?;
        self.plans.withdrawn = withdrawn;
        Ok(true)
    }
    pub fn renew_panel(&mut self, epoch: u64) -> Checked<bool> {
        if self.snapshot.switching.epoch != epoch || self.display_reserved() {
            return Ok(false);
        }
        let Some(mut next) = self.snapshot.renewed_panel() else {
            return Ok(false);
        };
        next.revision = self.snapshot.revision;
        self.publish_display(next)?;
        Ok(true)
    }
    pub fn invalidate_tuning(&mut self) {
        self.backend.invalidate_tuning(&mut self.snapshot);
    }
    /// Only the final resident drain returns the mode key. Closing a panel does not.
    pub fn return_mode_key(&mut self) {
        if self.snapshot.hardware == openme_protocol::HardwareControl::Active {
            self.backend.return_mode_key();
        }
    }
    pub fn owns_clocks(&self) -> bool {
        self.backend.owns_clocks()
    }
    pub fn storage(
        &mut self,
        op: openme_protocol::wire::StorageOp,
    ) -> openme_protocol::wire::StorageState {
        self.backend.storage(op)
    }
    pub fn native_plugins(
        &mut self,
        op: openme_protocol::wire::NativePluginOp,
    ) -> openme_protocol::wire::NativePluginState {
        use openme_protocol::wire::NativePluginState;
        if !op.valid(self.snapshot.revision) || self.snapshot.revision.0 == u64::MAX {
            return NativePluginState::Stale;
        }
        let mut result = self.backend.native_plugins(op);
        let theme = match &result {
            NativePluginState::Info { active_theme, .. } => active_theme.clone(),
            // A failed scan cannot establish that the displayed theme is still trusted.
            NativePluginState::Failed => None,
            NativePluginState::Busy | NativePluginState::Stale => return result,
        };
        if self.snapshot.active_theme != theme {
            let mut next = self.snapshot.clone();
            next.active_theme = theme;
            if self.publish_display(next).is_err() {
                return NativePluginState::Failed;
            }
        }
        if let NativePluginState::Info { revision, .. } = &mut result {
            *revision = self.snapshot.revision;
        }
        result
    }
    pub fn restore_clocks(&mut self, allow_wake: bool) -> Checked<()> {
        if self.snapshot.released() {
            return Err("hardware released");
        }
        self.backend.restore_clocks(allow_wake)
    }
    /// A temporary device transition. Keep the user's target and receipt
    /// intact for paired resume and never route this through Mode(0).
    pub fn sleep_office(&mut self) -> Checked<()> {
        if self.snapshot.released() {
            return Err("hardware released");
        }
        if self.tuning_uncertain
            || self.display_reserved()
            || self.snapshot.trial.is_some()
            || self.snapshot.mode_pending
            || self.snapshot.mode == 0
            || self.snapshot.power.supply[3].enabled != Some(true)
            || self.owns_clocks()
        {
            return Err("sleep operation unavailable");
        }
        let _accepted = self.admission.enter(self.admission.reserve()?)?;
        self.backend.sleep_office(&self.snapshot)
    }
    /// One resident operation. The backend uses private intermediate snapshots
    /// so neither Turbo preparation nor its internal request ids reach the UI.
    pub fn refresh_turbo(&mut self, resume: bool) -> Checked<bool> {
        if self.snapshot.released() || self.snapshot.declarative || self.snapshot.trial.is_some() {
            return Ok(false);
        }
        let _accepted = self.admission.enter(self.admission.reserve()?)?;
        let mut next = self.snapshot.clone();
        next.turbo_submode.active = None;
        if resume {
            self.backend.refresh_turbo(&mut next)?;
            // Resume may revoke a grant, but only a fresh takeover can add one
            // or import a preference from another device generation.
            if !self.snapshot.turbo_submode.supported {
                next.turbo_submode = Default::default();
            } else if next.turbo_submode.supported {
                next.turbo_submode.saved = self.snapshot.turbo_submode.saved;
            }
        }
        if next == self.snapshot {
            return Ok(false);
        }
        self.publish_display(next)?;
        Ok(true)
    }
    pub fn wake_mode(&mut self, was_applied: bool) -> Checked<bool> {
        if self.snapshot.released() {
            return Err("hardware released");
        }
        if self.tuning_uncertain
            || self.snapshot.mode_pending
            || self.display_reserved()
            || self.snapshot.trial.is_some()
            || self.snapshot.revision.0 == u64::MAX
        {
            return Err("wake operation unavailable");
        }
        let _accepted = self.admission.enter(self.admission.reserve()?)?;
        self.invalidate_tuning();
        let mut next = self.snapshot.clone();
        let result = self.backend.wake_mode(&self.snapshot);
        let confirmed = match result {
            Ok(1) if next.mode >= 2 => {
                next.mode = 1;
                next.turbo_submode.active = None;
                next.mode_pending = false;
                next.custom_targets = Default::default();
                if next.switching.status == GpuStatus::BalanceFailed {
                    next.switching.status = GpuStatus::Ready;
                }
                true
            }
            Ok(n) if n == next.mode => {
                if n == 3
                    && was_applied
                    && next.custom.applied.is_none()
                    && next.prefs.tuning.offsets().is_some()
                    && next.book.saved.offsets() == next.prefs.tuning.offsets()
                {
                    next.custom.applied = Some(next.book.current().clone());
                }
                true
            }
            _ => {
                next.custom_targets = Default::default();
                next.mode_pending = true;
                next.turbo_submode.active = None;
                next.custom.applied = None;
                if next.mode == 3 {
                    self.tuning_uncertain = true;
                }
                false
            }
        };
        if next != self.snapshot {
            self.publish_display(next)?;
        }
        Ok(confirmed)
    }
    pub fn forget_clocks(&mut self) -> Checked<bool> {
        if self.snapshot.mode != 3
            || self.snapshot.custom.applied.is_none()
            || self.snapshot.prefs.tuning.offsets().is_none()
        {
            return Ok(false);
        }
        let mut next = self.snapshot.clone();
        next.custom.applied = None;
        self.publish_display(next)?;
        Ok(true)
    }
    pub fn mark_tuning_uncertain(&mut self) {
        self.tuning_uncertain = true;
    }
    pub fn tuning_uncertain(&self) -> bool {
        self.tuning_uncertain
    }
    pub fn unplug_protect(&mut self) -> Checked<bool> {
        if self.snapshot.released() {
            return Err("hardware released");
        }
        self.invalidate_tuning();
        if self.snapshot.mode_unknown() || (self.snapshot.mode < 2 && !self.tuning_uncertain) {
            return Ok(false);
        }
        let mut next = self.snapshot.clone();
        next.mode = 1;
        next.turbo_submode.active = None;
        next.mode_pending = false;
        next.custom_targets = Default::default();
        if next.switching.status == openme_protocol::GpuStatus::BalanceFailed {
            next.switching.status = openme_protocol::GpuStatus::Ready;
        }
        if !next.valid() || next.revision.0 == u64::MAX {
            return Err("invalid protection state");
        }
        if !self.backend.unplug_protect()? {
            return Ok(false);
        }
        self.publish_display(next)?;
        self.tuning_uncertain = false;
        Ok(true)
    }
    pub fn display_race(&self, r: Revision) -> bool {
        self.ticket().is_none()
            && self
                .deadlines
                .display_floor
                .is_some_and(|floor| r >= floor && r < self.snapshot.revision)
    }
    /// Serialize power notifications with the same owner and queue as user
    /// edits. A live or expired display trial must settle its own revision first.
    pub fn refresh_brightness(&mut self) -> Checked<bool> {
        if self.snapshot.released() {
            return Ok(false);
        }
        if self.barrier.closed || self.barrier.draining.is_some() || self.ticket().is_some() {
            return Ok(false);
        }
        let _accepted = self.admission.enter(self.admission.reserve()?)?;
        if let Some(value) = self.backend.brightness()? {
            if value != self.snapshot.brightness {
                let mut next = self.snapshot.clone();
                next.brightness = value;
                self.publish_display(next)?;
            }
        }
        Ok(true)
    }
    pub fn last_id(&self) -> RequestId {
        self.last
    }
    pub fn current(&self) -> &Snapshot {
        &self.snapshot
    }
    pub fn attached(&self, target: Target, wake_sequence: WakeSequence) -> Checked<Vec<u8>> {
        Frame::new(
            self.lease,
            Attached {
                plugin: self.deadlines.plugin,
                snapshot: self.snapshot.clone(),
                wake_sequence,
                target,
            },
        )
        .encode()
    }
}

pub struct Queued {
    ticket: admission::Ticket,
    lease: OperationLease,
    request: Request,
}
impl<B: Backend> Core<B> {
    pub fn new(lease: OperationLease, snapshot: Snapshot, backend: B) -> Checked<Self> {
        if lease.generation.0 == 0
            || lease.serial == 0
            || !snapshot.valid()
            || !snapshot.book.valid()
            || snapshot.trial.is_some()
        {
            return Err("invalid initial state");
        }
        let mut deadlines = Deadlines::default();
        deadlines.serial = snapshot.last_trial.map_or(0, |t| t.0);
        Ok(Self {
            lease,
            snapshot,
            backend,
            deadlines,
            last: RequestId(0),
            plugin_next: None,
            tuning_uncertain: false,
            admission: Default::default(),
            barrier: Default::default(),
            plans: Default::default(),
        })
    }
    pub fn admission(&self) -> admission::Admission {
        self.admission.clone()
    }
    fn check(&self, lease: OperationLease, request: &Request) -> DomainResult<()> {
        // Both reservation and actor entry recheck the package and page lease,
        // independently of the ordinary client revision check.
        if let Command::Plugin(PluginEdit::ApplyTheme(token)) = request.command {
            let page = self
                .deadlines
                .returns
                .checked_add(1)
                .ok_or("page exhausted")?;
            if self
                .snapshot
                .plugins
                .lease(token.id, self.lease.generation.0, page)
                != Some(token)
                || !self.snapshot.plugins.prefs.permits(token.id, THEME)
            {
                return Err(DomainError::Peer("plugin lease expired"));
            }
        }
        if lease != self.lease
            || self.barrier.closed
            || self.barrier.draining.is_some()
            || request.request_id <= self.last
            || request.command.stale_power_edit(self.last)
            || request.revision != self.client_revision()
            || !request.command.matches_trial(self.ticket())
        {
            return Err(DomainError::Peer("stale or inactive request"));
        }
        if self.snapshot.released() && !request.command.released_allowed() {
            return Err(DomainError::Peer("hardware released"));
        }
        request.command.apply_request(&self.snapshot)?;
        Ok(())
    }
    pub fn enqueue(&self, lease: OperationLease, request: Request) -> DomainResult<Queued> {
        self.check(lease, &request)?;
        Ok(Queued {
            lease,
            request,
            ticket: self.admission.reserve()?,
        })
    }
    /// Hold the sole actor admission across the asynchronous WMI call. The
    /// request id is consumed before issue, including on transport failure.
    pub fn begin_display(
        &mut self,
        lease: OperationLease,
        request: Request,
    ) -> DomainResult<PendingDisplay> {
        if !(matches!(request.command, Command::Brightness(10..=100))
            || matches!(request.command, Command::ReadGpu | Command::Gpu { .. }))
            || self.display_reserved()
        {
            return Err(DomainError::Peer("trial pending"));
        }
        let q = self.enqueue(lease, request)?;
        let accepted = self.admission.enter(q.ticket)?;
        if let Command::Gpu { target, .. } = &q.request.command {
            if !self.snapshot.switching.candidate_target(*target) {
                return Err(DomainError::Fatal("GPU target denied"));
            }
            self.backend.authorize_display()?;
        } else if matches!(q.request.command, Command::ReadGpu) {
            self.backend.authorize_gpu_read()?
        } else {
            self.backend.authorize_display()?
        }
        self.last = q.request.request_id;
        Ok(PendingDisplay {
            protectable: matches!(self.snapshot.mode, 2 | 3) || self.tuning_uncertain,
            lease,
            request: q.request,
            _accepted: accepted,
        })
    }
    pub fn busy_display(
        &mut self,
        lease: OperationLease,
        request: Request,
    ) -> DomainResult<Receipt> {
        if !matches!(
            request.command,
            Command::ReadGpu | Command::Gpu { .. } | Command::Brightness(_)
        ) {
            return Err(DomainError::Fatal("not a display read or level"));
        }
        self.busy_operation(lease, request)
    }
    pub fn busy_operation(
        &mut self,
        lease: OperationLease,
        request: Request,
    ) -> DomainResult<Receipt> {
        let q = self.enqueue(lease, request)?;
        let _accepted = self.admission.enter(q.ticket)?;
        self.last = q.request.request_id;
        if matches!(
            q.request.command,
            Command::ApplyCpuFans { .. } | Command::ReadTuning | Command::ReadTuningAuto
        ) {
            self.invalidate_tuning();
        }
        Ok(Receipt {
            tuning: None,
            icc_catalog: None,
            request_id: self.last,
            outcome: Outcome::Busy,
            snapshot: None,
            trial: None,
            message: None,
            result_facts: q.request.command.representative().then_some(ResultFacts {
                settlement: 2,
                device: 1,
                persistence: Persistence {
                    state: 2,
                    target: None,
                    write_attempted: None,
                },
                gpu_readback: None,
                readback_observed: None,
                error: None,
                warning: None,
                tuning: None,
            }),
        })
    }
    pub fn complete_display(&mut self, mut p: PendingDisplay) -> Checked<Receipt> {
        if p.protectable
            && self.display_race(p.request.revision)
            && self.snapshot.mode == 1
            && p.request.revision.0.checked_add(1) == Some(self.snapshot.revision.0)
        {
            p.request.revision = self.snapshot.revision;
        }
        if self.lease != p.lease
            || self.last != p.request.request_id
            || self.barrier.closed
            || self.barrier.draining.is_some()
            || self.snapshot.revision != p.request.revision
        {
            return Err("obsolete display request");
        }
        self.deadlines.display_floor = None;
        let receipt = self.backend.execute(p.request, &mut self.snapshot)?;
        if receipt.request_id != self.last || !self.snapshot.valid() || !self.snapshot.book.valid()
        {
            return Err("invalid backend settlement");
        }
        Ok(receipt)
    }
    pub fn execute(&mut self, q: Queued) -> DomainResult<Receipt> {
        if q.lease != self.lease {
            return Err(DomainError::Fatal("obsolete reservation"));
        }
        self.expire_at(Instant::now())?;
        self.check(q.lease, &q.request)?;
        let request = q.request;
        let id = request.request_id;
        let trial = request.command.finish_trial()
            || matches!(request.command, Command::BeginRefresh { .. });
        let _settling = self.admission.enter(q.ticket)?;
        // Consume the ID before invoking the adapter. Failure never makes it replayable.
        self.last = id;
        self.deadlines.display_floor = None;
        let applying = matches!(request.command, Command::ApplyCpuFans { .. });
        let standard = request.command.is_factory_transition();
        let receipt = if trial {
            self.exchange_trial(request)?
        } else {
            self.backend.execute(request, &mut self.snapshot)?
        };
        if receipt.request_id != id || !self.snapshot.valid() || !self.snapshot.book.valid() {
            return Err(DomainError::Fatal("invalid backend settlement"));
        }
        if applying && receipt.outcome == Outcome::Unknown {
            self.tuning_uncertain = true;
        } else if (applying || standard) && receipt.outcome == Outcome::ReadbackConfirmed {
            self.tuning_uncertain = false;
        }
        Ok(receipt)
    }
    pub fn dispatch(
        &mut self,
        lease: OperationLease,
        sequence: WakeSequence,
        frame: Wire,
    ) -> DomainResult<Wire> {
        self.dispatch_with_diagnostics(lease, sequence, frame, DiagnosticLine::part)
    }

    // The resident owns the event buffers. Borrow them only for a validated
    // request, without making the hardware adapter or the snapshot own logs.
    pub fn dispatch_with_diagnostics(
        &mut self,
        lease: OperationLease,
        sequence: WakeSequence,
        frame: Wire,
        report: impl FnOnce(&Snapshot, u32) -> DomainResult<PagePayload>,
    ) -> DomainResult<Wire> {
        if self.lease != lease || self.barrier.closed || sequence.0 == 0 {
            return Err(DomainError::Fatal("revoked session"));
        }
        if let Some(draining) = self.barrier.draining {
            return match frame {
                Wire::CommitExit(s) if s == draining && s < sequence => {
                    let plugin = self.renew_plugin()?;
                    self.admission.resume()?;
                    self.barrier.draining = None;
                    Ok(Wire::Resume(sequence, plugin))
                }
                Wire::CommitExit(s) if s == draining && s == sequence => {
                    self.barrier.closed = true;
                    Ok(Wire::ExitAck(s, Outcome::Detached))
                }
                _ => Err(DomainError::Peer("expected matching exit commit")),
            };
        }
        Ok(match frame {
            Wire::SamplingPlan(p) => Wire::PlanAck(self.plan(lease, p)?),
            // A display notification can cross an already submitted write.
            // Settle its ID without applying it against a different screen.
            Wire::Request(r)
                if self.display_race(r.revision)
                    && r.request_id > self.last
                    && !r.command.finish_trial() =>
            {
                let _settling = self.admission.enter(self.admission.reserve()?)?;
                self.last = r.request_id;
                self.invalidate_tuning();
                let facts = r.command.representative().then_some(ResultFacts {
                    settlement: 2,
                    device: 1,
                    persistence: Persistence {
                        state: 2,
                        target: None,
                        write_attempted: None,
                    },
                    gpu_readback: None,
                    readback_observed: None,
                    error: None,
                    warning: None,
                    tuning: None,
                });
                Wire::Receipt(Receipt {
                    tuning: None,
                    icc_catalog: None,
                    request_id: r.request_id,
                    outcome: Outcome::Busy,
                    snapshot: None,
                    trial: None,
                    message: None,
                    result_facts: facts,
                })
            }
            // A direct request on a hard-locked or unverified machine consumes
            // its sequence without entering the preference or device backend.
            Wire::Request(r)
                if matches!(r.command,Command::SetIgpuUnlock(enable) if !self.snapshot.can_set_igpu_unlock(enable))
                    && r.revision == self.client_revision()
                    && r.request_id > self.last
                    && self.ticket().is_none() =>
            {
                let _settling = self.admission.enter(self.admission.reserve()?)?;
                self.last = r.request_id;
                Wire::Receipt(Receipt {
                    tuning: None,
                    icc_catalog: None,
                    request_id: r.request_id,
                    outcome: Outcome::Rejected,
                    snapshot: None,
                    trial: None,
                    result_facts: None,
                    message: None,
                })
            }
            // A runtime switch may invalidate an already submitted Mini choice.
            // Never rebase and execute that request. Return the newer projection
            // only for a one-revision race; the session reconstructs it exactly.
            Wire::Request(r)
                if matches!(r.command, Command::Mode(3))
                    && r.revision.0.checked_add(1) == Some(self.snapshot.revision.0)
                    && r.request_id > self.last
                    && self.ticket().is_none()
                    && self
                        .snapshot
                        .custom
                        .blocked(&self.snapshot.book, self.snapshot.tuning_access())
                        == Some(CustomPrompt::Discrete) =>
            {
                let _settling = self.admission.enter(self.admission.reserve()?)?;
                self.last = r.request_id;
                Wire::Receipt(Receipt {
                    tuning: None,
                    icc_catalog: None,
                    request_id: r.request_id,
                    outcome: Outcome::Rejected,
                    snapshot: Some(self.snapshot.clone()),
                    trial: None,
                    result_facts: None,
                    message: Some("当前方案需要开启独显".into()),
                })
            }
            Wire::Request(r) => Wire::Receipt(self.execute(self.enqueue(lease, r)?)?),
            Wire::PageRequest(r) => Wire::PageData(self.page(lease, r, report)?),
            Wire::ReleasePage(r) if r.sequence <= sequence => {
                let ack = self.accept_return(lease, r, false)?;
                self.invalidate_tuning();
                self.admission.stop();
                self.admission.resume()?;
                Wire::Released(ack, self.renew_plugin()?)
            }
            Wire::Drain(r) if r.sequence > self.barrier.last_drain && r.sequence <= sequence => {
                let s = r.sequence;
                let ack = self.accept_return(lease, r, true)?;
                self.invalidate_tuning();
                self.admission.stop();
                self.barrier.last_drain = s;
                self.barrier.draining = Some(s);
                Wire::Draining(ack)
            }
            _ => return Err(DomainError::Peer("invalid session transition")),
        })
    }
    fn page(
        &mut self,
        lease: OperationLease,
        mut r: PageRequest,
        report: impl FnOnce(&Snapshot, u32) -> DomainResult<PagePayload>,
    ) -> DomainResult<PageData> {
        if self.ticket().is_some() {
            return Err(DomainError::Peer("trial pending"));
        }
        if self.display_race(r.base_revision) {
            r.base_revision = self.snapshot.revision;
        }
        if let Some(p) = self.plugin_next {
            if self.display_race(p.base_revision) {
                self.plugin_next = Some(PageRequest {
                    base_revision: self.snapshot.revision,
                    ..p
                });
            }
        }
        r.check(
            lease,
            self.last,
            self.deadlines.returns,
            self.snapshot.revision,
        )?;
        let payload = match r.kind {
            PageKind::Diagnostics => report(&self.snapshot, r.part)?,
            PageKind::Update => PagePayload::Update(
                self.backend
                    .update_view()?
                    .ok_or(DomainError::Peer("no update service"))?,
            ),
            PageKind::Tuning => PagePayload::Tuning(self.snapshot.book.clone()),
            PageKind::Plugins => {
                let chunk =
                    PluginSummary::chunk(r.part).ok_or(DomainError::Peer("invalid plugin part"))?;
                if r.part != 0 && self.plugin_next != Some(r) {
                    return Err(DomainError::Peer("plugin continuation mismatch"));
                }
                let items = chunk
                    .iter()
                    .map(|&id| {
                        PluginSummary::project(
                            id,
                            self.snapshot.plugins,
                            lease.generation.0,
                            r.page_generation,
                        )
                    })
                    .collect();
                PagePayload::Plugins {
                    items,
                    more: PluginSummary::chunk(r.part + 1).is_some(),
                }
            }
        };
        let data = PageData {
            request: r,
            payload,
        };
        data.check(lease, &r)?;
        self.plugin_next = if matches!(data.payload, PagePayload::Plugins { more: true, .. }) {
            Some(PageRequest {
                part: r.part + 1,
                request_id: RequestId(r.request_id.0.checked_add(1).ok_or("request exhausted")?),
                ..r
            })
        } else {
            None
        };
        self.last = r.request_id;
        Ok(data)
    }
}
impl<B: Backend> Transport for Core<B> {
    fn exchange(&mut self, bytes: &[u8]) -> Checked<Vec<u8>> {
        let r = Frame::<Request>::decode(bytes, self.lease, REQUEST_LIMIT)?.payload;
        let reply = self
            .enqueue(self.lease, r)
            .and_then(|q| self.execute(q))
            .map_err(DomainError::reason)?;
        Frame::new(self.lease, reply).encode()
    }
}

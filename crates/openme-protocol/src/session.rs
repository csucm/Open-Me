use super::*;
use std::time::{SystemTime, UNIX_EPOCH};
mod resources;
pub use resources::*;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Target {
    Mini,
    Full,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Attached {
    pub plugin: Option<u64>,
    pub snapshot: Snapshot,
    pub wake_sequence: WakeSequence,
    pub target: Target,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Request {
    pub request_id: RequestId,
    pub revision: Revision,
    pub command: Command,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Receipt {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tuning: Option<TuningBaseline>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icc_catalog: Option<IccCatalog>,
    pub request_id: RequestId,
    pub result_facts: Option<ResultFacts>,
    pub message: Option<String>,
    pub snapshot: Option<Snapshot>,
    pub outcome: Outcome,
    pub trial: Option<Trial>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Trial {
    pub id: u64,
    pub display: String,
    pub previous_hz: u16,
    pub target_hz: u16,
    pub deadline_unix_ms: u64,
}
#[derive(Default, Debug)]
pub struct Resources {
    pub sampling: Option<(SessionGeneration, u64)>,
    pub trial: Option<Trial>,
    pub plugin: Option<u64>,
    pub draft: Option<TileOrder>,
    pub tail: Option<RequestId>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Release {
    pub stopped_sampling: Option<(SessionGeneration, u64)>,
    pub return_trial: Option<Trial>,
    pub revoke_plugin: Option<u64>,
    pub draft: Option<TileOrder>,
    pub unknown: Option<RequestId>,
}
#[derive(PartialEq, Debug)]
pub enum Phase {
    Active,
    Draining,
    Closed,
    Disconnected,
}
pub struct Session {
    allow_filter_sync: bool,
    icc_catalog: Option<IccCatalog>,
    lease: OperationLease,
    phase: Phase,
    last: RequestId,
    wake: WakeSequence,
    target: Target,
    snapshot: Snapshot,
    resources: Resources,
    pending: Option<(Command, Snapshot)>,
    returns: u64,
    returning: Option<Return>,
    page: Option<PageRequest>,
    continuation: Option<PageRequest>,
    plugin_fixture: bool,
}
impl Session {
    pub fn lease(&self) -> OperationLease {
        self.lease
    }
    pub fn sequence(&self) -> WakeSequence {
        self.wake
    }
    pub fn attach(
        bytes: &[u8],
        lease: OperationLease,
        previous: SessionGeneration,
    ) -> Checked<Self> {
        let a = Frame::<Attached>::decode(bytes, lease, 8 << 20)?.payload;
        if lease.generation <= previous
            || a.wake_sequence.0 == 0
            || !a.snapshot.valid()
            || (cfg!(feature = "candidate")
                && a.snapshot.color_status.matrix == openme_model::ColorStage::Simulated)
            || (cfg!(feature = "candidate")
                && !a
                    .snapshot
                    .switching
                    .candidate_valid(a.snapshot.gpu, a.snapshot.prefs.running_gpu))
            || a.snapshot.trial.is_some()
            || a.plugin.is_some_and(|p| p != 1)
        {
            return Err("invalid attachment");
        }
        Ok(Self {
            lease,
            phase: Phase::Active,
            last: RequestId(0),
            wake: a.wake_sequence,
            target: a.target,
            snapshot: a.snapshot,
            resources: Resources {
                plugin: a.plugin,
                ..Default::default()
            },
            returns: 0,
            returning: None,
            page: None,
            continuation: None,
            plugin_fixture: a.plugin.is_some(),
            pending: None,
            allow_filter_sync: false,
            icc_catalog: None,
        })
    }
    pub fn wake(
        &mut self,
        lease: OperationLease,
        seq: WakeSequence,
        target: Target,
    ) -> Checked<()> {
        if self.lease != lease
            || self.returning.is_some()
            || seq <= self.wake
            || !matches!(self.phase, Phase::Active | Phase::Draining)
        {
            return Err("obsolete wake");
        }
        self.phase = Phase::Active;
        self.wake = seq;
        self.target = target;
        Ok(())
    }
    pub fn target(&self) -> Target {
        self.target
    }
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }
    pub fn last(&self) -> RequestId {
        self.last
    }
    pub fn phase(&self) -> &Phase {
        &self.phase
    }
    fn valid_sampling(
        &self,
        lease: OperationLease,
        slot: Option<(SessionGeneration, u64)>,
    ) -> bool {
        self.lease == lease
            && self.phase == Phase::Active
            && slot.is_none_or(|(g, id)| g == lease.generation && id != 0)
    }
    pub fn sampling(&self) -> Option<(SessionGeneration, u64)> {
        self.resources.sampling
    }
    pub fn replace_sampling(
        &mut self,
        lease: OperationLease,
        previous: Option<u64>,
        id: u64,
    ) -> Checked<()> {
        let slot = Some((lease.generation, id));
        if !self.valid_sampling(lease, slot)
            || self.sampling() != previous.map(|v| (lease.generation, v))
            || previous.is_some_and(|v| v >= id)
        {
            return Err("obsolete sampling claim");
        }
        self.resources.sampling = slot;
        Ok(())
    }
    pub fn release_sampling(&mut self) -> Option<(SessionGeneration, u64)> {
        self.resources.sampling.take()
    }
    pub fn holds_page(&self) -> bool {
        self.resources.trial.is_some()
            || self.resources.plugin.is_some()
            || self.resources.draft.is_some()
            || self.page.is_some()
            || self.continuation.is_some()
            || self.snapshot.book.valid()
    }
    fn release_page(&mut self) -> Release {
        Release {
            stopped_sampling: None,
            return_trial: self.resources.trial.take(),
            revoke_plugin: self.resources.plugin.take(),
            draft: self.resources.draft.take(),
            unknown: None,
        }
    }
    pub fn finish_exit(&mut self) -> Checked<()> {
        if self.phase != Phase::Draining
            || self.sampling().is_some()
            || self.resources.tail.is_some()
            || self.returning.is_some()
        {
            return Err("tail not settled");
        }
        self.phase = Phase::Closed;
        Ok(())
    }
    pub fn disconnect(&mut self) -> Release {
        let mut release = self
            .returning
            .take()
            .map(|r| r.release)
            .unwrap_or_else(|| self.release_page());
        // An in-flight page return still owns its session's sampling registration.
        release.stopped_sampling = release.stopped_sampling.or_else(|| self.release_sampling());
        release.unknown = self.resources.tail.take();
        self.page = None;
        self.continuation = None;
        self.snapshot.book = self.snapshot.book.selection();
        self.phase = Phase::Disconnected;
        self.pending = None;
        release
    }
    pub fn request_page(&mut self, kind: PageKind, part: u32) -> Checked<PageRequest> {
        if self.phase != Phase::Active
            || self.pending.is_some()
            || self.page.is_some()
            || self.returning.is_some()
            || self.trial().is_some()
        {
            return Err("page unavailable");
        }
        let key = PageRequest {
            lease: self.lease,
            request_id: RequestId(self.last.0.checked_add(1).ok_or("id exhausted")?),
            page_generation: self.returns.checked_add(1).ok_or("generation exhausted")?,
            base_revision: self.snapshot.revision,
            kind,
            part,
        };
        key.check(self.lease, self.last, self.returns, self.snapshot.revision)
            .map_err(DomainError::reason)?;
        // A continuation is only valid immediately after the preceding part
        // of the same immutable projection. Part zero opts into a fresh stream.
        if part != 0 && self.continuation != Some(key) {
            return Err("missing or obsolete prior page part");
        }
        self.continuation = None;
        self.page = Some(key);
        self.last = key.request_id;
        Ok(key)
    }
    pub fn receive_page(&mut self, lease: OperationLease, data: PageData) -> Checked<PagePayload> {
        let expected = self.page.ok_or("unsolicited page")?;
        if lease != self.lease
            || self.phase != Phase::Active
            || self.returning.is_some()
            || self.snapshot.revision != expected.base_revision
            || self.returns.checked_add(1) != Some(expected.page_generation)
        {
            return Err("expired page");
        }
        data.check(lease, &expected)?;
        if let PagePayload::Plugins { items, .. } = &data.payload {
            if items.iter().any(|item| {
                *item
                    != PluginSummary::project(
                        item.id,
                        self.snapshot.plugins,
                        lease.generation.0,
                        expected.page_generation,
                    )
            }) {
                return Err("plugin state mismatch");
            }
        }
        if let PagePayload::Tuning(book) = &data.payload {
            if book.selection() != self.snapshot.book.selection()
                || !self.snapshot.custom.valid(book)
            {
                return Err("inconsistent tuning selection");
            }
            self.snapshot.book = book.clone();
        }
        self.page = None;
        self.continuation = if matches!(
            &data.payload,
            PagePayload::Plugins { more: true, .. } | PagePayload::Diagnostics { more: true, .. }
        ) {
            Some(PageRequest {
                part: expected.part + 1,
                request_id: RequestId(expected.request_id.0.checked_add(1).ok_or("id exhausted")?),
                ..expected
            })
        } else {
            None
        };
        Ok(data.payload)
    }
    pub fn request(&mut self, cmd: Command) -> Checked<Vec<u8>> {
        if self.phase != Phase::Active
            || self.page.is_some()
            || self.pending.is_some()
            || self.returning.is_some()
            || cmd.stale_power_edit(self.last)
            || !cmd.matches_trial(self.trial())
        {
            return Err("busy or inactive");
        }
        if let Command::Plugin(PluginEdit::ApplyTheme(token)) = cmd {
            if token.session != self.lease.generation.0
                || Some(token.page) != self.returns.checked_add(1)
            {
                return Err("expired plugin page");
            }
        }
        #[cfg(feature = "candidate")]
        if (cmd.keyboard_rgb()
            || cmd.display_edit()
            || matches!(
                cmd,
                Command::SelectIcc(_)
                    | Command::SetAcm(_)
                    | Command::Gpu { .. }
                    | Command::SetIgpuUnlock(_)
            ))
            && !cmd.candidate_for(&self.snapshot)
        {
            return Err("command not authorized");
        }
        if cmd.icc_write() && !cmd.allowed_icc(self.icc_catalog.as_ref()) {
            return Err("read ICC catalogue first");
        }
        cmd.apply(&self.snapshot)?;
        let id = RequestId(self.last.0.checked_add(1).ok_or("id exhausted")?);
        let bytes = Frame::new(
            self.lease,
            Request {
                request_id: id,
                revision: self.snapshot.revision,
                command: cmd.clone(),
            },
        )
        .encode()?;
        if bytes.len() > cmd.request_limit() {
            return Err("oversize");
        }
        self.continuation = None;
        self.last = id;
        // Validate the preparatory transition with all normal mode receipt checks.
        #[cfg(feature = "candidate")]
        let cmd = match cmd {
            Command::PrepareCustomTurbo if !self.snapshot.turbo_submode.supported => {
                Command::Mode(2)
            }
            other => other,
        };
        self.pending = Some((cmd, self.snapshot.clone()));
        self.resources.tail = Some(id);
        Ok(bytes)
    }
    fn gpu_withdrawal(&self, s: &Snapshot) -> bool {
        let mut expected = self.snapshot.clone();
        if (!expected.withdraw_panel_telemetry().unwrap_or(false)
            && expected.switching.writable == 0)
            || expected.revision.0.checked_add(1) != Some(s.revision.0)
        {
            return false;
        }
        expected.switching.revoke();
        expected.revision = s.revision;
        if expected.book.valid() && expected.book.selection() == s.book {
            expected.book = s.book.clone();
        }
        expected == *s
    }
    pub fn display_update(&self, s: &Snapshot) -> bool {
        if self.snapshot.windows_camera != s.windows_camera
            || self.snapshot.panel_read != s.panel_read
            || self.snapshot.declarative != s.declarative
            || self.snapshot.panel_route != s.panel_route
        {
            return false;
        }
        if cfg!(feature = "candidate")
            && self.snapshot.turbo_submode != s.turbo_submode
            && self.snapshot.mode == s.mode
            && self.snapshot.revision.0.checked_add(1) == Some(s.revision.0)
            && !s.mode_pending
            && !self.snapshot.released()
            && !self.snapshot.declarative
            && (!s.turbo_submode.supported
                || (self.snapshot.turbo_submode.supported
                    && s.turbo_submode.saved == self.snapshot.turbo_submode.saved))
        {
            let mut expected = self.snapshot.clone();
            expected.turbo_submode = s.turbo_submode;
            expected.revision = s.revision;
            if expected.book.valid() && expected.book.selection() == s.book {
                expected.book = s.book.clone();
            }
            return expected == *s && s.valid();
        }
        if self.snapshot.active_theme != s.active_theme {
            let mut expected = self.snapshot.clone();
            expected.active_theme = s.active_theme.clone();
            expected.revision = s.revision;
            if expected.book.valid() && expected.book.selection() == s.book {
                expected.book = s.book.clone();
            }
            return cfg!(feature = "candidate")
                && self.snapshot.revision.0.checked_add(1) == Some(s.revision.0)
                && expected == *s
                && s.valid();
        }
        // A resident wake can withdraw stale targets or re-confirm the exact
        // previously released selection. Never adopt a new draft or policy.
        if cfg!(feature = "candidate")
            && self.snapshot.mode == s.mode
            && self.snapshot.revision.0.checked_add(1) == Some(s.revision.0)
            && !self.snapshot.mode_pending
            && (s.mode_pending
                || (s.mode == 3
                    && self.snapshot.custom.applied.is_none()
                    && self.snapshot.prefs.tuning.offsets().is_some()
                    && self.snapshot.prefs.tuning.offsets() == self.snapshot.book.saved.offsets()
                    && s.custom.applied.as_ref() == Some(self.snapshot.book.current())))
        {
            let mut expected = self.snapshot.clone();
            if s.mode_pending {
                expected.custom.applied = None;
                expected.custom_targets = Default::default();
                expected.mode_pending = true;
                expected.turbo_submode.active = None;
            } else {
                expected.custom.applied = Some(expected.book.current().clone());
            }
            expected.revision = s.revision;
            if expected.book.valid() && expected.book.selection() == s.book {
                expected.book = s.book.clone();
            }
            return expected == *s && s.valid();
        }
        if cfg!(feature = "candidate")
            && self.snapshot.mode == 3
            && self.snapshot.prefs.tuning.offsets().is_some()
            && self.snapshot.custom.applied.is_some()
            && s.custom.applied.is_none()
            && self.snapshot.revision.0.checked_add(1) == Some(s.revision.0)
        {
            let mut expected = self.snapshot.clone();
            expected.custom.applied = None;
            expected.revision = s.revision;
            if expected.book.valid() && expected.book.selection() == s.book {
                expected.book = s.book.clone();
            }
            return expected == *s && s.valid();
        }
        if cfg!(feature = "candidate")
            // A failed custom transaction leaves Turbo published until recovery.
            && matches!(self.snapshot.mode, 2 | 3)
            && s.mode == 1
            && self.snapshot.revision.0.checked_add(1) == Some(s.revision.0)
        {
            let mut expected = self.snapshot.clone();
            expected.mode = 1;
            expected.turbo_submode.active = None;
            expected.mode_pending = false;
            expected.custom_targets = Default::default();
            if expected.switching.status == GpuStatus::BalanceFailed {
                expected.switching.status = GpuStatus::Ready;
            }
            expected.revision = s.revision;
            if expected.book.valid() && expected.book.selection() == s.book {
                expected.book = s.book.clone();
            }
            return expected == *s && s.valid();
        }
        if cfg!(feature = "candidate")
            && self.snapshot.prefs.filter
            && s.color_status.gamma == openme_model::ColorStage::Unconfirmed
            && self.snapshot.color_status.gamma != s.color_status.gamma
            && self.snapshot.revision.0.checked_add(1) == Some(s.revision.0)
        {
            let mut expected = self.snapshot.clone();
            expected.revision = s.revision;
            expected.color_status.gamma = s.color_status.gamma;
            if expected.book.valid() && expected.book.selection() == s.book {
                expected.book = s.book.clone();
            }
            return &expected == s && s.valid();
        }
        if cfg!(feature = "candidate") && self.gpu_withdrawal(s) {
            return true;
        }
        if s.switching.status == GpuStatus::PanelOnly && self.snapshot.switching != s.switching {
            return self.snapshot.renewed_panel().is_some_and(|mut expected| {
                if expected.book.valid() && expected.book.selection() == s.book {
                    expected.book = s.book.clone();
                }
                expected == *s
            });
        }
        if !cfg!(feature = "candidate")
            || self.trial().is_some()
            || self.snapshot.revision.0.checked_add(1) != Some(s.revision.0)
            || (s.display == PANEL
                && s.refresh != 0
                && (s.display != self.snapshot.display
                    || s.rates != self.snapshot.rates
                    || s.refresh != self.snapshot.refresh))
        {
            return false;
        }
        let mut allowed = self.snapshot.clone();
        allowed.revision = s.revision;
        if s.percent != allowed.percent || s.charge != allowed.charge {
            if !self.snapshot.charge.compatible(s.charge) {
                return false;
            }
            allowed.charge = s.charge;
            allowed.percent = s.percent;
            if allowed.book.valid() && allowed.book.selection() == s.book {
                allowed.book = s.book.clone()
            }
            return s.valid() && &allowed == s;
        }
        allowed.display.clone_from(&s.display);
        allowed.refresh = s.refresh;
        allowed.rates.clone_from(&s.rates);
        allowed.brightness = s.brightness;
        if allowed.book.valid() && allowed.book.selection() == s.book {
            allowed.book = s.book.clone()
        }
        &allowed == s
            && (s.display != self.snapshot.display
                || s.rates != self.snapshot.rates
                || s.refresh != self.snapshot.refresh
                || s.brightness != self.snapshot.brightness)
    }
    pub fn adopt(&mut self, bytes: &[u8]) -> Checked<()> {
        let s = Frame::<Snapshot>::decode(bytes, self.lease, 8 << 20)?.payload;
        if !matches!(self.phase, Phase::Active | Phase::Draining)
            || !s.valid()
            || s.windows_camera != self.snapshot.windows_camera
            || s.panel_read != self.snapshot.panel_read
            || s.panel_route != self.snapshot.panel_route
            || s.native_modes != self.snapshot.native_modes
            || s.linked_fans_only != self.snapshot.linked_fans_only
            || s.custom_slot != self.snapshot.custom_slot
            || s.panel_mux != self.snapshot.panel_mux
            || s.hardware != self.snapshot.hardware
            || (cfg!(feature = "candidate")
                && (s.prefs.icc != self.snapshot.prefs.icc
                    || s.prefs.color != self.snapshot.prefs.color
                    || s.prefs.filter != self.snapshot.prefs.filter
                    || s.options.restore_filter != self.snapshot.options.restore_filter
                    || s.toggle_caps != self.snapshot.toggle_caps
                    || s.low != self.snapshot.low
                    || s.gpu != self.snapshot.gpu
                    || s.prefs.running_gpu != self.snapshot.prefs.running_gpu
                    || (s.switching != self.snapshot.switching
                        && !self.gpu_withdrawal(&s)
                        && !self.display_update(&s))))
            || (!cfg!(feature = "candidate")
                && s.switching.grants() != self.snapshot.switching.grants())
            || s.plugins != self.snapshot.plugins
            || s.mini != self.snapshot.mini
            || s.trial != self.snapshot.trial
            || s.last_trial != self.snapshot.last_trial
            || s.icc_status != self.snapshot.icc_status
            || s.revision <= self.snapshot.revision
        {
            return Err("invalid snapshot");
        }
        let mut s = s;
        if self.snapshot.book.valid() && self.snapshot.book.selection() == s.book {
            s.book = self.snapshot.book.clone();
        }
        if s.active_theme != self.snapshot.active_theme
            || s.display != self.snapshot.display
            || s.rates != self.snapshot.rates
            || s.refresh != self.snapshot.refresh
            || (cfg!(feature = "candidate")
                && (s.mode != self.snapshot.mode
                    || s.mode_pending != self.snapshot.mode_pending
                    || s.custom_targets != self.snapshot.custom_targets
                    || s.custom.applied != self.snapshot.custom.applied
                    || s.color_status != self.snapshot.color_status
                    || s.percent != self.snapshot.percent
                    || s.charge != self.snapshot.charge
                    || s.brightness != self.snapshot.brightness
                    || s.switching != self.snapshot.switching))
        {
            if !self.display_update(&s) {
                return Err("invalid display notification");
            }
            if s.mode != self.snapshot.mode {
                if let Some((cmd, base)) = self.pending.as_mut() {
                    if matches!(
                        cmd,
                        Command::Gpu { .. } | Command::ReadGpu | Command::Brightness(_)
                    ) && *base == self.snapshot
                    {
                        *base = s.clone();
                    }
                }
            }
            // Active pages carry no panel facts. Only a verified display-only
            // revision may migrate their keys while crossing a notification.
            for page in [&mut self.page, &mut self.continuation]
                .into_iter()
                .flatten()
            {
                page.base_revision = s.revision;
            }
        } else {
            if self.returning.is_some() {
                return Err("invalid snapshot");
            }
            self.page = None;
            self.continuation = None;
        }
        self.snapshot = s;
        Ok(())
    }
    pub fn settle(&mut self, bytes: &[u8]) -> Checked<Receipt> {
        let (cmd, base) = self.pending.as_ref().ok_or("unsolicited receipt")?;
        let mut reply = Frame::<Receipt>::decode(bytes, self.lease, 8 << 20)?.payload;
        let accepted = reply.outcome.accepted();
        #[cfg(feature = "candidate")]
        let turbo = base.turbo_submode.supported
            && matches!(
                cmd,
                Command::Mode(2) | Command::TurboSubmode { .. } | Command::PrepareCustomTurbo
            );
        #[cfg(not(feature = "candidate"))]
        let turbo = false;
        check_tuning_payload(cmd, &reply)?;
        #[cfg(feature = "candidate")]
        let hardware = matches!(cmd, Command::Hardware { .. });
        #[cfg(not(feature = "candidate"))]
        let hardware = false;
        if reply.snapshot.as_ref().is_some_and(|s| {
            s.panel_route != base.panel_route
                || s.linked_fans_only != base.linked_fans_only
                || (!hardware
                    && (s.panel_read != base.panel_read
                        || s.windows_camera != base.windows_camera
                        || s.native_modes != base.native_modes
                        || s.custom_slot != base.custom_slot))
        }) {
            return Err("unexpected panel transport change");
        }
        if !hardware
            && reply
                .snapshot
                .as_ref()
                .is_some_and(|s| s.hardware != base.hardware)
        {
            return Err("unrelated authority change");
        }
        if !hardware
            && !matches!(cmd, Command::Battery(_))
            && reply
                .snapshot
                .as_ref()
                .is_some_and(|s| s.percent != base.percent || s.charge != base.charge)
        {
            return Err("unrelated charge delta");
        }
        #[cfg(feature = "candidate")]
        if matches!(
            cmd,
            Command::Manage { .. } | Command::Layout(_) | Command::SaveMini { .. }
        ) && !(matches!(reply.outcome, Outcome::ConfigurationSaved) && reply.snapshot.is_some()
            || matches!(
                reply.outcome,
                Outcome::Rejected | Outcome::Busy | Outcome::ConfigurationSaveFailed
            ) && reply.snapshot.is_none())
        {
            return Err("invalid local configuration receipt");
        }
        if matches!(cmd, Command::ReadIcc)
            && base.prefs.filter
            && !self.allow_filter_sync
            && reply.snapshot.as_ref().is_some_and(|s| !s.prefs.filter)
        {
            return Err("unexpected filter shutdown");
        }
        if !reply.outcome.allowed(cmd)
            || self.resources.tail != Some(reply.request_id)
            || reply.message.as_ref().is_some_and(|s| {
                s.trim().is_empty() || s.contains('\0') || s.encode_utf16().count() > 1024
            })
        {
            return Err("receipt mismatch");
        }
        #[cfg(feature = "candidate")]
        if !accepted && matches!(cmd, Command::Brightness(_)) {
            if let Some(actual) = &reply.snapshot {
                let mut expected = cmd.apply(base)?;
                expected.brightness = actual.brightness;
                if expected != *actual
                    || !(reply.outcome == Outcome::Unknown
                        || (reply.outcome == Outcome::Rejected && actual.brightness == -1))
                {
                    return Err("invalid brightness failure");
                }
            }
        }
        // Only a fail-closed withdrawal may change runtime state on a failed save.
        let withdrawal = reply.outcome == Outcome::ConfigurationSaveFailed
            && matches!(cmd,Command::Plugin(edit) if edit.withdraws());
        if reply.outcome == Outcome::ConfigurationSaveFailed
            && !withdrawal
            && reply.snapshot.as_ref().is_some_and(|s| s != &self.snapshot)
        {
            return Err("failed configuration cannot publish a new snapshot");
        }
        match &reply.result_facts {
            Some(f)
                if f.valid(cmd)
                    && reply.message.as_deref() == f.message()
                    && f.consistent(reply.outcome) =>
            {
                ()
            }
            None if !cmd.representative() => (),
            _ => return Err("invalid facts"),
        }
        // The snapshot may have arrived in a separate frame before this receipt.
        if accepted
            && !cmd.icc()
            && !matches!(cmd, Command::ApplyCpuFans { .. })
            && reply.snapshot.is_none()
            && self.snapshot.revision > base.revision
        {
            reply.snapshot = Some(self.snapshot.clone());
        }
        // Only an acknowledged edit may change a loaded catalogue. Reconstruct
        // the deterministic item delta and verify it against the wire selection.
        if base.book.valid() {
            if let Some(s) = reply.snapshot.as_mut() {
                let mut book = if accepted
                    && matches!(
                        cmd,
                        Command::Manage { .. } | Command::ApplyTuning(_) | Command::MockProfile(_)
                    ) {
                    cmd.apply(base)?.book
                } else {
                    base.book.clone()
                };
                if !book.items.is_empty()
                    && book.active != base.book.active
                    && matches!(
                        cmd,
                        Command::Manage {
                            edit: TuneEdit::Select(_) | TuneEdit::Delete,
                            ..
                        }
                    )
                {
                    book.saved = s.book.saved;
                }
                #[cfg(feature = "candidate")]
                if matches!(cmd, Command::Hardware { active: true, .. })
                    && reply.outcome == Outcome::ReadbackConfirmed
                    && !base.declarative
                {
                    book.project_turbo(s.book.turbo, Some(&base.book));
                }
                #[cfg(feature = "candidate")]
                if let Some(read) = reply.tuning {
                    validate_projection(&mut book, read, &s.book, base.tuning_read_only())?;
                }
                if !book.valid() || book.selection() != s.book.selection() {
                    return Err("catalogue mismatch");
                }
                s.book = book;
            }
        }
        #[cfg(feature = "candidate")]
        if let Command::Panel { action, .. } = cmd {
            if !cmd.candidate_for(base) {
                return Err("unavailable panel action");
            }
            match (&reply.outcome, &reply.snapshot) {
                (Outcome::CommandSent, None) if !action.mux() => (),
                (Outcome::ReadbackConfirmed, Some(actual)) if action.mux() => {
                    let mut expected = cmd.apply(base)?;
                    expected.panel_mux = actual.panel_mux;
                    if *actual != expected
                        || actual.panel_mux.selected_discrete.is_none()
                        || matches!(action,PanelAction::SetMux(target) if actual.panel_mux.selected_discrete!=Some(*target))
                    {
                        return Err("invalid MUX confirmation");
                    }
                }
                (Outcome::Unknown, Some(actual)) if action.mux() => {
                    let mut expected = cmd.apply(base)?;
                    expected.panel_mux = Default::default();
                    if *actual != expected {
                        return Err("invalid MUX withdrawal");
                    }
                }
                (Outcome::Unknown, None) if !action.mux() => (),
                (Outcome::Rejected | Outcome::Busy, None) => (),
                _ => return Err("invalid panel settlement"),
            }
        } else if !hardware
            && reply
                .snapshot
                .as_ref()
                .is_some_and(|v| v.panel_mux != base.panel_mux)
        {
            return Err("unexpected panel MUX change");
        }
        #[cfg(feature = "candidate")]
        if let Command::Hardware { active, .. } = cmd {
            // A display/charge notification can cross a request. The host
            // retires its id as Busy and publishes no authority delta.
            if (self.snapshot.revision != base.revision && reply.outcome != Outcome::Busy)
                || reply.trial.is_some()
                || reply.icc_catalog.is_some()
            {
                return Err("unexpected control settlement");
            }
            match (reply.outcome, reply.snapshot.as_ref()) {
                (Outcome::Busy | Outcome::Rejected, None) => (),
                (Outcome::ReadbackConfirmed | Outcome::Unknown, Some(s)) => {
                    base.verify_control(*active, reply.outcome, s)?;
                    self.snapshot = reply.snapshot.take().unwrap();
                    self.icc_catalog = None;
                    self.allow_filter_sync = false;
                }
                _ => return Err("invalid control receipt"),
            }
            self.pending = None;
            self.resources.tail = None;
            return Ok(reply);
        }
        if matches!(cmd, Command::ApplyCpuFans { .. }) {
            if !cfg!(feature = "candidate")
                || if accepted {
                    let mut expected = cmd.apply(base)?;
                    let facts = reply
                        .result_facts
                        .as_ref()
                        .and_then(|r| r.tuning.as_ref())
                        .ok_or("missing tuning result")?;
                    facts.clocks.project(&mut expected);
                    reply.outcome != Outcome::ReadbackConfirmed
                        || reply.snapshot.as_ref() != Some(&expected)
                } else {
                    reply.snapshot.is_some()
                }
            {
                return Err("invalid CPU/fan settlement");
            }
        }
        verify_icc(cmd, base, &reply)?;
        #[cfg(feature = "candidate")]
        if cmd.keyboard_rgb() || matches!(cmd, Command::White(_)) {
            if !cmd.candidate_for(base) {
                return Err("keyboard not authorized");
            }
            if accepted {
                if reply.outcome != Outcome::ReadbackConfirmed {
                    return Err("unconfirmed keyboard");
                }
                let actual = reply.snapshot.as_ref().ok_or("missing keyboard readback")?;
                if *actual != cmd.apply(base)? {
                    return Err("mismatched keyboard readback");
                }
            } else if reply.snapshot.is_some() {
                return Err("invalid keyboard failure");
            }
        }
        base.verify_gpu(cmd, &reply)?;
        if matches!(cmd, Command::SetIgpuUnlock(_)) {
            match reply.outcome {
                Outcome::ConfigurationSaved
                    if reply.snapshot.as_ref() == Some(&cmd.apply(base)?) =>
                {
                    ()
                }
                Outcome::ConfigurationSaveFailed | Outcome::Rejected | Outcome::Busy
                    if reply.snapshot.is_none() =>
                {
                    ()
                }
                _ => return Err("invalid GPU preference receipt"),
            }
        }
        #[cfg(feature = "candidate")]
        if turbo && (accepted || reply.snapshot.is_some()) {
            base.verify_turbo(
                cmd,
                reply.snapshot.as_ref().ok_or("missing turbo readback")?,
                reply.outcome,
            )?;
        }
        if let Some(s) = reply.snapshot.as_ref() {
            if !hardware
                && !turbo
                && s.turbo_submode != base.turbo_submode
                && !(accepted
                    && s.mode != 2
                    && s.turbo_submode
                        == openme_model::TurboSubmodeState {
                            active: None,
                            ..base.turbo_submode
                        })
            {
                return Err("unsolicited turbo change");
            }
            if s.mode_pending != base.mode_pending
                && !(accepted
                    && !s.mode_pending
                    && matches!(cmd, Command::Mode(_) | Command::ApplyCpuFans { .. }))
            {
                return Err("unsolicited mode confirmation");
            }
            let race = matches!(cmd, Command::Mode(3))
                && reply.outcome == Outcome::Rejected
                && s.custom.blocked(&s.book, s.tuning_access()) == Some(CustomPrompt::Discrete)
                && base.select_gpu(0).apply(base).as_ref() == Ok(s);
            #[cfg(feature = "candidate")]
            if (s.toggle_caps != base.toggle_caps || s.toggles != base.toggles)
                && !turbo
                && !(accepted && matches!(cmd, Command::Mode(0..=2) | Command::Toggle(_)))
            {
                return Err("unsolicited switch change");
            }
            let gpu_change = matches!(cmd, Command::Gpu { .. } | Command::SetIgpuUnlock(_))
                || (cfg!(feature = "candidate") && matches!(cmd, Command::ReadGpu))
                || (!cfg!(feature = "candidate")
                    && accepted
                    && matches!(
                        cmd,
                        Command::ReadGpu | Command::MockProfile(_) | Command::Mode(1)
                    ));
            if !gpu_change
                && !race
                && (s.switching != base.switching
                    || s.prefs.running_gpu != base.prefs.running_gpu
                    || s.gpu != base.gpu)
            {
                return Err("unsolicited GPU transition");
            }
            if !(accepted
                && matches!(
                    cmd,
                    Command::ApplyTuning(_)
                        | Command::ApplyCpuFans { .. }
                        | Command::Manage { .. }
                        | Command::Mode(3)
                ))
                && s.custom != base.custom
            {
                return Err("unsolicited choice");
            }
            if !turbo && matches!(cmd, Command::Mode(_)) && !accepted && !race && s != base {
                return Err("rejected mode changed state");
            }
        }
        #[cfg(feature = "candidate")]
        if matches!(cmd, Command::LowRefresh(_))
            && (accepted || reply.snapshot.is_some())
            && (reply.outcome != Outcome::Applied
                || reply.snapshot.as_ref() != Some(&cmd.apply(base)?))
        {
            return Err("invalid display policy receipt");
        }
        let trial = self.check_trial(cmd, base, &reply)?;
        let skipped = reply.result_facts.as_ref().is_some_and(|f| f.device == 2);
        if skipped && reply.snapshot.as_ref().is_some_and(|s| s.gpu != base.gpu) {
            return Err("skipped GPU change");
        }
        if accepted
            && !skipped
            && !turbo
            && !(cfg!(feature = "candidate") && matches!(cmd, Command::ReadGpu))
            && matches!(
                cmd,
                Command::Battery(_)
                    | Command::Mode(_)
                    | Command::ReadGpu
                    | Command::Gpu { .. }
                    | Command::White(_)
                    | Command::Brightness(_)
                    | Command::Zone(..)
                    | Command::MockLighting(_)
                    | Command::RgbLevel(_)
            )
        {
            let expected = cmd.apply(base)?;
            #[cfg(feature = "candidate")]
            let mut expected = expected;
            let actual = reply.snapshot.as_ref().ok_or("missing readback")?;
            #[cfg(feature = "candidate")]
            if matches!(cmd, Command::Battery(_)) {
                expected.project_charge_readback(actual)?;
            }
            #[cfg(feature = "candidate")]
            if matches!(cmd, Command::Mode(0..=2))
                && (base.toggle_caps[6]
                    || (base.native_modes && reply.outcome == Outcome::ReadbackConfirmed))
                && (actual.toggle_caps[6] || !actual.toggles[6])
            {
                expected.toggles[6] = actual.toggles[6];
                expected.toggle_caps[6] = actual.toggle_caps[6];
            }
            #[cfg(feature = "candidate")]
            if matches!(cmd, Command::Brightness(_)) {
                if reply.outcome != Outcome::ReadbackConfirmed {
                    return Err("missing brightness confirmation");
                }
                // Only the authenticated driver may settle to a supported step.
                // Keep exact equality for every other field, including revision.
                if reply.message.as_deref() == Some(BRIGHTNESS_STEP)
                    && (10..=100).contains(&actual.brightness)
                {
                    expected.brightness = actual.brightness;
                }
            }
            if expected != *actual {
                return Err("readback mismatch");
            }
        }
        if accepted
            && matches!(
                cmd,
                Command::Manage { .. }
                    | Command::ApplyTuning(_)
                    | Command::ReadTuning
                    | Command::ReadTuningAuto
            )
        {
            let mut expected = cmd.apply(base)?;
            let actual = reply.snapshot.as_ref().ok_or("missing tuning readback")?;
            if !expected.book.items.is_empty()
                && expected.book.active != base.book.active
                && matches!(
                    cmd,
                    Command::Manage {
                        edit: TuneEdit::Select(_) | TuneEdit::Delete,
                        ..
                    }
                )
            {
                expected.book.saved = actual.book.saved;
            }
            #[cfg(feature = "candidate")]
            if let Some(read) = reply.tuning {
                validate_projection(
                    &mut expected.book,
                    read,
                    &actual.book,
                    base.tuning_read_only(),
                )?;
            }
            if *actual != expected {
                return Err("mismatched tuning readback");
            }
        }
        if let Command::Power(op) = cmd {
            #[cfg(feature = "candidate")]
            if !accepted && reply.snapshot.is_some() {
                return Err("unconfirmed power snapshot");
            }
            if accepted {
                let actual = reply.snapshot.as_ref().ok_or("missing power readback")?;
                #[cfg(feature = "candidate")]
                if !op.confirmed_delta(&base.power, &actual.power) {
                    return Err("unexpected power policy change");
                }
                let mut expected = cmd.apply(base)?;
                expected.power.clone_from(&actual.power);
                if *actual != expected || !op.confirmed(&actual.power) {
                    return Err("mismatched power readback");
                }
            }
        }
        if reply.snapshot.as_ref().is_some_and(|s| {
            s.active_theme != base.active_theme
                || (s.plugins != base.plugins
                    && !((accepted || withdrawal) && matches!(cmd, Command::Plugin(_))))
                || (s.options != base.options
                    && !(accepted && matches!(cmd, Command::Preference(_))))
                || (s.maintenance != base.maintenance
                    && !(accepted && matches!(cmd, Command::Maintain(_))))
        }) {
            return Err("unsolicited settings change");
        }
        // These acknowledgements bind the entire submitted state and revision.
        if matches!(
            cmd,
            Command::TestOsd
                | Command::Toggle(_)
                | Command::Plugin(_)
                | Command::Preference(_)
                | Command::Update(_)
                | Command::Maintain(_)
                | Command::Layout(_)
                | Command::SaveMini { .. }
        ) {
            if (accepted || withdrawal) && reply.snapshot.as_ref() != Some(&cmd.apply(base)?) {
                return Err("state acknowledgement mismatch");
            }
        }
        if !matches!(cmd, Command::Plugin(_) | Command::Layout(_)) || !(accepted || withdrawal) {
            if reply
                .snapshot
                .as_ref()
                .is_some_and(|s| s.tiles != self.snapshot.tiles)
            {
                return Err("unsolicited layout change");
            }
        }
        if !accepted
            && (cmd.display_edit()
                || matches!(
                    cmd,
                    Command::Preference(openme_model::service::Preference::RestoreFilter)
                ))
            && reply.snapshot.is_some()
        {
            return Err("failed color command with snapshot");
        }
        if accepted && cmd.display_edit() {
            let mut expected = cmd.apply(base)?;
            let actual = reply.snapshot.as_ref().ok_or("missing color result")?;
            if cfg!(feature = "candidate") {
                if reply.outcome != Outcome::Applied
                    || !actual.color_status.applied(expected.prefs.filter)
                    || (expected.prefs.filter
                        && actual.color_status.gamma == openme_model::ColorStage::Off
                        && expected.prefs.color.active()[3] != openme_model::UNIT)
                {
                    return Err("unconfirmed color result");
                }
                expected.color_status = actual.color_status;
            }
            if &expected != actual {
                return Err("mismatched color result");
            }
        } else if cfg!(feature = "candidate")
            && !cmd.icc()
            && reply.snapshot.as_ref().is_some_and(|s| {
                s.color_status != base.color_status
                    || s.prefs.color != base.prefs.color
                    || s.prefs.filter != base.prefs.filter
                    || s.prefs.icc != base.prefs.icc
                    || (!matches!(cmd, Command::Preference(_))
                        && s.options.restore_filter != base.options.restore_filter)
            })
        {
            return Err("unsolicited color change");
        }
        if let Some(s) = reply.snapshot.take() {
            if !s.valid()
                || (s.mini != self.snapshot.mini
                    && !(accepted && matches!(cmd, Command::SaveMini { .. })))
                || s.display != base.display
                || s.rates != base.rates
                || s.trial != trial
                || (!cmd.finish_trial() && s.last_trial != base.last_trial)
                || (!cmd.finish_trial()
                    && !matches!(cmd, Command::BeginRefresh { .. })
                    && s.refresh != base.refresh)
                || s.revision < self.snapshot.revision
                || (s.revision == self.snapshot.revision && s != self.snapshot && {
                    // A preceding notification can carry the new selection but
                    // only the receipt can confirm its full catalogue delta.
                    let mut projected = s.clone();
                    projected.book = s.book.selection();
                    projected != self.snapshot
                })
            {
                return Err("stale revision");
            }
            self.snapshot = s;
        }
        if cmd.display_edit() || cmd.icc() {
            self.allow_filter_sync =
                cmd.icc_write() && reply.outcome == Outcome::Unknown && base.prefs.filter;
        }
        if cmd.icc() {
            self.icc_catalog = reply.icc_catalog.clone();
        }
        self.resources.trial = trial;
        self.pending = None;
        self.resources.tail = None;
        Ok(reply)
    }
}

pub trait Transport {
    fn exchange(&mut self, bytes: &[u8]) -> Checked<Vec<u8>>;
}
pub struct Client<T> {
    pub session: Session,
    transport: T,
    pub unknown: Option<RequestId>,
}
impl<T> Client<T> {
    pub fn split_mut(&mut self) -> (&mut Session, &mut T) {
        (&mut self.session, &mut self.transport)
    }
    pub fn into_parts(self) -> (Session, T) {
        (self.session, self.transport)
    }
    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }
    pub fn new(session: Session, transport: T) -> Self {
        Self {
            session,
            transport,
            unknown: None,
        }
    }
}
impl<T: Transport> Client<T> {
    pub fn send(&mut self, command: Command) -> Checked<Receipt> {
        let bytes = self.session.request(command)?;
        let reply = self
            .transport
            .exchange(&bytes)
            .and_then(|out| self.session.settle(&out));
        if reply.is_err() {
            self.unknown = self.session.disconnect().unknown
        }
        reply
    }
}

#[cfg(feature = "candidate")]
fn validate_projection(
    book: &mut TuneBook,
    read: TuningBaseline,
    wire: &TuneBook,
    read_only: bool,
) -> Checked<()> {
    if read_only {
        if read.clock_managed
            || read.clock_khz.is_some()
            || read
                .sample
                .is_ok_and(|s| s.standard || s.gpu_power_ready || s.table_ready)
            || wire.selection() != book.selection()
        {
            return Err("read-only tuning changed authority");
        }
        return Ok(());
    }
    let turbo = read.sample.ok().and_then(|s| s.reference());
    if wire.turbo != turbo || !wire.valid_projection() {
        return Err("invalid device tuning limits");
    }
    if book.turbo != turbo {
        book.project_turbo(turbo, Some(wire));
    }
    book.project_factory(read.sample.ok());
    Ok(())
}

fn check_tuning_payload(cmd: &Command, r: &Receipt) -> Checked<()> {
    let read = matches!(cmd, Command::ReadTuning | Command::ReadTuningAuto);
    let ok = read && r.outcome.accepted();
    if ok != r.tuning.is_some()
        || (read && (r.snapshot.is_some() != ok || r.trial.is_some() || r.icc_catalog.is_some()))
        || r.tuning
            .is_some_and(|t| !t.valid() || t.id != r.request_id.0)
    {
        return Err("invalid tuning evidence");
    }
    Ok(())
}

#[test]
fn tuning_evidence_is_bound_to_one_successful_read() {
    let mut r = Receipt {
        request_id: RequestId(9),
        tuning: Some(TuningBaseline::simulated(9, Some([70, 95, 135]))),
        result_facts: None,
        message: None,
        snapshot: None,
        outcome: Outcome::Unknown,
        trial: None,
        icc_catalog: None,
    };
    assert!(check_tuning_payload(&Command::ReadTuning, &r).is_err());
    r.outcome = Outcome::ReadbackConfirmed;
    assert!(check_tuning_payload(&Command::ReadGpu, &r).is_err());
    assert!(check_tuning_payload(&Command::ReadTuning, &r).is_err());
    r.tuning = None;
    r.outcome = Outcome::Rejected;
    assert!(check_tuning_payload(&Command::ReadTuning, &r).is_ok());
}

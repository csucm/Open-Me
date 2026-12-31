//! Admission for operations sharing Windows power plans or the update helper.
//! The platform supplies job state and executes only admitted requests.
use super::*;

impl<B: Backend, S: System> Runtime<B, S> {
    pub(super) fn manage_native_plugins(&mut self, op: NativePluginOp) -> PanelResult {
        let revision = self.current()?.revision;
        let result = if self.phase != Phase::Panel
            || self.writes_frozen()
            || self.sleeping
            || self.pending_write.is_some()
            || self.gpu_busy()
            || self.wake_due.is_some()
            || self.tray_pending
            || self.update
            || self.sys.update_active()
            || self.sys.repair_active()
            || self.current()?.trial.is_some()
            || self.core()?.display_reserved()
        {
            NativePluginState::Busy
        } else if !op.valid(revision) {
            NativePluginState::Stale
        } else {
            self.core()?.native_plugins(op)
        };
        if let NativePluginState::Info {
            items,
            rejected,
            duplicates,
            ..
        } = &result
        {
            self.diagnostics.scanned_plugins = Some(items.len() as u16 + rejected + duplicates);
        }
        if self.current()?.revision != revision {
            self.emit(Wire::Snapshot(self.current()?.clone()))?;
        }
        self.emit(Wire::NativePluginsState(result))
    }

    pub(super) fn manage_storage(&mut self, op: StorageOp) -> PanelResult {
        let offer = self.storage_offer.take();
        let s = self.current()?;
        let revision = s.revision;
        let result = if self.phase != Phase::Panel
            || self.writes_frozen()
            || self.pending_write.is_some()
            || self.sleeping
            || self.wake_due.is_some()
            || self.gpu_busy()
            || self.tray_pending
            || self.update
            || self.sys.update_active()
            || self.sys.repair_active()
            || s.trial.is_some()
            || self
                .core
                .as_ref()
                .is_none_or(|core| core.display_reserved())
        {
            StorageState::Busy
        } else if matches!(op, StorageOp::Confirm { ticket, revision: r, .. }
            if ticket == 0 || r != revision || offer != Some((r, ticket)))
        {
            StorageState::Stale
        } else {
            self.core()?.storage(op)
        };
        if let StorageState::Info(info) = &result {
            self.storage_offer = Some((revision, info.ticket));
        }
        // Stop accepting work before sending the receipt. A broken pipe also
        // drains the resident, without arming an external stop timeout.
        if matches!(result, StorageState::ExitRequired { .. }) {
            self.halt();
        }
        self.emit(Wire::StorageState(result))
    }
    pub(crate) fn mode_changes_blocked(&self) -> bool {
        self.writes_frozen() || self.sys.repair_active() || self.sys.update_preparing()
    }
    // A pending resume itself blocks shutdown. Withdraw preparation first so
    // the resident can restore the previous mode without waiting on the helper.
    pub(crate) fn update_must_yield(&self) -> bool {
        self.sys.update_preparing() && self.wake_due.is_some()
    }
    // All user entry points share this policy, including a tray GPU switch
    // that would first leave Custom. DC protection remains a resident action.
    pub(crate) fn repair_blocks(&self, command: &Command) -> bool {
        self.mode_changes_blocked()
            && (matches!(
                command,
                Command::Power(_)
                    | Command::Preference(Preference::BatteryPerformance)
                    | Command::Mode(_)
                    | Command::PrepareCustomTurbo
                    | Command::TurboSubmode { .. }
                    | Command::ApplyCpuFans { .. }
            ) || self.current().is_ok_and(|s| command.balance_before_igpu(s)))
    }
    pub(super) fn record_repair(&mut self, status: &RepairState) {
        let value = match status {
            RepairState::Running | RepairState::Idle => return,
            RepairState::Finished { result, .. } if result.complete() => Status::Confirmed,
            _ => Status::Unknown,
        };
        self.record(Op::PlanRepair, value);
    }
    pub(super) fn plan_repair(&mut self, op: RepairOp) -> PanelResult {
        let status = match op {
            RepairOp::Poll => self.sys.repair(None),
            RepairOp::Confirm { revision, active } => {
                let s = self.current()?;
                if s.declarative
                    || s.released()
                    || s.revision != revision
                    || active.is_empty()
                    || active != s.power.active_plan
                {
                    RepairState::Stale
                } else if self.phase != Phase::Panel
                    || self.sleeping
                    || self.writes_frozen()
                    || self.update
                    || self.sys.update_active()
                    || self.gpu_busy()
                    || self.wake_due.is_some()
                    || s.trial.is_some()
                    || self
                        .core
                        .as_ref()
                        .is_none_or(|core| core.display_reserved())
                {
                    RepairState::Busy
                } else {
                    let power = s.power.clone();
                    self.sys.repair(Some((revision, power)))
                }
            }
        };
        self.record_repair(&status);
        self.emit(Wire::RepairState(status))
    }
    pub(super) fn community_request(&mut self, op: CommunityOp) -> PanelResult {
        let snapshot = self.current()?;
        if self.phase != Phase::Panel || snapshot.startup_access == StartupAccess::NotInstalled {
            return Err(PanelError::Peer("installed panel required"));
        }
        let op = if (op == CommunityOp::Wake && !snapshot.options.automatic)
            || (self.sys.repair_active() && !matches!(op, CommunityOp::Poll | CommunityOp::Cancel))
        {
            CommunityOp::Poll
        } else {
            op
        };
        use openme_protocol::diagnostics::{Activity, ResultCode};
        let action = match &op {
            CommunityOp::Check | CommunityOp::Wake => Some(Activity::Check),
            CommunityOp::Download(_) => Some(Activity::Download),
            CommunityOp::Cancel => Some(Activity::Cancel),
            _ => None,
        };
        if let Some(action) = action {
            self.diagnostics.trace(action, ResultCode::Sent);
        }
        let state = self.sys.community(op);
        self.diagnostics.update(state.phase);
        self.emit(Wire::CommunityState(state))
    }
    pub fn start_update(&mut self) -> Checked<()> {
        if self.sys.repair_active() {
            return Err("repair pending");
        }
        self.drain.start_update()?;
        self.update = true;
        Ok(())
    }
}

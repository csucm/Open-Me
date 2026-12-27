//! Device-bound targets are separate from live mode projection. A reset
//! permit is private to this one owner transaction, never an IPC capability.
use super::{
    mode::{ResetPermit, RestoreResult},
    quick::{startup_target, supply_ok},
    *,
};
use crate::storage::CustomRestore;

impl Physical {
    pub(super) fn permit_reset(
        &self,
        enabled: bool,
        target: Option<usize>,
        before: Option<ModeEvidence>,
        ac: Option<bool>,
    ) -> Result<ResetPermit, RestoreResult> {
        if !enabled {
            return Err(RestoreResult::Disabled);
        }
        if target.is_none() {
            return Err(RestoreResult::NoValidRecord);
        }
        if !self.platform.standard_modes
            || !before.is_some_and(ModeEvidence::reset_image)
            || !self.native_switch()
        {
            return Err(RestoreResult::Unsupported);
        }
        ResetPermit::issue(
            enabled,
            self.platform.standard_modes,
            target,
            before,
            (self.platform.current_mode)(),
            (ac, self.read(0x07cc)),
            self.battery_performance,
        )
    }
    pub(super) fn reset_supply(&self, permit: ResetPermit) -> bool {
        (self.platform.ac_online)() == Some(permit.ac) && self.read(0x07cc) == Some(permit.power)
    }
    fn preflight_custom(&mut self, s: &Snapshot, row: &CustomRestore) -> bool {
        if s.startup_clock_warning
            || !s.switching.status.confirmed()
            || (s.tuning_access().discrete && !(self.platform.awake)())
            || self.controlled_route().is_none()
            || (self.platform.tuning_route)() != self.platform.route
            || !(self.tuning_allowed() || self.compatible_fans())
        {
            return false;
        }
        let b = self.read_tuning(1, s.tuning_access().discrete, s.switching.epoch, true);
        self.discard_tuning();
        let Ok(sample) = b.sample else {
            return false;
        };
        let mut check = s.clone();
        let disk = self.stored_tuning();
        check
            .book
            .project_turbo(sample.reference(), disk.as_ref().map(|x| &x.book));
        check.book.project_factory(Some(sample));
        row.permits_preparation(&check, b)
    }
    pub(super) fn apply_reset(
        &mut self,
        s: &Snapshot,
        permit: ResetPermit,
        row: Option<&CustomRestore>,
        link: bool,
    ) -> Checked<usize> {
        let n = permit.target.min(2);
        if self.owned_gpu.get().is_some()
            || self.owns_clocks()
            || !self.reset_supply(permit)
            || (permit.target == 3 && !row.is_some_and(|r| self.preflight_custom(s, r)))
            || !self.native_switch()
        {
            return Err("reset prerequisites not confirmed");
        }
        self.restoring = Some(n);
        self.reset = Some(permit);
        let write = crate::boundary(std::panic::AssertUnwindSafe(|| self.control(n, None, link)));
        self.reset = None;
        self.restoring = None;
        write?;
        if !self.native_switch()
            || !self.reset_supply(permit)
            || !(self.platform.current_mode)()
                .is_some_and(|e| e.classify(true) == mode::Mode::Latched(n))
        {
            return Err("reset readback mismatch");
        }
        Ok(n)
    }
    pub(super) fn restore_at_startup(
        &mut self,
        s: &mut Snapshot,
        link: bool,
    ) -> (Option<CustomRestore>, bool, Option<CustomRestore>) {
        let enabled = s.options.restore_mode;
        let standard = self.platform.standard_modes;
        let saved = standard
            .then(|| {
                self.store
                    .factory_mode(&self.platform.device_key, self.platform.control)
            })
            .flatten();
        use super::mode::{decide, settled, Mode};
        let original = saved.as_ref().map(|(_, n, _)| *n);
        let before = self.platform.initial_mode;
        let observed = before
            .map(|e| e.classify(standard))
            .unwrap_or(Mode::Ambiguous);
        let ac = (self.platform.ac_online)();

        let target = original.map(|n| startup_target(n, ac, self.battery_performance));
        if s.mode_unknown() {
            let row = saved.as_ref().and_then(|(_, _, r)| r.as_ref());
            let result = self
                .permit_reset(enabled, target, before, ac)
                .and_then(|permit| {
                    self.apply_reset(s, permit, row, link)
                        .map_err(|_| RestoreResult::Unconfirmed)
                });
            eprintln!("mode.restore reset={result:?} saved={original:?} target={target:?}");
            if let Ok(confirmed) = result {
                s.mode = confirmed;
                s.mode_pending = false;
                let custom = target == Some(3);
                return (row.filter(|_| custom).cloned(), !custom, None);
            }
            return (None, false, None);
        }

        let power = self.read(0x07cc);
        let supply = target.is_some_and(|n| supply_ok(n, self.battery_performance, ac, power));
        let mut after = None;
        let mut attempted = false;
        let stable = before.is_some()
            && target.is_some()
            && self.native_switch()
            && (self.platform.current_mode)().map(ModeEvidence::masks)
                == before.map(ModeEvidence::masks)
            && self.same();
        let custom_live = before.and_then(|v| v.startup(standard)) == Some(3);
        let custom = saved.as_ref().and_then(|(_, _, row)| row.as_ref());
        if stable && custom_live && self.gpu_power_platform() {
            if let (Some(owner), Some((id, _)), Some(image)) = (
                custom.and_then(|r| r.owner),
                (self.platform.device_state)(),
                quick::observed_gpu_image(),
            ) {
                if owner.matches(id, image) && self.gpu_device(id, true) {
                    self.owned_gpu.set(Some(owner));
                }
            }
        }
        let pending = (enabled
            && stable
            && supply
            && target == Some(3)
            && (custom_live || matches!(observed, Mode::Latched(_) | Mode::UnlatchedDefault)))
        .then(|| custom.cloned())
        .flatten();
        let decision =
            if enabled && stable && custom_live && supply && target.is_some_and(|n| n < 3) {
                Ok(target.unwrap())
            } else if pending.is_some() {
                Err(RestoreResult::CustomPending)
            } else {
                decide(enabled, standard, target, observed, supply, stable)
            };
        let reason = match decision {
            Err(r) => r,
            Ok(n) => {
                self.restoring = Some(n);
                attempted = true;
                let ok = self.control(n, None, link).is_ok();
                self.restoring = None;
                after = (self.platform.current_mode)().filter(|_| self.native_switch());
                project_readback(s, after, standard);
                settled(
                    ok,
                    after
                        .map(|v| v.classify(standard))
                        .unwrap_or(Mode::Ambiguous),
                    n,
                )
            }
        };
        let status = if attempted { reason.label() } else { "skipped" };
        eprintln!(
            "mode.restore {}",
            serde_json::json!({
              "enabled":enabled,"standard":standard,"status":status,"mode":s.mode,"reason":reason.label(),
              "observed":format!("{observed:?}"),"saved":original,"target":target,"projected":s.mode,"attempted":attempted,
              "ac":ac,"ec_power":power.map(|p|p&63),"supply_ok":supply,
              "before":before.map(ModeEvidence::masks),"after":after.map(ModeEvidence::masks)
            })
        );
        let standard_confirmed =
            enabled && stable && target == Some(s.mode) && s.mode < 3 && reason.verified();
        // A boot preference does not grant authority for future wakes.
        let observed_row = (stable && custom_live && !attempted)
            .then(|| custom.cloned())
            .flatten();
        (pending, standard_confirmed, observed_row)
    }
}

// A failed read after an attempted change invalidates the pre-write label.
fn project_readback(s: &mut Snapshot, after: Option<ModeEvidence>, standard: bool) {
    let live = after.and_then(|e| e.projected(standard));
    s.mode = live.unwrap_or(openme_model::MODE_UNKNOWN);
    s.mode_pending = live.is_none();
}

#[test]
fn q61_readback_loss_cannot_leave_the_old_mode_selected() {
    let mut s = openme_core_domain::SimHost::isolated(
        0,
        openme_protocol::OperationLease {
            generation: openme_protocol::SessionGeneration(1),
            serial: 1,
        },
    )
    .unwrap()
    .current()
    .clone();
    s.custom.applied = None;
    s.custom_targets = Default::default();
    project_readback(&mut s, None, true);
    assert!(s.mode_pending && s.mode_unknown() && s.valid());
    project_readback(
        &mut s,
        Some(ModeEvidence([1, 0x10, 16, 0x83, 32, 0, 64, 0, 0, 0, 0])),
        true,
    );
    assert!(!s.mode_pending && s.mode == 2 && s.valid());
}

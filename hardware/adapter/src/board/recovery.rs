//! Device-bound startup preferences are never hardware observations.
use super::{
    mode::RestoreResult,
    quick::{startup_target, supply_ok},
    *,
};
use crate::storage::CustomRestore;

// Use the same identity-bound, double-sampled route as foreground tuning.
// No fallback to a cached selection or to the legacy single-topology reader.
pub(super) fn confirmed_route(
    expected: Option<Route>,
    native: bool,
    awake: impl FnOnce() -> bool,
    read: impl FnOnce() -> Option<Route>,
) -> Option<Route> {
    let route = expected?;
    if !native || route == Route::Discrete && !awake() {
        return None;
    }
    read().filter(|r| *r == route)
}

// The same decision gates both a direct preset and deferred custom recovery.
// A live custom owner may still be identified by the read-only path below.
fn startup_action(
    auto: bool,
    enabled: bool,
    target: Option<usize>,
    observed: mode::Mode,
    stable: bool,
    supply: bool,
    custom_live: bool,
    has_row: bool,
) -> Result<usize, RestoreResult> {
    use mode::Mode;
    if !auto {
        return Err(RestoreResult::Unsupported);
    }
    if enabled && stable && supply {
        if target == Some(3) && has_row && (custom_live || matches!(observed, Mode::Factory(_))) {
            return Err(RestoreResult::CustomPending);
        }
        if let Some(n @ 0..=2) = target.filter(|_| custom_live) {
            return Ok(n);
        }
    }
    mode::decide(enabled, auto, target, observed, supply, stable)
}

impl Physical {
    pub(super) fn restore_at_startup(
        &mut self,
        s: &mut Snapshot,
        link: bool,
    ) -> (Option<CustomRestore>, bool, Option<CustomRestore>) {
        let enabled = s.options.restore_mode;
        let standard = self.platform.native_modes;
        let auto = standard && self.automatic_factory();
        let saved = standard
            .then(|| {
                self.store
                    .mode_record(&self.platform.device_key, self.platform.control)
            })
            .flatten();
        use super::mode::{settled, Mode};
        let original = saved.as_ref().map(|(_, n, _, _)| *n);
        let replay = saved.as_ref().is_some_and(|(_, _, _, exact)| *exact);
        let before = self.platform.initial_mode;
        let observed = before
            .map(|e| e.classify(standard))
            .unwrap_or(Mode::Ambiguous);
        let ac = (self.platform.ac_online)();

        let target = original.map(|n| startup_target(n, ac, self.battery_performance));
        if s.mode_unknown() {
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
        let custom = saved.as_ref().and_then(|(_, _, row, _)| row.as_ref());
        if stable && custom_live && self.gpu_power_platform() {
            if let (Some(owner), Some((id, _)), Some(image)) = (
                custom.and_then(|r| r.releasable_gpu()),
                (self.platform.device_state)(),
                quick::observed_gpu_image(),
            ) {
                if owner.matches(id, image)
                    && self.gpu_device(id, true)
                    && quick::observed_gpu_image() == Some(image)
                    && self.native_switch()
                {
                    self.owned_gpu.set(Some(owner));
                }
            }
        }
        if !replay && custom.is_some() {
            // An old interpolated curve is not a target for startup or wake.
            return (None, false, None);
        }
        let decision = startup_action(
            auto,
            enabled,
            target,
            observed,
            stable,
            supply,
            custom_live,
            custom.is_some(),
        );
        let pending = (decision == Err(RestoreResult::CustomPending))
            .then(|| custom.cloned())
            .flatten();
        let reason = match decision {
            Err(r) => r,
            Ok(n) => {
                self.restoring = Some(n);
                attempted = true;
                let ok = self.control(n, link).is_ok();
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
    let live = after.and_then(|e| e.startup(standard));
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

#[test]
fn r29_controlled_route_uses_only_bound_native_evidence() {
    use Route::*;
    assert_eq!(
        confirmed_route(
            Some(Hybrid),
            true,
            || panic!("must not wake"),
            || Some(Hybrid)
        ),
        Some(Hybrid)
    );
    assert_eq!(
        confirmed_route(Some(Hybrid), true, || true, || Some(Discrete)),
        None
    );
    assert_eq!(confirmed_route(Some(Hybrid), true, || true, || None), None);
    assert_eq!(
        confirmed_route(Some(Hybrid), false, || true, || panic!("legacy")),
        None
    );
    assert_eq!(
        confirmed_route(None, true, || true, || panic!("missing")),
        None
    );
    assert_eq!(
        confirmed_route(Some(Discrete), true, || false, || panic!("asleep")),
        None
    );
    assert_eq!(
        confirmed_route(Some(Discrete), true, || true, || Some(Discrete)),
        Some(Discrete)
    );
}

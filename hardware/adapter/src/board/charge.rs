//! Native Tongfang thresholds, closed storage mailbox and ownership-checked gate.
use super::turbo::{StorageResult, StoredLimit};
use super::*;
use crate::storage::LimitStamp;
use openme_protocol::diagnostics::{ChargeAdmission, ChargeIssue};
use openme_protocol::{ChargeObservation, ChargePhase, ChargeState, Signal};
use serde_json::json;
use std::time::{Duration, Instant};

// BatteryProtection selects with bits 4/5. Bit 0 is shared with older
// management firmware and is neither owned nor synthesized by this writer.
const MASK: u8 = 0x30;
const UP: u16 = ec::ADDR_BATTERY_LIMIT_UP;
const DOWN: u16 = ec::ADDR_BATTERY_LIMIT_DOWN;
const MODE: u16 = ec::ADDR_BATTERY_PROTECTION_MODE;
const OVERRIDE: u16 = 0x0770;
const GATE: u16 = 0x0742;
const _: () = assert!(UP == 0x07b9 && DOWN == 0x07d0 && MODE == 0x07a6 && OVERRIDE == 0x0770);

fn selector(target: u8) -> Option<u8> {
    match target {
        60 => Some(0x20),
        80 => Some(0x10),
        100 => Some(0),
        _ => None,
    }
}
/// UP and MODE must come from the same successful read. DOWN is optional.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Thresholds {
    pub up: u8,
    pub down: Option<u8>,
    pub mode: u8,
}
impl From<[u8; 3]> for Thresholds {
    fn from([up, down, mode]: [u8; 3]) -> Self {
        Self {
            up,
            down: Some(down),
            mode,
        }
    }
}
pub(super) fn diagnostic(raw: Option<Thresholds>) -> openme_protocol::diagnostics::ChargeBytes {
    openme_protocol::diagnostics::ChargeBytes::from_read(
        raw.map(|r| [r.up, r.mode]),
        raw.and_then(|r| r.down),
    )
}
fn reset(Thresholds { up, down, mode }: Thresholds) -> bool {
    up == 0
        && down == Some(0)
        && mode & !(0x31 | 0x08) == 0
        && matches!(mode & 0x31, 0 | 1 | 17 | 33)
}
fn threshold(raw: impl Into<Thresholds>, control: [u8; 4]) -> Option<u8> {
    let Thresholds { up, mode, .. } = raw.into();
    if up == 255 || mode == 255 {
        return None;
    }
    let target = up & 0x7f;
    let actual = mode & MASK;
    let expected = selector(target)?;
    // Only the observed selector quirks depend on the EC project.
    let compatible = match (control[0], target) {
        (26, 80) => matches!(mode & 0x31, 1 | 33),
        (16, 60 | 80) => mode & 0x31 == 1,
        _ => false,
    };
    (actual == expected || (compatible && family::charge_control(control))).then_some(target)
}
pub fn charge_observation(
    control: [u8; 4],
    bytes: usize,
    native: bool,
    raw: Option<Thresholds>,
    _support6: Option<u8>,
) -> (Battery, Option<u8>, ChargeAdmission) {
    use ChargeAdmission::*;
    let percent = raw.and_then(|r| threshold(r, control));
    let admission = match raw {
        _ if !native || bytes < 80 || !family::charge_control(control) => Ineligible,
        None => Missing,
        Some(_) if percent.is_some() => Preset,
        Some(v) if reset(v) => CleanReset,
        Some(v) if v.up == 255 || v.mode == 255 => Sentinel,
        // An unfamiliar image is never evidence of an existing limit or
        // permission to replay preferences. Support flags are diagnostic.
        Some(_) => ManualUnrecognized,
    };
    let route = if matches!(admission, Preset | CleanReset) || admission.manual_only() {
        Battery::Confirmed
    } else {
        Battery::Pending
    };
    (route, percent, admission)
}

trait Registers {
    fn support6(&mut self) -> Option<u8>;
    fn authorized(&self) -> bool;
    fn report_read(&self, _view: &Reading) {}
    fn read(&mut self) -> Option<Thresholds>;
    fn write_upper(&mut self, value: u8) -> bool;
    fn write_lower(&mut self, value: u8) -> bool;
    fn modify_mode(&mut self, edit: impl FnOnce(u8) -> u8) -> bool;
}
impl Registers for &Physical {
    fn authorized(&self) -> bool {
        self.charge_authorized()
    }
    fn support6(&mut self) -> Option<u8> {
        observed([0x078e]).map(|[v]| v)
    }
    fn report_read(&self, view: &Reading) {
        self.report_charge("battery.read", view);
    }
    fn read(&mut self) -> Option<Thresholds> {
        self.charge_bytes()
    }
    fn write_upper(&mut self, value: u8) -> bool {
        self.charge_authorized() && ec::wmi_write_ec(UP, value)
    }
    fn write_lower(&mut self, value: u8) -> bool {
        self.charge_authorized() && ec::wmi_write_ec(DOWN, value)
    }
    fn modify_mode(&mut self, edit: impl FnOnce(u8) -> u8) -> bool {
        self.charge_authorized() && ec::wmi_modify_ec_checked(MODE, edit).is_some()
    }
}
#[derive(Debug)]
pub(super) struct Reading {
    pub(super) capability: Battery,
    pub(super) percent: Option<u8>,
    pub(super) result: ChargeResult,
    raw: Option<Thresholds>,
    initial: Option<Thresholds>,
    admission: ChargeAdmission,
    explicit: bool,
    issue: Option<ChargeIssue>,
    recheck: Option<Option<Thresholds>>,
    recheck_support6: Option<u8>,
    support6: Option<u8>,
    restored: bool,
    lower_sent: Option<bool>,
    target: Option<u8>,
}
fn transaction(
    io: &mut impl Registers,
    control: [u8; 4],
    bytes: usize,
    native: bool,
    stored: Option<u8>,
    request: Option<u8>,
) -> Reading {
    let raw = io.read();
    let support6 = io.support6();
    let stored = stored.filter(|v| matches!(v, 60 | 80));
    let (capability, percent, admission) =
        charge_observation(control, bytes, native, raw, support6);
    let mut view = Reading {
        capability,
        percent,
        result: ChargeResult::Denied,
        raw,
        initial: raw,
        admission,
        explicit: request.is_some(),
        issue: (capability != Battery::Confirmed).then_some(ChargeIssue::NotAdmitted),
        recheck: None,
        recheck_support6: None,
        support6,
        restored: false,
        lower_sent: None,
        target: request,
    };
    if request.is_none() {
        io.report_read(&view);
    }
    let Some(before) = raw.filter(|_| capability == Battery::Confirmed) else {
        return view;
    };
    // A valid external target always wins. There is no periodic restore loop.
    let Some(target) = request.or_else(|| stored.filter(|_| reset(before))) else {
        return view;
    };
    view.target = Some(target);
    use ChargeIssue::*;
    let Some(bits) = selector(target) else {
        view.issue = Some(InvalidTarget);
        return view;
    };
    let current = io.read();
    view.recheck = Some(current);
    if admission.manual_only() {
        view.recheck_support6 = io.support6();
    }
    let (cap, pct, _) = charge_observation(control, bytes, native, current, view.recheck_support6);
    view.capability = cap;
    view.percent = pct;
    view.issue = match current {
        None => Some(RecheckMissing),
        Some(v) if v.up != before.up || v.mode != before.mode || (reset(before) && v != before) => {
            Some(SampleChanged)
        }
        _ if cap != Battery::Confirmed => Some(CapabilityChanged),
        _ if !io.authorized() => Some(IdentityChanged),
        _ => None,
    };
    if view.issue.is_some() {
        view.raw = current;
        return view;
    }
    if !io.write_upper(target) {
        view.issue = Some(UpperWrite);
    } else {
        view.lower_sent = Some(io.write_lower(target - 5));
        let mut matched = None;
        let modified = io.modify_mode(|cur| {
            matched = Some(cur == before.mode);
            if cur == before.mode {
                (cur & !MASK) | bits
            } else {
                cur
            }
        });
        if matched == Some(false) {
            view.issue = Some(SelectorChanged);
        } else if !modified || matched != Some(true) {
            view.issue = Some(SelectorWrite);
        }
    }
    view.raw = io.read();
    if view.issue.is_none() {
        view.issue = match view.raw {
            None => Some(ReadbackMissing),
            Some(_) if !io.authorized() => Some(IdentityChanged),
            Some(after) if (after.mode ^ before.mode) & !MASK != 0 => Some(SharedBitsChanged),
            Some(after) if threshold(after, control) != Some(target) => Some(ReadbackMismatch),
            _ => None,
        };
    }
    if view.issue.is_none() {
        view.result = ChargeResult::Verified(target);
        view.percent = Some(target);
        view.restored = request.is_none();
    } else {
        view.result = ChargeResult::Unconfirmed;
        view.percent = None;
        view.capability = Battery::Pending;
    }
    view
}

#[derive(Clone, Copy, Debug)]
struct Evidence {
    gate: u8,
    slot: u8,
    raw: Thresholds,
}
impl Evidence {
    fn active(self) -> bool {
        self.gate != 255 && self.gate & 4 != 0
    }
    fn matches(self, target: u8) -> bool {
        self.raw.up & 127 == target
    }
    fn effective(self) -> bool {
        self.active() || self.raw.up & 128 != 0
    }
}
trait GateIo {
    fn override_allowed(&self) -> bool;
    // None includes changed identity. No register is writable without this evidence.
    fn evidence(&mut self) -> Option<Evidence>;
    fn release_slot(&mut self) -> Option<bool>;
}
impl GateIo for &Physical {
    fn override_allowed(&self) -> bool {
        let p = &self.platform;
        family::override_eligible(&p.identity, p.control, p.charge_nvram)
    }
    fn evidence(&mut self) -> Option<Evidence> {
        if !self.charge_authorized() || self.platform.turbo.busy() {
            return None;
        }
        let [gate, slot, up, mode] = observed([GATE, OVERRIDE, UP, MODE])?;
        if gate == 255
            || !self.charge_authorized()
            || threshold([up, 0, mode], self.platform.control).is_none()
        {
            return None;
        }
        // DOWN is not required for a gate decision.
        let down = observed([DOWN]).map(|[n]| n);
        if !self.charge_authorized() {
            return None;
        }
        Some(Evidence {
            gate,
            slot,
            raw: Thresholds { up, down, mode },
        })
    }
    fn release_slot(&mut self) -> Option<bool> {
        if !self.override_allowed() || !self.charge_authorized() {
            return None;
        }
        let mut matched = false;
        let wrote = ec::wmi_modify_ec_checked(OVERRIDE, |cur| {
            matched = cur == 4;
            if matched {
                0xff
            } else {
                cur
            }
        });
        matched.then(|| {
            wrote == Some(0xff) && observed([OVERRIDE]) == Some([0xff]) && self.charge_authorized()
        })
    }
}

use openme_protocol::diagnostics::GateOutcome as GateResult;

// Legacy receipts can only authorize a release. No preference, signal or
// mailbox failure can acquire an empty platform override.
fn apply_gate(io: &mut impl GateIo, target: u8, owned: bool, automatic: bool) -> GateResult {
    use GateResult::*;
    let Some(v) = io.evidence().filter(|v| v.matches(target)) else {
        return Failed;
    };
    match target {
        60 | 80 | 100 if v.slot == 4 && owned && io.override_allowed() => {
            if automatic && target != 100 {
                Retained {
                    active: v.effective(),
                }
            } else if !automatic && io.release_slot() == Some(true) {
                Reverted
            } else {
                Failed
            }
        }
        100 if v.slot != 255 => Failed,
        60 | 80 if v.effective() => Native,
        _ => Unowned,
    }
}
#[derive(Debug, Clone, Copy)]
pub(super) struct Watch {
    target: u8,
    generation: u64,
    started: Instant,
    final_check: bool,
    holds_slot: bool,
    stored: bool,
}
impl Watch {
    pub(super) fn deadline(self) -> Instant {
        self.started + Duration::from_secs(if self.final_check { 7 } else { 2 })
    }
}
#[derive(Default)]
pub(super) struct GateState {
    pub(super) watch: Option<Watch>,
    pub(super) owned: bool,
    generation: u64,
    device: String,
    control: [u8; 4],
    prior: Option<LimitStamp>,
    receipt: Option<LimitStamp>,
    step: Option<openme_protocol::diagnostics::MailboxStep>,
    detail: Option<openme_protocol::diagnostics::ProbeDetail>,
    mailbox: Option<StorageResult>,
    outcome: Option<GateResult>,
    pub(super) state: ChargeState,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Path {
    Observe,
    PreserveUnowned,
    Mailbox(StoredLimit),
    Abort,
}

// A pre-existing 04 is not a failed release if neither receipt authorizes
// cleanup. Confirm only the threshold, never ownership or physical charging.
fn preserve_unowned(
    view: &Reading,
    pre: Option<Evidence>,
    receipt: Option<LimitStamp>,
    saved: Option<LimitStamp>,
) -> bool {
    view.explicit
        && view.result == ChargeResult::Verified(100)
        && ![receipt, saved]
            .into_iter()
            .flatten()
            .any(|r| r.gate || r.storage)
        && pre.is_some_and(|e| {
            e.slot == 4
                && view
                    .initial
                    .is_some_and(|raw| raw.up == e.raw.up && raw.mode == e.raw.mode)
        })
}

fn final_slot_matches(target: u8, preserved: bool, slot: u8) -> bool {
    target != 100 || slot == if preserved { 4 } else { 255 }
}

fn next_path(v: Evidence, target: u8, manual: bool, storage_owned: bool, released: bool) -> Path {
    if !v.matches(target) {
        return Path::Abort;
    }
    match target {
        100 if !manual || v.slot != 255 => Path::Abort,
        100 if storage_owned => Path::Mailbox(StoredLimit::Clear),
        100 => Path::Observe,
        60 | 80 if !manual => Path::Observe,
        // A signal may belong to the previous stored target or legacy override.
        60 | 80 if !storage_owned && !released && v.effective() => Path::Observe,
        60 => Path::Mailbox(StoredLimit::Sixty),
        80 => Path::Mailbox(StoredLimit::Eighty),
        _ => Path::Abort,
    }
}
fn after_mailbox(limit: StoredLimit, result: StorageResult, storage_owned: bool) -> Path {
    match (limit, result) {
        (_, StorageResult::Verified) => Path::Observe,
        (StoredLimit::Sixty | StoredLimit::Eighty, StorageResult::Unavailable)
            if !storage_owned =>
        {
            Path::Observe
        }
        _ => Path::Abort,
    }
}
fn owns_live_slot(
    receipt: Option<LimitStamp>,
    before: Option<Evidence>,
    initial: Option<Thresholds>,
    control: [u8; 4],
) -> bool {
    receipt.is_some_and(|r| {
        r.bound(control)
            && r.gate
            && matches!(r.percent, 60 | 80)
            && initial.and_then(|raw| threshold(raw, control)) == Some(r.percent)
            && before.is_some_and(|e| {
                e.slot == 4
                    && e.matches(r.percent)
                    && initial.is_some_and(|raw| raw.mode == e.raw.mode)
            })
    })
}
fn repair_target(view: &Reading, intent: Option<(u8, bool)>) -> Option<u8> {
    let (target, eligible) = intent?;
    (view.capability == Battery::Confirmed
        && view.result == ChargeResult::Denied
        && eligible
        && matches!(target, 60 | 80)
        && view.percent == Some(target))
    .then_some(target)
}

// A bound preference permits threshold restoration only on a clean reset.
fn repair_intent(saved: Option<LimitStamp>, control: [u8; 4], eligible: bool) -> Option<u8> {
    let r = saved?;
    (eligible && r.bound(control) && matches!(r.percent, 60 | 80)).then_some(r.percent)
}

fn settle_gate(view: &mut Reading, result: GateResult) {
    if result == GateResult::Failed && matches!(view.result, ChargeResult::Verified(_)) {
        view.result = ChargeResult::Unconfirmed;
        view.percent = None;
        view.issue = Some(ChargeIssue::GateUnconfirmed);
        view.restored = false;
    }
}
impl GateState {
    fn invalidate(&mut self) {
        self.watch = None;
        self.generation = self
            .generation
            .checked_add(1)
            .expect("charge generation exhausted");
    }
    fn arm(&mut self, target: u8, stored: bool) {
        self.watch = Some(Watch {
            target,
            generation: self.generation,
            started: Instant::now(),
            final_check: false,
            holds_slot: self.owned,
            stored,
        });
    }
    fn begin(
        &mut self,
        io: &mut impl GateIo,
        target: u8,
        previous: bool,
        repair: bool,
    ) -> GateResult {
        self.invalidate();
        let result = apply_gate(io, target, previous, repair);
        self.owned = matches!(result, GateResult::Retained { .. });
        if self.owned && !matches!(result, GateResult::Retained { active: true } if repair) {
            self.arm(target, false);
        }
        result
    }
    fn settle_path(
        &mut self,
        io: &mut impl GateIo,
        path: Path,
        sample: Option<Evidence>,
        target: u8,
        previous: bool,
        manual: bool,
        released: bool,
    ) -> GateResult {
        let Some(v) = sample.filter(|v| v.matches(target)) else {
            return GateResult::Failed;
        };
        if path == Path::PreserveUnowned {
            return if manual
                && target == 100
                && !previous
                && !released
                && v.slot == 4
                && self.mailbox.is_none()
            {
                GateResult::Unowned
            } else {
                GateResult::Failed
            };
        }
        if path != Path::Observe
            || (released && v.slot != 255)
            || (target == 100 && (!manual || v.slot != 255))
        {
            return GateResult::Failed;
        }
        if !manual && previous && v.slot == 4 {
            return self.begin(io, target, true, true);
        }
        // After a storage change an already high signal may still describe
        // the prior target. Require a later sample before reporting effect.
        if target != 100
            && (released || self.mailbox == Some(StorageResult::Verified) || !v.effective())
        {
            self.arm(target, self.mailbox == Some(StorageResult::Verified));
        }
        if released {
            GateResult::Reverted
        } else if target != 100 && self.watch.is_none() && v.effective() {
            GateResult::Native
        } else {
            GateResult::Unowned
        }
    }
    fn legacy_current(&self, disk: Option<LimitStamp>) -> bool {
        disk.is_some_and(|r| {
            r.gate
                && r.bound(self.control)
                && self.receipt == disk
                && self.prior == disk
                && self
                    .watch
                    .is_some_and(|w| w.holds_slot && w.target == r.percent)
        })
    }
    fn finish(&mut self) -> Option<Instant> {
        if !self.watch?.holds_slot {
            self.watch = None;
            return None;
        }
        let plan = self.watch.as_mut()?;
        plan.final_check = true;
        Some(plan.deadline())
    }
    fn check(
        &mut self,
        io: &mut impl GateIo,
        now: Instant,
    ) -> Option<(Watch, Option<Evidence>, bool)> {
        let plan = self.watch?;
        if plan.generation != self.generation || now < plan.deadline() {
            return None;
        }
        self.watch = None;
        let v = io.evidence();
        let mut reverted = false;
        if !plan.holds_slot {
            if v.is_some_and(|e| e.matches(plan.target) && !e.effective()) {
                if !plan.final_check {
                    self.watch = Some(Watch {
                        final_check: true,
                        ..plan
                    });
                }
            }
            return Some((plan, v, false));
        }
        if let Some(current) = v.filter(|v| self.owned && v.matches(plan.target) && v.slot == 4) {
            if !current.effective() {
                if plan.final_check {
                    // The second sample can become active or lose the slot.
                    // Neither case permits cleanup based on the stale first read.
                    let last = io.evidence();
                    let Some(still) = last.filter(|e| e.matches(plan.target) && e.slot == 4) else {
                        self.owned = false;
                        return Some((plan, last, false));
                    };
                    if still.effective() {
                        return Some((plan, last, false));
                    }
                    match io.release_slot() {
                        Some(true) => {
                            reverted = true;
                            self.owned = false;
                        }
                        None => {
                            self.owned = false;
                            return Some((plan, None, false));
                        }
                        // A negative acknowledgement is not a verified release.
                        Some(false) => {}
                    }
                } else {
                    self.watch = Some(Watch {
                        final_check: true,
                        ..plan
                    });
                }
            }
        } else {
            self.owned = false;
        }
        Some((plan, v, reverted))
    }
}
// Keep successful diagnostic bytes if a batch fails. These fallbacks never
// feed capability checks, write verification or ownership decisions.
fn diagnostic_bytes<const N: usize>(keys: [u16; N]) -> [Option<u8>; N] {
    observed(keys)
        .map(|v| v.map(Some))
        .unwrap_or_else(|| keys.map(|key| observed([key]).map(|v| v[0])))
}
impl Physical {
    pub(super) fn commit_charge(&mut self, target: u8) -> Save {
        let p = &self.platform;
        let Some(next) = self.gate.receipt.filter(|r| {
            r.percent == target
                && r.bound(p.control)
                && self.gate.device == p.device_key
                && self.gate.control == p.control
        }) else {
            return Save::Blocked;
        };
        let result = self.store.commit_limit(
            &p.device_key,
            [p.control[2], p.control[3]],
            next,
            self.gate.prior,
        );
        if result == Save::Saved {
            self.gate.prior = Some(next);
        }
        result
    }
    // The actor runs checks inline, never handing a timer callback a device handle.
    pub(super) fn finish_effect(&mut self) {
        if let Some(deadline) = self.gate.finish() {
            let _ = self.observe_effect(deadline, true);
        }
    }
    pub(super) fn check_effect(&mut self, now: Instant) -> Option<ChargeObservation> {
        self.observe_effect(now, false)
    }
    fn observe_effect(&mut self, now: Instant, closing: bool) -> Option<ChargeObservation> {
        if self.gate.device != self.platform.device_key
            || self.gate.control != self.platform.control
        {
            self.gate.watch = None;
            return None;
        }
        let mut gate = std::mem::take(&mut self.gate);
        // A delayed invalidation can release only the same persisted receipt.
        // Hold its file against replacement through the final EC compare.
        let held = if gate
            .watch
            .is_some_and(|w| w.holds_slot && w.deadline() <= now)
        {
            let p = &self.platform;
            let held = self
                .store
                .battery_limit(&p.device_key, [p.control[2], p.control[3]]);
            if !gate.legacy_current(held.as_ref().map(|(_, v)| v.stamp())) {
                gate.owned = false;
            }
            held
        } else {
            None
        };
        let result = gate.check(&mut &*self, now);
        drop(held);
        self.gate = gate;
        let (plan, before, reverted) = result?;
        let v = if reverted {
            (&*self).evidence()
        } else {
            before
        };
        let stable = v.filter(|e| e.matches(plan.target));
        let valid = stable.filter(|e| {
            !plan.holds_slot || (reverted && e.slot == 255) || (self.gate.owned && e.slot == 4)
        });
        let state = &mut self.gate.state;
        state.gate_active = stable.map(|e| e.active().into()).unwrap_or_default();
        state.reached = stable
            .map(|e| (e.raw.up & 128 != 0).into())
            .unwrap_or_default();
        state.override_owned = valid.map(|_| self.gate.owned.into()).unwrap_or_default();
        state.phase = match valid {
            Some(_) if reverted => ChargePhase::RolledBack,
            Some(e) if e.effective() => ChargePhase::Observed,
            Some(_) if self.gate.watch.is_some() => ChargePhase::Observing,
            _ => ChargePhase::Failed,
        };
        if stable.is_none() {
            state.route = Battery::Pending
        }
        let observation = ChargeObservation {
            percent: stable.map(|_| plan.target),
            state: *state,
        };
        // Never reimport a stale persisted 04 after losing or returning the slot.
        let lost = plan.holds_slot && !self.gate.owned;
        if lost {
            if let Some(r) = self.gate.receipt.as_mut() {
                r.gate = false;
            }
        }
        let saved = lost.then(|| {
            // A failed preference commit must not let an old timer replace a different target.
            self.gate
                .prior
                .is_some_and(|r| r.percent == plan.target && r.gate)
                && self.commit_charge(plan.target) == Save::Saved
        });
        let [storage, power] = if v.is_some() {
            diagnostic_bytes([0x087f, 0x07cc])
        } else {
            [None; 2]
        };
        use openme_protocol::diagnostics::EffectReason;
        let reason = if reverted {
            EffectReason::InactiveReleased
        } else if valid.is_none() {
            EffectReason::EvidenceLost
        } else if valid.is_some_and(Evidence::effective) {
            EffectReason::Signal
        } else if !plan.final_check {
            EffectReason::Waiting
        } else if plan.holds_slot {
            EffectReason::ReleaseUnconfirmed
        } else {
            EffectReason::NoSignal
        };
        // finish_effect can use a synthetic deadline. Report real elapsed
        // time and retain the inactive sample that preceded a successful CAS.
        let elapsed_ms = plan.started.elapsed().as_millis().min(u32::MAX as u128) as u32;
        let before_release =
            before
                .filter(|_| reverted)
                .map(|e| openme_protocol::diagnostics::BeforeRelease {
                    raw: diagnostic(Some(e.raw)),
                    gate: e.gate,
                    slot: e.slot,
                });
        let effect = openme_protocol::diagnostics::BatteryEffect {
            elapsed_ms,
            before_release,
            reason,
            target: plan.target,
            holds_slot: plan.holds_slot,
            storage_verified: plan.stored,
            raw: diagnostic(v.map(|e| e.raw)),
            gate: v.map(|e| e.gate),
            slot: v.map(|e| e.slot),
            storage,
            power,
            phase: observation.state.phase,
            ownership_saved: saved,
        };
        {
            let mut trace = self.platform.trace.borrow_mut();
            let b = &mut trace.battery;
            if closing {
                b.closing = Some(effect);
            } else if plan.final_check {
                b.after_7s = Some(effect);
            } else {
                b.after_2s = Some(effect);
            }
        }
        eprintln!(
            "battery.effect {}",
            json!({
                "holds_slot":plan.holds_slot,"storage_verified":plan.stored,
                "reason":reason,"elapsed_ms":elapsed_ms,"before_release":before_release,
                "stage":if closing {"closing"} else if plan.final_check {"7s"} else {"2s"},
                "target":plan.target,"gate":v.map(|v|v.gate),"gate_active":v.map(Evidence::active),
                "override_reg":v.map(|v|v.slot),"upper_raw":v.map(|v|v.raw.up),
                "reached":v.map(|v|v.raw.up&128!=0),"lower":v.and_then(|v|v.raw.down),"mode":v.map(|v|v.raw.mode),
                "latch":storage,"power":power,
                "reverted_override":observation.state.phase==ChargePhase::RolledBack,"ownership_saved":saved,
            })
        );
        Some(observation)
    }
    pub(super) fn limit_transaction(&mut self, request: Option<u8>) -> Reading {
        let p = &self.platform;
        let control = p.control;
        let key = p.device_key.clone();
        let size = p.charge_nvram;
        let held = self.store.battery_limit(&key, [control[2], control[3]]);
        let saved = held
            .as_ref()
            .map(|(_, v)| v.stamp())
            .filter(|r| r.controller.is_none() || r.bound(control));
        let route = family::classify(&p.identity, control, size, self.native_switch());
        if self.gate.device != key || self.gate.control != control {
            self.gate = GateState {
                device: key,
                control,
                ..Default::default()
            };
        }
        let bound = saved.filter(|r| r.bound(control));
        // A legacy preference with no controller is never an ownership receipt.
        let receipt = self.gate.receipt.or(bound);
        let manual = request.is_some();
        let intent = repair_intent(
            bound,
            control,
            !manual
                && route == Battery::Confirmed
                && family::override_eligible(&p.identity, control, size),
        );
        let online = p.ac_online;
        let auto_repair = intent.is_some() && online() == Some(true);
        let busy = self.platform.turbo.busy() || self.platform.turbo.storage_fault().is_some();
        let pre = if !busy
            && route == Battery::Confirmed
            && (request == Some(100) || receipt.is_some_and(|r| r.gate))
        {
            (&*self).evidence()
        } else {
            None
        };
        if request.is_some() {
            self.gate.invalidate();
            self.gate.mailbox = self.platform.turbo.storage_fault();
            self.gate.step = self
                .gate
                .mailbox
                .map(|_| openme_protocol::diagnostics::MailboxStep::Blocked);
            self.gate.detail = None;
            self.gate.outcome = None;
        }
        let mut view = transaction(
            &mut &*self,
            control,
            size.unwrap_or_default(),
            route == Battery::Confirmed && !busy,
            intent,
            request,
        );
        if route != Battery::Confirmed {
            view.capability = route;
        }
        if view.result == ChargeResult::Unconfirmed {
            self.gate.invalidate();
        }
        // Once the controller, selector, target or live slot diverges, a later
        // 04 cannot resurrect an old disk receipt in this lease.
        let continuous = receipt == bound && owns_live_slot(receipt, pre, view.initial, control);
        let stale_legacy = !busy && receipt.is_some_and(|r| r.gate) && !continuous;
        if stale_legacy {
            self.gate.owned = false;
            self.gate.invalidate();
            self.gate.receipt = receipt.map(|mut r| {
                r.gate = false;
                r
            });
        }
        let repair = request.is_none() && view.result == ChargeResult::Denied;
        let target = match view.result {
            ChargeResult::Verified(n) => Some(n),
            _ if repair && !busy => repair_target(
                &view,
                intent.map(|n| {
                    (
                        n,
                        auto_repair || receipt.is_some_and(|r| r.gate && r.percent == n),
                    )
                }),
            ),
            _ => None,
        };
        let mut outcome = None;
        let mut persist = None;
        let mut preserved = false;
        if let Some(n) = target {
            let owned_before = continuous;
            let mut storage = if manual { receipt } else { bound }.is_some_and(|r| r.storage);
            let mut gate = std::mem::take(&mut self.gate);
            gate.prior = saved;
            gate.invalidate();
            gate.owned = false;
            gate.mailbox = None;
            gate.step = None;
            gate.detail = None;
            let consistent = |e: &Evidence| {
                e.matches(n)
                    && view
                        .raw
                        .is_some_and(|raw| (raw.mode ^ e.raw.mode) & !MASK == 0)
            };
            let mut evidence = (&*self).evidence().filter(consistent);
            let previous = owned_before && evidence.is_some_and(|v| v.slot == 4);
            // Explicit changes retire an inherited override before selecting a
            // native path. Never use its old active bit to skip a storage update.
            let released = manual && previous;
            if released {
                evidence = if apply_gate(&mut &*self, n, true, false) == GateResult::Reverted {
                    (&*self)
                        .evidence()
                        .filter(consistent)
                        .filter(|v| v.slot == 255)
                } else {
                    None
                };
            }
            if manual || !previous {
                gate.receipt = receipt.map(|mut r| {
                    r.gate = false;
                    r
                });
            }
            preserved = preserve_unowned(&view, pre, receipt, saved);
            let mut path = if preserved {
                Path::PreserveUnowned
            } else {
                evidence.map_or(Path::Abort, |v| next_path(v, n, manual, storage, released))
            };
            if let Path::Mailbox(limit) = path {
                let result = self.platform.turbo.store_limit(control[0], limit);
                (gate.step, gate.detail) = self.platform.turbo.mailbox_trace();
                gate.mailbox = Some(result);
                path = after_mailbox(limit, result, storage);
                if result == StorageResult::Verified {
                    storage = limit != StoredLimit::Clear;
                }
            }
            // Re-read after COM. Neither a stale pre-call sample nor a successful
            // mailbox receipt is authority to claim a slot or assert activation.
            let current = if path == Path::Abort {
                None
            } else if gate.mailbox.is_none() {
                evidence.filter(|v| v.matches(n))
            } else {
                (&*self).evidence().filter(|e| {
                    e.matches(n)
                        && view
                            .raw
                            .is_some_and(|raw| (raw.mode ^ e.raw.mode) & !MASK == 0)
                })
            };
            let status =
                gate.settle_path(&mut &*self, path, current, n, previous, manual, released);
            if status != GateResult::Failed {
                gate.receipt = Some(LimitStamp::new(control, n, gate.owned, storage));
            } else if gate.mailbox == Some(StorageResult::Verified) {
                gate.receipt = Some(LimitStamp::new(control, n, false, storage));
            }
            gate.outcome = Some(status);
            self.gate = gate;
            outcome = Some(status);
            settle_gate(&mut view, status);
            if !manual && status != GateResult::Failed && intent == Some(n) {
                persist = Some(n);
            }
        }
        drop(held);
        // Losing continuity must survive restart, including a failed mailbox
        // after a successful legacy release. Retire only the old ownership bit
        // under the complete prior receipt; never save an unconfirmed target.
        if let Some(old) = bound.filter(|r| {
            r.gate
                && (stale_legacy || (continuous && self.gate.receipt.is_some_and(|v| !v.gate)))
                && !matches!(view.result, ChargeResult::Verified(_))
                && persist.is_none()
        }) {
            let cleared = LimitStamp { gate: false, ..old };
            if self.store.commit_limit(
                &self.platform.device_key,
                [control[2], control[3]],
                cleared,
                Some(old),
            ) == Save::Saved
            {
                self.gate.prior = Some(cleared);
            }
        }
        if request.is_none() || view.result != ChargeResult::Denied {
            let evidence = (&*self)
                .evidence()
                .filter(|e| Some(e.raw.up & 127) == view.percent);
            if let Some(n) = target.filter(|_| outcome != Some(GateResult::Failed)) {
                // A changed selector, lost shared bit or displaced slot invalidates the receipt.
                if !evidence.is_some_and(|e| {
                    view.raw
                        .is_some_and(|raw| (raw.mode ^ e.raw.mode) & !MASK == 0)
                        && final_slot_matches(n, preserved, e.slot)
                        && (!self.gate.owned || e.slot == 4)
                }) {
                    persist = None;
                    outcome = Some(GateResult::Failed);
                    self.gate.outcome = outcome;
                    settle_gate(&mut view, GateResult::Failed);
                    self.gate.watch = None;
                    self.gate.owned = false;
                    if let Some(receipt) = self.gate.receipt.as_mut() {
                        receipt.gate = false;
                    }
                }
            }
            if let Some(n) = persist.filter(|_| self.gate.receipt != saved) {
                let ok = self.commit_charge(n) == Save::Saved;
                eprintln!(
                    "battery.persistence {}",
                    json!({"ownership_saved":ok,"target":n})
                );
            }
            let owned = self.gate.owned
                && evidence.is_some_and(|e| e.slot == 4)
                && matches!(view.percent, Some(60 | 80));
            let phase = if outcome == Some(GateResult::Failed)
                || view.result == ChargeResult::Unconfirmed
            {
                ChargePhase::Failed
            } else if self.gate.watch.is_some() {
                ChargePhase::Observing
            } else if matches!(view.percent, Some(60 | 80))
                && evidence.is_some_and(Evidence::effective)
            {
                ChargePhase::Observed
            } else {
                ChargePhase::Unknown
            };
            let phase = if view.percent.is_none() && phase == ChargePhase::Observing {
                ChargePhase::Failed
            } else {
                phase
            };
            self.gate.state = ChargeState {
                route: view.capability,
                phase,
                gate_active: evidence.map(|e| e.active().into()).unwrap_or_default(),
                reached: evidence
                    .map(|e| e.raw)
                    .or(view.raw)
                    .filter(|_| view.percent.is_some())
                    .map(|v| (v.up & 128 != 0).into())
                    .unwrap_or_default(),
                override_owned: if evidence.is_some() {
                    owned.into()
                } else {
                    Signal::Unknown
                },
                support6_bit3: view
                    .support6
                    .filter(|v| *v != 255)
                    .map(|v| (v & 8 != 0).into())
                    .unwrap_or_default(),
                nvram_modern: size.map(|v| (v >= 80).into()).unwrap_or_default(),
            };
        }
        if request.is_some()
            || view.result != ChargeResult::Denied
            || self.gate.watch.is_some() && target.is_some()
            || outcome == Some(GateResult::Failed)
        {
            self.report_charge("battery.write", &view);
        }
        view
    }
    fn report_charge(&self, kind: &str, view: &Reading) {
        let p = &self.platform;
        let [project, platform, support1, support2] = p.control;
        let busy = p.turbo.busy();
        let [slot, gate, storage, power] = if !busy && self.charge_authorized() {
            diagnostic_bytes([0x0770, 0x0742, 0x087f, 0x07cc])
        } else {
            [None; 4]
        };
        let issue = if busy && view.issue == Some(ChargeIssue::NotAdmitted) {
            Some(ChargeIssue::Busy)
        } else {
            view.issue
        };
        let upper = view.raw.map(|r| r.up);
        {
            use openme_protocol::diagnostics::{BatterySample, ChargeOutcome};
            let write = kind == "battery.write";
            let sample = BatterySample {
                before: diagnostic(view.initial),
                after: diagnostic(view.raw),
                target: view.target,
                threshold_readback: view.raw.and_then(|v| threshold(v, p.control)),
                admission: view.admission,
                explicit: view.explicit,
                issue,
                recheck: view.recheck.map(diagnostic),
                recheck_support6: view.recheck_support6,
                preference_saved: None,
                result: match view.result {
                    _ if !write => ChargeOutcome::ReadOnly,
                    ChargeResult::Denied => ChargeOutcome::Denied,
                    ChargeResult::Unconfirmed => ChargeOutcome::Unconfirmed,
                    ChargeResult::Verified(_) => ChargeOutcome::Verified,
                },
                support6: view.support6,
                slot,
                gate,
                storage,
                power,
                lower_sent: view.lower_sent,
                restored: view.restored,
                owned: self.gate.owned,
                mailbox: write.then_some(self.gate.mailbox).flatten(),
                mailbox_step: write.then_some(self.gate.step).flatten(),
                mailbox_detail: write.then_some(self.gate.detail).flatten(),
                gate_result: write.then_some(self.gate.outcome).flatten(),
            };
            let mut trace = p.trace.borrow_mut();
            trace.capabilities.battery_charge = view.admission.eligibility();
            let b = &mut trace.battery;
            if write {
                b.begin(sample);
            } else {
                b.read = Some(sample);
            }
        }
        eprintln!(
            "{} {}",
            kind,
            json!({
                "admission":view.admission,"issue":issue,"explicit":view.explicit,
                "target":view.target,"before":view.initial,"recheck":view.recheck,
                "recheck_support6":view.recheck_support6,
                "threshold_readback":view.raw.and_then(|r|threshold(r,p.control)),
                "storage_path":if kind=="battery.write" {self.gate.mailbox.map(|v|format!("{v:?}"))} else {None},
                "gate_path":if kind=="battery.write" {self.gate.outcome.map(|v|format!("{v:?}"))} else {None},
                "project":project,"platform":platform,"override_reg":slot,"gate":gate,
                "support1":support1,"support2":support2,"support6":view.support6,
                "upper_raw":upper,"upper":upper.map(|v|v&127),"reached":upper.map(|v|v&128!=0),
                "lower":view.raw.and_then(|v|v.down),"mode":view.raw.map(|v|v.mode),"latch":storage,
                "power":power,"nvram_bytes":p.charge_nvram,"capability":format!("{:?}",view.capability),
                "lower_sent":view.lower_sent,"percent":view.percent,"restored":view.restored,"override_owned":self.gate.owned
            })
        );
    }
}

impl Reading {
    // A reset seen before a restore attempt says nothing about its outcome.
    pub(super) fn unconfigured(&self) -> bool {
        self.admission == ChargeAdmission::CleanReset
            && self.capability == Battery::Confirmed
            && self.percent.is_none()
            && self.issue.is_none()
            && self.target.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const GM: [u8; 4] = [16, 0, 161, 0x94];
    const SYNTHETIC: [u8; 4] = [29, 0, 161, 0x97];
    const S002: [u8; 4] = [26, 7, 0xa1, 0x97];
    struct Fake {
        raw: [u8; 3],
        fault: &'static str,
        writes: Vec<(u16, u8)>,
        reads: usize,
        support6: Option<u8>,
    }
    impl Fake {
        fn new(raw: [u8; 3], fault: &'static str) -> Self {
            Self {
                raw,
                fault,
                writes: vec![],
                reads: 0,
                support6: None,
            }
        }
    }
    impl Registers for Fake {
        fn authorized(&self) -> bool {
            true
        }
        fn support6(&mut self) -> Option<u8> {
            if self.fault == "lost" {
                self.support6.take()
            } else {
                self.support6
            }
        }
        fn read(&mut self) -> Option<Thresholds> {
            self.reads += 1;
            match (self.reads, self.fault) {
                (1, "missing") | (3, "timeout") => return None,
                (2, "outside") => self.raw = [80, 75, 17],
                (2, "down_changed") => self.raw[1] ^= 1,
                (2, "recheck_missing") => return None,
                (3, "bit0") => self.raw[2] ^= 1,
                (3, "shared") => self.raw[2] ^= 0x80,
                (3, "lower") => self.raw[1] = 1,
                (3, "upper") => self.raw[0] = 99,
                (3, "selector") => self.raw[2] = (self.raw[2] & !MASK) | 0x30,
                (3, "fallback") => self.raw[2] = 1,
                (3, "zero") => self.raw = [0xd0, 0, 0x21],
                _ => (),
            }
            let mut value = Thresholds::from(self.raw);
            if self.fault == "down_missing" {
                value.down = None;
            }
            Some(value)
        }
        fn write_upper(&mut self, v: u8) -> bool {
            self.writes.push((UP, v));
            self.raw[0] = v;
            self.fault != "up"
        }
        fn write_lower(&mut self, v: u8) -> bool {
            self.writes.push((DOWN, v));
            self.raw[1] = v;
            self.fault != "down"
        }
        fn modify_mode(&mut self, f: impl FnOnce(u8) -> u8) -> bool {
            if self.fault == "during" {
                self.raw[2] ^= 8
            }
            self.raw[2] = f(self.raw[2]);
            self.writes.push((MODE, self.raw[2]));
            self.fault != "mode"
        }
    }

    struct Slot {
        v: Evidence,
        fault: &'static str,
        writes: Vec<(u16, u8)>,
    }
    impl Slot {
        fn new(target: u8, gate: u8, slot: u8) -> Self {
            Self {
                v: Evidence {
                    gate,
                    slot,
                    raw: [target, target - 5, selector(target).unwrap()].into(),
                },
                fault: "",
                writes: vec![],
            }
        }
    }
    impl GateIo for Slot {
        fn override_allowed(&self) -> bool {
            self.fault != "threshold_only"
        }
        fn evidence(&mut self) -> Option<Evidence> {
            (self.fault != "identity").then_some(self.v)
        }
        fn release_slot(&mut self) -> Option<bool> {
            let (expected, next) = (4, 255);
            if self.fault == "raced" {
                self.v.slot = 7;
            }
            if self.v.slot != expected {
                return None;
            }
            self.writes.push((OVERRIDE, next));
            if self.fault == "blocked" {
                return Some(false);
            }
            self.v.slot = if self.fault == "oem" { 7 } else { next };
            Some(self.v.slot == next && self.fault != "lost_ack")
        }
    }
    #[test]
    fn r34_delayed_cleanup_is_bound_to_the_complete_disk_receipt() {
        let old = LimitStamp::new(GM, 60, true, false);
        let mut gate = GateState {
            owned: true,
            control: GM,
            receipt: Some(old),
            prior: Some(old),
            ..Default::default()
        };
        gate.arm(60, false);
        assert!(gate.legacy_current(Some(old)));
        for disk in [
            None,
            Some(LimitStamp { gate: false, ..old }),
            Some(LimitStamp {
                storage: true,
                ..old
            }),
            Some(LimitStamp { percent: 80, ..old }),
            Some(LimitStamp {
                controller: None,
                ..old
            }),
        ] {
            assert!(!gate.legacy_current(disk));
        }
    }
    #[test]
    fn r34_long_life_confirms_only_the_threshold_with_a_stable_unowned_four() {
        for control in [[16, 0, 161, 180], S002, SYNTHETIC] {
            for raw in [[188, 55, 41], [80, 75, 25], [100, 95, 9], [188, 55, 9]] {
                if threshold(raw, control).is_none() {
                    continue;
                }
                let mut bank = Fake::new(raw, "");
                let mut io = Slot::new(raw[0] & 127, 6, 4);
                io.v.raw = raw.into();
                let pre = io.evidence();
                let mut view = transaction(&mut bank, control, 180, true, None, Some(100));
                let old = Some(LimitStamp::new(control, raw[0] & 127, false, false));
                assert!(preserve_unowned(&view, pre, old, old));
                io.v.raw = bank.raw.into();
                let mut gate = GateState::default();
                let sample = io.evidence();
                let status = gate.settle_path(
                    &mut io,
                    Path::PreserveUnowned,
                    sample,
                    100,
                    false,
                    true,
                    false,
                );
                assert_eq!(status, GateResult::Unowned);
                settle_gate(&mut view, status);
                assert_eq!(view.result, ChargeResult::Verified(100));
                assert_eq!(view.percent, Some(100));
                assert_eq!(bank.raw, [100, 95, 9]);
                assert!(final_slot_matches(100, true, io.v.slot));
                assert!(io.writes.is_empty() && !gate.owned && gate.watch.is_none());
                assert!(gate.mailbox.is_none());
            }
        }
    }
    #[test]
    fn r34_long_life_cannot_bypass_cleanup_or_lost_evidence() {
        let mut bank = Fake::new([100, 95, 9], "");
        let mut view = transaction(&mut bank, GM, 180, true, None, Some(100));
        let mut io = Slot::new(100, 6, 4);
        io.v.raw.mode = 9;
        let pre = io.evidence();
        assert!(preserve_unowned(&view, pre, None, None));
        assert!(!preserve_unowned(&view, None, None, None));
        for r in [
            LimitStamp::new(GM, 60, true, false),
            LimitStamp::new(GM, 80, false, true),
        ] {
            assert!(!preserve_unowned(&view, pre, Some(r), None));
            assert!(!preserve_unowned(&view, pre, None, Some(r)));
        }
        for slot in [0, 5, 7, 255] {
            let other = Some(Evidence { slot, ..io.v });
            assert!(!preserve_unowned(&view, other, None, None));
            assert!(!final_slot_matches(100, true, slot));
            assert_eq!(
                GateState::default().settle_path(
                    &mut io,
                    Path::PreserveUnowned,
                    other,
                    100,
                    false,
                    true,
                    false,
                ),
                GateResult::Failed
            );
        }
        assert!(!final_slot_matches(100, false, 4));
        for (previous, manual, released) in [
            (true, true, true),
            (true, true, false),
            (false, false, false),
        ] {
            assert_eq!(
                GateState::default().settle_path(
                    &mut io,
                    Path::PreserveUnowned,
                    pre,
                    100,
                    previous,
                    manual,
                    released,
                ),
                GateResult::Failed
            );
        }
        io.v.raw.mode ^= 8;
        assert!(!preserve_unowned(&view, io.evidence(), None, None));
        view.result = ChargeResult::Unconfirmed;
        assert!(!preserve_unowned(&view, pre, None, None));
        assert!(io.writes.is_empty());
    }
    #[test]
    fn r34_empty_slot_is_never_acquired() {
        for n in [60, 80] {
            let mut io = Slot::new(n, 34, 255);
            let mut state = GateState::default();
            let v = io.v;
            let path = after_mailbox(
                if n == 60 {
                    StoredLimit::Sixty
                } else {
                    StoredLimit::Eighty
                },
                StorageResult::Unavailable,
                false,
            );
            state.settle_path(&mut io, path, Some(v), n, false, true, false);
            assert!(io.writes.is_empty() && !state.owned);
        }
    }
    #[test]
    fn r34_owned_storage_must_follow_target_despite_old_signal() {
        let v = Slot::new(60, 38, 255).v;
        assert_eq!(
            next_path(v, 60, true, true, false),
            Path::Mailbox(StoredLimit::Sixty)
        );
    }
    #[test]
    fn r34_stored_target_does_not_inherit_old_high_signal() {
        let mut io = Slot::new(60, 38, 255);
        let v = io.v;
        let mut gate = GateState {
            mailbox: Some(StorageResult::Verified),
            ..Default::default()
        };
        assert_eq!(
            gate.settle_path(&mut io, Path::Observe, Some(v), 60, false, true, false),
            GateResult::Unowned
        );
        assert!(gate.watch.unwrap().stored);
        io.v.gate = 34;
        let first = gate.watch.unwrap();
        gate.check(&mut io, first.deadline()).unwrap();
        assert!(gate.watch.unwrap().final_check && io.writes.is_empty());
    }
    #[test]
    fn r34_post_store_mismatch_stops() {
        assert_eq!(
            after_mailbox(StoredLimit::Eighty, StorageResult::Mismatch, false),
            Path::Abort
        );
    }
    #[test]
    fn verified_storage_does_not_touch_a_foreign_slot_or_infer_effect() {
        for slot in [4, 7, 255] {
            let mut io = Slot::new(60, 2, slot);
            let v = io.v;
            let mut gate = GateState::default();
            let path = after_mailbox(StoredLimit::Sixty, StorageResult::Verified, false);
            assert_eq!(
                gate.settle_path(&mut io, path, Some(v), 60, false, true, false),
                GateResult::Unowned
            );
            assert!(io.writes.is_empty() && !gate.owned);
            let mut io = Slot::new(100, 2, slot);
            let v = io.v;
            let path = after_mailbox(StoredLimit::Clear, StorageResult::Verified, true);
            let status = gate.settle_path(&mut io, path, Some(v), 100, false, true, false);
            assert_eq!(status == GateResult::Failed, slot != 255);
            assert!(io.writes.is_empty());
        }
    }
    #[test]
    fn r31_charge_intent_is_bound_but_does_not_require_prior_slot_or_battery_level() {
        for control in [GM, [16, 12, 161, 148], [26, 7, 0xa1, 0x97]] {
            for n in [60, 80] {
                for owned in [false, true] {
                    let saved = LimitStamp::new(control, n, owned, false);
                    assert_eq!(repair_intent(Some(saved), control, true), Some(n));
                    assert_eq!(repair_intent(Some(saved), control, false), None);
                    assert_eq!(
                        repair_intent(
                            Some(LimitStamp {
                                controller: None,
                                ..saved
                            }),
                            control,
                            true
                        ),
                        None
                    );
                    let mut changed = control;
                    changed[1] ^= 1;
                    assert_eq!(repair_intent(Some(saved), changed, true), None);
                    for reset in [true, false] {
                        let raw = if reset {
                            [0, 0, 8]
                        } else {
                            [n, n - 5, selector(n).unwrap()]
                        };
                        let mut bank = Fake::new(raw, "");
                        let view = transaction(&mut bank, control, 180, true, Some(n), None);
                        let target = match view.result {
                            ChargeResult::Verified(t) => {
                                assert!(view.restored && reset);
                                Some(t)
                            }
                            _ => repair_target(&view, Some((n, true))),
                        };
                        assert_eq!(target, Some(n));
                        assert_eq!(bank.writes.is_empty(), !reset);
                        for slot in [255, 4, 7] {
                            let mut io = Slot::new(n, 2, slot);
                            let v = io.v;
                            let previous =
                                owns_live_slot(Some(saved), Some(v), view.initial, control);
                            let mut state = GateState::default();
                            let path = next_path(v, n, false, true, false);
                            assert_eq!(path, Path::Observe);
                            state.settle_path(&mut io, path, Some(v), n, previous, false, false);
                            assert!(io.writes.is_empty());
                            assert_eq!(state.owned, owned && slot == 4 && !reset);
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn r34_release_fails_closed_on_race_or_unconfirmed_ack() {
        for fault in ["raced", "blocked", "lost_ack", "oem", "identity"] {
            let mut io = Slot::new(80, 6, 4);
            io.fault = fault;
            assert_eq!(apply_gate(&mut io, 80, true, false), GateResult::Failed);
            assert!(io.writes.iter().all(|v| *v == (OVERRIDE, 255)));
            assert_eq!(io.writes.is_empty(), matches!(fault, "raced" | "identity"));
        }
    }
    #[test]
    fn ownership_requires_the_original_live_target_and_bound_receipt() {
        let slot = Slot::new(60, 2, 4).v;
        let receipt = LimitStamp::new(GM, 60, true, false);
        assert!(owns_live_slot(
            Some(receipt),
            Some(slot),
            Some(slot.raw),
            GM
        ));
        assert!(!owns_live_slot(None, Some(slot), Some(slot.raw), GM));
        let mut changed = slot.raw;
        changed.mode ^= 1;
        assert!(!owns_live_slot(
            Some(receipt),
            Some(slot),
            Some(changed),
            GM
        ));
        assert!(!owns_live_slot(
            Some(receipt),
            Some(slot),
            Some([80, 75, 17].into()),
            GM
        ));
        assert!(!owns_live_slot(
            Some(receipt),
            Some(Slot::new(60, 2, 255).v),
            Some(slot.raw),
            GM
        ));
        assert!(!owns_live_slot(Some(receipt), Some(slot), None, GM));
        assert!(!owns_live_slot(
            Some(LimitStamp {
                gate: false,
                ..receipt
            }),
            Some(slot),
            Some(slot.raw),
            GM
        ));
    }
    #[test]
    fn r34_closed_mailbox_matrix_never_acquires_on_retry_or_sync() {
        use StorageResult::*;
        for (n, limit) in [
            (60, StoredLimit::Sixty),
            (80, StoredLimit::Eighty),
            (100, StoredLimit::Clear),
        ] {
            for owned in [true, false] {
                for result in [Verified, Unavailable, Mismatch, IdentityConflict, Uncertain] {
                    let ok = result == Verified || (result == Unavailable && !owned && n != 100);
                    assert_eq!(after_mailbox(limit, result, owned) == Path::Observe, ok);
                }
                for slot in [4, 7, 255] {
                    for signal in [2, 6] {
                        let v = Slot::new(n, signal, slot).v;
                        assert_eq!(
                            next_path(v, n, false, owned, false),
                            if n == 100 { Path::Abort } else { Path::Observe }
                        );
                        let expected = if n == 100 && slot != 255 {
                            Path::Abort
                        } else if owned || (n != 100 && signal == 2) {
                            Path::Mailbox(limit)
                        } else {
                            Path::Observe
                        };
                        assert_eq!(next_path(v, n, true, owned, false), expected);
                        if n != 100 {
                            assert_eq!(next_path(v, n, true, owned, true), Path::Mailbox(limit));
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn read_only_watch_ignores_foreign_slots_and_stale_timers() {
        for slot in [4, 7, 255] {
            for case in ["effective", "inactive", "stale", "closing", "other"] {
                let mut io = Slot::new(80, 2, slot);
                let mut state = GateState::default();
                state.arm(80, true);
                let watch = state.watch.unwrap();
                if case == "effective" {
                    io.v.gate = 6;
                }
                if case == "stale" {
                    state.invalidate();
                }
                if case == "closing" {
                    assert!(state.finish().is_none());
                }
                if case == "other" {
                    io.v.raw.up = 60;
                }
                let _ = state.check(&mut io, watch.deadline());

                let _ = state.check(&mut io, watch.started + Duration::from_secs(7));

                assert!(!state.owned && state.watch.is_none() && io.writes.is_empty());
            }
        }
    }
    #[test]
    fn gated_limits_never_overwrite_oem_and_full_charge_releases_only_four() {
        use GateResult::*;
        for (target, gate, slot, owned, expected, written) in [
            (60, 6, 255, false, Native, None),
            (80, 6, 4, true, Reverted, Some(255)),
            (60, 2, 255, false, Unowned, None),
            (80, 2, 255, false, Unowned, None),
            (60, 2, 7, true, Unowned, None),
            (80, 2, 4, false, Unowned, None),
            (60, 2, 4, true, Reverted, Some(255)),
            (100, 6, 4, false, Failed, None),
            (100, 2, 4, true, Reverted, Some(255)),
            (100, 2, 7, true, Failed, None),
            (100, 2, 255, false, Unowned, None),
        ] {
            let mut slot = Slot::new(target, gate, slot);
            let mut plan = GateState::default();
            assert_eq!(plan.begin(&mut slot, target, owned, false), expected);
            assert_eq!(plan.owned, matches!(expected, Owned | Retained { .. }));
            assert_eq!(plan.watch.is_some(), plan.owned);
            assert_eq!(
                slot.writes,
                written
                    .map(|v| (OVERRIDE, v))
                    .into_iter()
                    .collect::<Vec<_>>()
            );
        }
        let mut bank = Fake::new([60, 55, 33], "");
        let mut v = transaction(&mut bank, GM, 180, true, None, Some(100));
        let mut slot = Slot::new(100, 2, 4);
        slot.fault = "blocked";
        settle_gate(&mut v, apply_gate(&mut slot, 100, false, false));
        assert_eq!(v.result, ChargeResult::Unconfirmed);
        assert_eq!(v.percent, None);
        assert!(bank
            .writes
            .iter()
            .chain(slot.writes.iter())
            .all(|(k, _)| matches!(*k, UP | DOWN | MODE | OVERRIDE)));
    }
    #[test]
    fn effect_deadlines_keep_active_limits_and_revert_only_unchanged_ownership() {
        for case in [
            "early",
            "late",
            "reached",
            "inactive",
            "identity",
            "slot",
            "target",
            "cancel",
            "superseded",
            "blocked",
        ] {
            let mut gate = GateState::default();
            let mut io = Slot::new(60, 2, 4);
            gate.begin(&mut io, 60, true, true);
            let start = gate.watch.unwrap().started;
            assert!(gate
                .check(&mut io, start + Duration::from_millis(1999))
                .is_none());
            if case == "early" {
                io.v.gate = 6;
            }
            if case == "reached" {
                io.v.raw.up |= 128;
            }
            let first = gate.check(&mut io, start + Duration::from_secs(2)).unwrap();
            assert!(!first.0.final_check && !first.2);
            if matches!(case, "early" | "reached") {
                assert!(gate.watch.is_none() && gate.owned);
            } else {
                assert_eq!(
                    gate.watch.unwrap().deadline(),
                    start + Duration::from_secs(7)
                );
                assert!(gate
                    .check(&mut io, start + Duration::from_millis(6999))
                    .is_none());
            }
            match case {
                "identity" | "blocked" => io.fault = case,
                "target" => io.v.raw.up = 80,
                "slot" => io.v.slot = 7,
                "late" => io.v.gate = 6,
                "cancel" => gate.watch = None,
                "superseded" => {
                    io.v.raw.up = 100;
                    gate.begin(&mut io, 100, true, false);
                    assert!(gate.watch.is_none() && !gate.owned);
                }
                _ => (),
            }
            let last = gate.check(&mut io, start + Duration::from_secs(7));
            assert_eq!(last.is_some_and(|(_, _, r)| r), case == "inactive");
            assert_eq!(
                io.writes.len(),
                if matches!(case, "inactive" | "superseded" | "blocked") {
                    1
                } else {
                    0
                }
            );
            assert!(gate.watch.is_none());
            if case == "inactive" {
                assert!(!gate.owned && io.v.slot == 255);
            }
            assert!(gate
                .check(&mut io, start + Duration::from_secs(10))
                .is_none());
        }
    }
    #[test]
    fn r34_explicit_target_retires_legacy_override_and_reobserves() {
        for n in [60, 80, 100] {
            let mut io = Slot::new(n, 6, 4);
            assert_eq!(apply_gate(&mut io, n, true, false), GateResult::Reverted);
            let mut state = GateState::default();
            let v = io.v;
            assert_eq!(
                state.settle_path(&mut io, Path::Observe, Some(v), n, true, true, true),
                GateResult::Reverted
            );
            assert_eq!(io.writes, [(OVERRIDE, 255)]);
            assert_eq!(state.watch.is_some(), n != 100);
            assert!(!state.owned);
        }
    }
    #[test]
    fn resume_keeps_owned_slot_read_only_and_observes_only_if_inactive() {
        for active in [true, false] {
            let mut io = Slot::new(80, if active { 6 } else { 2 }, 4);
            let mut bank = Fake::new([io.v.raw.up, io.v.raw.down.unwrap(), io.v.raw.mode], "");
            let view = transaction(&mut bank, GM, 180, true, Some(80), None);
            let target = repair_target(&view, Some((80, true))).unwrap();
            let mut state = GateState::default();
            assert_eq!(
                state.begin(&mut io, target, true, true),
                GateResult::Retained { active }
            );
            assert!(state.owned && io.writes.is_empty() && bank.writes.is_empty());
            assert_eq!(state.watch.is_some(), !active);
            if let Some(watch) = state.watch {
                state.check(&mut io, watch.deadline()).unwrap();
                let last = state.watch.unwrap();
                assert_eq!(last.deadline(), watch.started + Duration::from_secs(7));
                assert!(state.check(&mut io, last.deadline()).unwrap().2);
                assert_eq!(io.writes, [(OVERRIDE, 255)]);
            }
        }
    }

    #[test]
    fn lit_empty_slot_stays_native_even_with_prior_ownership() {
        for repair in [true, false] {
            let mut io = Slot::new(60, 6, 255);
            let mut state = GateState::default();
            assert_eq!(state.begin(&mut io, 60, true, repair), GateResult::Native);
            assert!(!state.owned && state.watch.is_none() && io.writes.is_empty());
        }
    }

    #[test]
    fn repair_only_gate_never_uses_a_foreign_slot() {
        for (target, owned, gate, slot, reopen) in [
            (60, true, 2, 255, false),
            (60, false, 2, 255, false),
            (80, true, 2, 255, false),
            (60, true, 6, 255, false),
            (60, true, 2, 7, false),
            (60, true, 2, 4, false),
        ] {
            let mut bank = Fake::new([60, 55, 33], "");
            let v = transaction(&mut bank, GM, 180, true, Some(target), None);
            assert!(bank.writes.is_empty());
            let mut io = Slot::new(60, gate, slot);
            let mut state = GateState::default();
            if let Some(n) = repair_target(&v, Some((target, owned))) {
                state.begin(&mut io, n, owned, true);
            }
            assert_eq!(io.writes.len(), usize::from(reopen));
            assert_eq!(
                state.watch.is_some(),
                reopen || (slot == 4 && owned && gate & 4 == 0)
            );
        }
        let mut bank = Fake::new([0; 3], "");
        let v = transaction(&mut bank, GM, 180, true, Some(80), None);
        assert!(v.restored);
        let mut io = Slot::new(80, 2, 255);
        let mut state = GateState::default();
        state.begin(&mut io, v.percent.unwrap(), false, false);
        assert!(!state.owned && state.watch.is_none());
    }
    #[test]
    fn q69_community_routes_accept_real_readings_and_three_limits() {
        for (board, model, bios, control, raw, n) in [
            (
                "GM5AR0O",
                "JiguangPro Series GM5AR0O",
                "N.1.13MRO15",
                [16, 0, 0xa1, 0x97],
                [60, 55, 0x29],
                60,
            ),
            (
                "JIAOLONG Series-X6xR55xK-B2",
                "JIAOLONG Series",
                "N.1.40MRO56",
                S002,
                [0xd0, 0, 0x21],
                80,
            ),
        ] {
            let id = SystemInfoSnapshot {
                board_model: board.into(),
                system_product: model.into(),
                bios_version: bios.into(),
                cpu_name: "CPU".into(),
                os_caption: String::new(),
            };
            let route = family::classify(&id, control, Some(180), true);
            let mut io = Fake::new(raw, "");
            let view = transaction(&mut io, control, 180, route.writable(), None, None);
            assert_eq!(
                (view.capability, view.percent),
                (Battery::Confirmed, Some(n)),
                "{board}"
            );
            assert!(io.writes.is_empty());
            for target in [100, 80, 60, 100] {
                let view = transaction(&mut io, control, 180, route.writable(), None, Some(target));
                assert_eq!(view.result, ChargeResult::Verified(target));
                assert_eq!(io.raw[2] & !MASK, raw[2] & !MASK);
            }
        }
    }
    fn native_identity_fixture() -> SystemInfoSnapshot {
        SystemInfoSnapshot {
            board_model: "Native board".into(),
            system_product: "Native product".into(),
            bios_version: "Firmware".into(),
            cpu_name: "CPU".into(),
            os_caption: String::new(),
        }
    }
    #[test]
    fn native_limits_follow_evidence_across_project_and_platform_bytes() {
        let id = native_identity_fixture();
        for project in 0..=255 {
            for platform in 0..=255 {
                let control = [project, platform, 0x80, 0x40];
                let route = family::classify(&id, control, Some(80), true);
                let allowed =
                    !matches!(project, 0..=8 | 10 | 255) && !matches!(platform, 4 | 5 | 255);
                let mut io = Fake::new([0, 0, 8], "");
                let v = transaction(&mut io, control, 80, route.writable(), None, Some(80));
                assert_eq!(
                    v.result == ChargeResult::Verified(80),
                    allowed,
                    "{control:?}"
                );
                assert_eq!(io.writes.is_empty(), !allowed);
                assert_eq!(
                    family::override_eligible(&id, control, Some(180)),
                    route.writable()
                );
                // Support2 is diagnostic even when bit 6 is clear.
                let unsupported = [project, platform, 0x80, 0];
                let route = family::classify(&id, unsupported, Some(80), true);
                let mut io = Fake::new([0, 0, 8], "");
                let v = transaction(&mut io, unsupported, 80, route.writable(), None, Some(80));
                assert_eq!(
                    v.result == ChargeResult::Verified(80),
                    allowed,
                    "{unsupported:?}"
                );
                assert_eq!(io.writes.is_empty(), !allowed);
            }
        }
    }
    #[test]
    fn native_limits_require_a_live_signature_on_unlisted_platforms() {
        let id = native_identity_fixture();
        for project in [16, 24, 25, 26, 29] {
            let control = [project, 3, 0x20, 0];
            let route = family::classify(&id, control, Some(180), true);
            let mut io = Fake::new([100, 95, 9], "");
            for target in [60, 80, 100] {
                let v = transaction(&mut io, control, 180, route.writable(), None, Some(target));
                assert_eq!(v.result, ChargeResult::Verified(target));
                assert_eq!(io.raw[2] & !MASK, 9);
            }
            assert_eq!(
                threshold([80, 0, 1], control).is_some(),
                matches!(project, 16 | 26)
            );
            assert_eq!(threshold([80, 0, 33], control).is_some(), project == 26);
            for (flags, raw, support6, fault, allowed) in [
                ([0x20, 0], [0, 0, 8], Some(8), "", true),
                ([0x20, 0], [0, 0, 8], Some(8), "lost", true),
                ([0x20, 0], [0, 0, 8], Some(255), "", true),
                ([0xa1, 0x94], [0, 0, 8], None, "", true),
                ([0xa1, 0x97], [0xbc, 0, 0x29], None, "", true),
                ([0x80, 0x40], [0, 0, 0], None, "missing", false),
                ([0x80, 0x40], [80, 75, 0x31], Some(8), "", true),
                ([0x80, 0x40], [0, 0, 0], None, "outside", false),
                ([255, 0x40], [60, 55, 0x21], Some(8), "", false),
                ([0x80, 255], [0, 0, 0], Some(8), "", false),
            ] {
                let control = [project, 3, flags[0], flags[1]];
                let route = family::classify(&id, control, Some(180), true);
                let mut io = Fake::new(raw, fault);
                io.support6 = support6;
                let v = transaction(&mut io, control, 180, route.writable(), None, Some(80));
                assert_eq!(
                    v.result == ChargeResult::Verified(80),
                    allowed,
                    "{control:?} {raw:?} {fault}"
                );
                assert_eq!(io.writes.is_empty(), !allowed);
            }
        }
    }
    #[test]
    fn project16_platform7_report_allows_only_verified_thresholds() {
        let id = SystemInfoSnapshot {
            board_model: "GM6AQ7C".into(),
            system_product: "JiguangX Series GM6AQ7C".into(),
            bios_version: "N.1.04MRO11".into(),
            cpu_name: "12th Gen Intel(R) Core(TM) i7-12800HX".into(),
            os_caption: String::new(),
        };
        let control = [16, 7, 161, 148];
        // The report confirms modern NVRAM and Support6 bit 3, but does not
        // include the exact size or raw thresholds. Simulate both read paths.
        let route = family::classify(&id, control, Some(80), true);
        assert_eq!(
            family::override_eligible(&id, control, Some(180)),
            route.writable()
        );
        for (raw, expected) in [([0, 0, 8], None), ([0xd0, 0, 9], Some(80))] {
            let mut io = Fake::new(raw, "");
            io.support6 = Some(8);
            let view = transaction(&mut io, control, 80, route.writable(), None, None);
            assert_eq!(
                (view.capability, view.percent),
                (Battery::Confirmed, expected)
            );
            assert!(io.writes.is_empty());
            for target in [60, 80, 100] {
                let v = transaction(&mut io, control, 80, route.writable(), None, Some(target));
                assert_eq!(v.result, ChargeResult::Verified(target));
                assert_eq!(io.raw[2] & !MASK, raw[2] & !MASK);
            }
        }
        for (raw, support, fault) in [
            ([0, 255, 0], None, ""),
            ([0, 1, 0], Some(8), "lost"),
            ([0; 3], Some(8), "missing"),
            ([80, 0, 0x21], Some(8), ""),
        ] {
            let mut io = Fake::new(raw, fault);
            io.support6 = support;
            let v = transaction(&mut io, control, 80, route.writable(), None, Some(60));
            if fault == "missing" {
                assert_eq!(v.capability, Battery::Pending);
                assert!(io.writes.is_empty());
            } else {
                assert!(v.admission.manual_only());
                assert_eq!(v.result, ChargeResult::Verified(60));
            }
        }
    }
    #[test]
    fn q69_gm6_reported_support_variants_allow_verified_limits() {
        let id = SystemInfoSnapshot {
            board_model: "GM6IQ0C".into(),
            system_product: "JiguangX Series GM6IQ0C".into(),
            bios_version: "N.1.04MRO11".into(),
            cpu_name: "Intel(R) Core(TM) i7-14650HX".into(),
            os_caption: String::new(),
        };
        // The report gives the identity and Support6 bit, not the raw threshold.
        // Exercise both the clean reset and a live 80% threshold from E59/E60.
        for control in [GM, [16, 0, 0xa1, 0xb4]] {
            let route = family::classify(&id, control, Some(180), true);
            for (raw, expected) in [([0; 3], None), ([0xd0, 75, 1], Some(80))] {
                let mut io = Fake::new(raw, "");
                io.support6 = Some(0xec);
                let view = transaction(&mut io, control, 180, route.writable(), None, None);
                assert_eq!(
                    (view.capability, view.percent),
                    (Battery::Confirmed, expected),
                    "{control:?} {raw:?}"
                );
                assert!(io.writes.is_empty());
                for target in [60, 80, 100] {
                    let result =
                        transaction(&mut io, control, 180, route.writable(), None, Some(target));
                    assert_eq!(result.result, ChargeResult::Verified(target));
                }
            }
        }
    }
    #[test]
    fn q69_community_selector_follows_protocol_not_feature_flags() {
        for byte in 0..=255 {
            let control = [16, 0, 0xa1, byte];
            for n in [60, 80] {
                let raw = [n | 128, n - 5, 1 | 8];
                assert_eq!(
                    threshold(raw, control),
                    (byte != 0xff).then_some(n),
                    "{control:?}"
                );
            }
            assert_eq!(threshold([80, 0, 0x21], control), None);
        }
    }
    #[test]
    fn r28_manual_inactive_limit_requires_stable_evidence_and_explicit_intent() {
        // Only the project, support bit and UP=0 are known from the report.
        // Simulate both a residual DOWN and non-selector shared flags.
        let mut id = native_identity_fixture();
        id.board_model = "KUANGSHI-JIGUANG Series-X6xx55xW-B2".into();
        id.system_product = "JIGUANG Series".into();
        id.bios_version = "N.1.35MRO58".into();
        let control = [26, 7, 161, 180];
        let route = family::classify(&id, control, Some(80), true);
        assert!(route.writable());
        for raw in [[0, 55, 8], [0, 0, 128], [0, 75, 0xc9], [0, 95, 0x21]] {
            for n in [60, 80, 100] {
                let mut io = Fake::new(raw, "");
                io.support6 = Some(8);
                let v = transaction(&mut io, control, 80, true, Some(60), None);
                assert_eq!(v.admission, ChargeAdmission::ManualUnrecognized);
                assert_eq!((v.capability, v.percent), (Battery::Confirmed, None));
                assert!(io.writes.is_empty() && !v.restored && !v.explicit);
                assert!(repair_target(&v, Some((60, true))).is_none());
                let v = transaction(&mut io, control, 80, true, Some(60), Some(n));
                assert_eq!(v.result, ChargeResult::Verified(n));
                assert_eq!(v.recheck, Some(Some(raw.into())));
                assert_eq!(v.recheck_support6, Some(8));
                assert!(v.explicit && !v.restored && v.issue.is_none());
                assert_eq!(
                    io.writes,
                    [
                        (UP, n),
                        (DOWN, n - 5),
                        (MODE, raw[2] & !MASK | selector(n).unwrap())
                    ]
                );
            }
        }
        for (fault, issue) in [
            ("outside", ChargeIssue::SampleChanged),
            ("recheck_missing", ChargeIssue::RecheckMissing),
            ("up", ChargeIssue::UpperWrite),
            ("during", ChargeIssue::SelectorChanged),
            ("mode", ChargeIssue::SelectorWrite),
            ("timeout", ChargeIssue::ReadbackMissing),
            ("selector", ChargeIssue::ReadbackMismatch),
            ("shared", ChargeIssue::SharedBitsChanged),
        ] {
            let mut io = Fake::new([0, 55, 8], fault);
            io.support6 = Some(8);
            let v = transaction(&mut io, control, 80, true, Some(60), Some(80));
            assert_eq!(v.issue, Some(issue), "{fault}");
            assert!(!matches!(v.result, ChargeResult::Verified(_)));
            assert_eq!(io.writes.is_empty(), v.result == ChargeResult::Denied);
        }
        for support in [None, Some(0), Some(255)] {
            let mut io = Fake::new([0, 55, 8], "");
            io.support6 = support;
            let v = transaction(&mut io, control, 80, true, None, Some(80));
            assert_eq!(v.admission, ChargeAdmission::ManualUnrecognized);
            assert_eq!(v.result, ChargeResult::Verified(80));
        }
    }
    #[test]
    fn cold_reset_requires_modern_identity_and_clean_bytes_not_support_flags() {
        for (support, bytes, fault, raw, granted) in [
            (Some(0xec), 180, "", [0; 3], true),
            (None, 180, "", [0; 3], true),
            (Some(0xff), 180, "", [0; 3], true),
            (Some(0xe4), 180, "", [0; 3], true),
            (Some(0xec), 79, "", [0; 3], false),
            (Some(0xec), 180, "lost", [0; 3], true),
            (Some(0xe4), 180, "", [0, 0, 0x80], true),
        ] {
            let mut io = Fake::new(raw, fault);
            io.support6 = support;
            let initial = transaction(&mut io, GM, bytes, true, None, None);
            assert_eq!(initial.support6, support);
            assert_eq!(initial.capability == Battery::Confirmed, granted);
            assert_eq!(initial.percent, None);
            assert!(io.writes.is_empty());
            io.support6 = support;
            let r = transaction(&mut io, GM, bytes, true, None, Some(80));
            if granted {
                assert_eq!(r.result, ChargeResult::Verified(80));
                assert_eq!(
                    io.writes,
                    [(UP, 80), (DOWN, 75), (MODE, (raw[2] & !MASK) | 16)]
                );
            } else {
                assert_eq!(r.capability, Battery::Pending);
                assert!(io.writes.is_empty());
            }
        }
    }
    #[test]
    fn q69_community_threshold_only_never_claims_repairs_or_releases_a_slot() {
        for n in [60, 80, 100] {
            for slot in [0xff, 4, 7] {
                for gate in [2, 6] {
                    for prior in [false, true] {
                        for repair in [false, true] {
                            let mut io = Slot::new(n, gate, slot);
                            io.fault = "threshold_only";
                            let mut state = GateState::default();
                            let result = state.begin(&mut io, n, prior, repair);
                            let expected = match n {
                                100 if slot != 255 => GateResult::Failed,
                                60 | 80 if gate == 6 => GateResult::Native,
                                _ => GateResult::Unowned,
                            };
                            assert_eq!(result, expected);
                            assert!(io.writes.is_empty() && !state.owned && state.watch.is_none());
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn charge_clear_and_explicit_full_are_distinct_readings() {
        for (raw, percent, phase) in [
            ([0, 0, 0], None, ChargePhase::NoLimit),
            ([0, 0, 8], None, ChargePhase::NoLimit),
            ([100, 95, 1], Some(100), ChargePhase::Unknown),
            ([228, 95, 9], Some(100), ChargePhase::Unknown),
            ([100, 95, 33], None, ChargePhase::Unknown),
            ([0, 0, 40], None, ChargePhase::Unknown),
            ([255, 0, 0], None, ChargePhase::Unknown),
        ] {
            let mut io = Fake::new(raw, "");
            let view = transaction(&mut io, S002, 180, true, None, None);
            assert_eq!(view.percent, percent);
            assert_eq!(ChargeState::initial_phase(view.admission), phase);
            assert_eq!(view.unconfigured(), phase == ChargePhase::NoLimit);
            assert!(io.writes.is_empty());
        }
    }
    #[test]
    fn charge_restore_must_not_publish_initial_reset_as_unlimited() {
        for fault in ["", "upper", "fallback"] {
            let mut io = Fake::new([0; 3], fault);
            let view = transaction(&mut io, S002, 180, true, Some(80), None);
            assert!(!view.unconfigured());
        }
    }
    #[test]
    fn q69_s002_lower_optional_selector_and_release() {
        for down in [0, 75, 255, 1] {
            for mode in [0x11, 0x21, 1] {
                let raw = [0xd0, down, mode | 8];
                assert_eq!(
                    charge_observation(S002, 180, false, Some(raw.into()), None),
                    (Battery::Pending, Some(80), ChargeAdmission::Ineligible)
                );
                for fault in ["down", "lower", "fallback", ""] {
                    let mut io = Fake::new(raw, fault);
                    let v = transaction(&mut io, S002, 180, true, None, Some(80));
                    if fault == "fallback" {
                        assert_eq!(v.result, ChargeResult::Unconfirmed)
                    } else {
                        assert_eq!(v.result, ChargeResult::Verified(80));
                        assert_eq!(io.raw[2] & !MASK, 9);
                        assert_eq!(v.lower_sent, Some(fault != "down"));
                    }
                }
            }
        }
        assert_eq!(threshold([60, 0, 1], S002), None);
        assert_eq!(threshold([100, 95, 33], S002), None);
        let mut io = Fake::new([0; 3], "");
        assert!(!transaction(&mut io, GM, 180, true, Some(100), None).restored);
        assert!(io.writes.is_empty());
        let mut slot = Slot::new(80, 2, 255);
        slot.v.raw.up |= 128;
        assert_eq!(apply_gate(&mut slot, 80, false, false), GateResult::Native);
        assert!(slot.writes.is_empty());
    }
    #[test]
    fn q69_shutdown_pending_only() {
        for active in [false, true] {
            let mut state = GateState::default();
            let mut io = Slot::new(60, 2, 4);
            state.begin(&mut io, 60, true, true);
            if active {
                io.v.gate = 6;
            }
            let when = state.finish().unwrap();
            assert_eq!(state.check(&mut io, when).unwrap().2, !active);
            assert!(state.watch.is_none() && state.finish().is_none());
            assert_eq!(io.v.slot, if active { 4 } else { 255 });
            assert_eq!(io.v.raw.up, 60);
        }
    }
    #[test]
    fn q69_same_target_stale_generation() {
        let mut s = GateState::default();
        let mut slot = Slot::new(80, 2, 255);
        s.arm(80, false);
        let stale = s.watch;
        s.invalidate();
        s.arm(80, true);
        let new = s.watch.unwrap();
        s.watch = stale;
        assert!(s
            .check(&mut slot, new.started + Duration::from_secs(9))
            .is_none());
        assert!(slot.writes.is_empty());
    }
    #[test]
    fn route_b_signatures_reached_and_pd() {
        for (control, raw, n) in [
            (GM, [80, 75, 1], 80),
            (GM, [0xbc, 55, 33], 60),
            (S002, [0xd0, 0, 33], 80),
            (SYNTHETIC, [60, 55, 33], 60),
        ] {
            assert_eq!(
                charge_observation(control, 80, true, Some(raw.into()), None),
                (Battery::Confirmed, Some(n), ChargeAdmission::Preset)
            );
            let mut io = Fake::new(raw, "");
            assert_eq!(
                transaction(&mut io, control, 180, true, None, Some(100)).result,
                ChargeResult::Verified(100)
            );
            assert_eq!(io.raw, [100, 95, 1]);
        }
        for v in [0, 1, 2, 4, 6, 9, 10, 12, 14] {
            assert!(supply::consistent(true, v))
        }
        for v in [8, 16, 32, 56] {
            assert!(supply::consistent(true, v) && !supply::consistent(false, v))
        }
        for control in [GM, S002, SYNTHETIC] {
            let mut io = Fake::new([100, 95, 1], "fallback");
            let r = transaction(&mut io, control, 180, true, None, Some(80));
            assert_eq!(
                r.percent,
                if control == SYNTHETIC { None } else { Some(80) }
            );
        }
        assert_eq!(
            transaction(
                &mut Fake::new([100, 95, 1], "zero"),
                S002,
                180,
                true,
                None,
                Some(80)
            )
            .percent,
            Some(80)
        );
    }
    #[test]
    fn legacy_unknown_and_non_native_never_write() {
        for (control, bytes, native) in [
            (GM, 79, true),
            (GM, 0, true),
            (S002, 180, false),
            ([0, 0, 1, 64], 180, true),
            ([255, 0, 1, 0], 180, true),
            ([16, 4, 1, 64], 180, true),
            ([16, 5, 1, 64], 180, true),
            ([16, 255, 1, 64], 180, true),
            ([16, 0, 1, 255], 180, true),
        ] {
            for raw in [[0, 0, 0], [0xd0, 0, 33], [0, 55, 8]] {
                let mut io = Fake::new(raw, "");
                io.support6 = Some(8);
                for req in [None, Some(100)] {
                    assert_eq!(
                        transaction(&mut io, control, bytes, native, Some(60), req).capability,
                        Battery::Pending
                    );
                }
                assert!(io.writes.is_empty());
            }
        }
        for raw in [[255, 255, 255], [255, 0, 1], [0, 0, 255], [80, 75, 255]] {
            let mut io = Fake::new(raw, "");
            let r = transaction(&mut io, [16, 0, 1, 64], 180, true, Some(60), Some(100));
            assert_eq!((r.capability, r.percent), (Battery::Pending, None));
            assert!(io.writes.is_empty());
        }
    }
    #[test]
    fn r29_unknown_thresholds_never_restore_and_preserve_optional_lower() {
        for raw in [
            [0, 255, 0],
            [128, 0, 0],
            [0, 101, 8],
            [0, 0, 49],
            [0, 5, 48],
            [80, 0, 49],
            [99, 0, 1],
        ] {
            for fault in ["", "down_missing", "down_changed", "lost"] {
                let mut io = Fake::new(raw, fault);
                let first = transaction(&mut io, SYNTHETIC, 180, true, Some(60), None);
                assert!(
                    first.admission.manual_only()
                        && first.percent.is_none()
                        && io.writes.is_empty()
                );
                assert_eq!(
                    diagnostic(first.raw).lower,
                    (fault != "down_missing").then_some(raw[1])
                );
                let mut io = Fake::new(raw, fault);
                let v = transaction(&mut io, SYNTHETIC, 180, true, Some(60), Some(80));
                assert_eq!(v.result, ChargeResult::Verified(80));
                assert_eq!(io.raw[2] & !MASK, raw[2] & !MASK);
            }
        }
        let mut io = Fake::new([0; 3], "down_missing");
        let v = transaction(&mut io, GM, 180, true, Some(80), None);
        assert!(v.admission.manual_only() && io.writes.is_empty());
    }
    #[test]
    fn r34_bit_zero_is_preserved_and_drift_is_not_a_selector_quirk() {
        for mode in [0, 1, 8, 9, 17, 33, 41] {
            for n in [60, 80, 100] {
                let mut io = Fake::new([80, 75, mode], "bit0");
                let view = transaction(&mut io, S002, 180, true, None, Some(n));
                assert_eq!(view.issue, Some(ChargeIssue::SharedBitsChanged));
                assert_eq!(io.writes[2].1 & 1, mode & 1);
            }
        }
        assert_eq!(threshold([80, 0, 0], S002), None);
        assert!(!reset([0, 0, 40].into()));
    }
    #[test]
    fn checked_rmw_keeps_all_shared_bits_and_stops_on_failure() {
        for shared in (0..=255u8).filter(|v| v & MASK == 0) {
            for target in [60, 80, 100] {
                let mut io = Fake::new([0xd0, 75, shared | 16], "");
                let r = transaction(&mut io, GM, 180, true, None, Some(target));
                assert_eq!(r.result, ChargeResult::Verified(target));
                assert_eq!(
                    io.writes,
                    [
                        (UP, target),
                        (DOWN, target - 5),
                        (MODE, shared | selector(target).unwrap())
                    ]
                );
            }
        }
        for (fault, count) in [
            ("missing", 0),
            ("outside", 0),
            ("up", 1),
            ("mode", 3),
            ("during", 3),
            ("shared", 3),
            ("upper", 3),
            ("selector", 3),
            ("timeout", 3),
        ] {
            let mut io = Fake::new([60, 55, 0xa9], fault);
            let r = transaction(&mut io, GM, 180, true, None, Some(100));
            assert_eq!(io.writes.len(), count);
            if count == 0 {
                assert_eq!(r.result, ChargeResult::Denied)
            } else {
                assert_eq!(r.result, ChargeResult::Unconfirmed);
                assert_eq!(r.percent, None);
            }
        }
    }
    #[test]
    fn restore_only_on_clean_reset_and_never_override_a_live_limit() {
        for mode in [0, 1, 17, 33, 8, 9, 25, 41] {
            let mut io = Fake::new([0, 0, mode], "");
            assert_eq!(
                transaction(&mut io, GM, 180, true, None, None).capability,
                Battery::Confirmed
            );
            assert_eq!(
                transaction(&mut io, [16, 0, 1, 64], 180, true, None, None).capability,
                Battery::Confirmed
            );
            assert!(io.writes.is_empty());
            let view = transaction(&mut io, GM, 180, true, Some(60), None);
            assert!(view.restored && view.percent == Some(60));
            assert_eq!(io.writes.len(), 3);
        }
        for fault in ["outside", "timeout", ""] {
            let mut io = Fake::new(
                if fault.is_empty() {
                    [80, 75, 1]
                } else {
                    [0, 0, 0]
                },
                fault,
            );
            let r = transaction(&mut io, GM, 180, true, Some(60), None);
            assert!(!r.restored);
            if fault == "timeout" {
                assert_eq!(r.percent, None);
                assert_eq!(io.writes.len(), 3);
            } else {
                assert_eq!(r.percent, Some(80));
                assert!(io.writes.is_empty());
            }
        }
    }
}

/// Describe an unconfirmed sample using the same signature as the write gate.
pub fn missing_charge_reason(raw: Option<Thresholds>) -> openme_protocol::diagnostics::ChargeCheck {
    use openme_protocol::diagnostics::ChargeCheck::*;
    match raw {
        None => MissingRead,
        Some(v) if reset(v) => ResetUnproven,
        Some(Thresholds { up: 0, .. }) => InvalidReset,
        Some(Thresholds { up, .. }) if selector(up & 127).is_some() => SelectorMismatch,
        _ => UnknownThreshold,
    }
}

#[test]
fn r26_charge_explains_failed_evidence() {
    use openme_protocol::diagnostics::ChargeCheck::*;
    for (sample, reason) in [
        (None, MissingRead),
        (Some([0, 0, 8]), ResetUnproven),
        (Some([0, 255, 0]), InvalidReset),
        (Some([80, 74, 0]), SelectorMismatch),
        (Some([33, 0, 0]), UnknownThreshold),
    ] {
        assert_eq!(missing_charge_reason(sample.map(Into::into)), reason);
    }
}

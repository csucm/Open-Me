//! Native Tongfang limit transaction. Only the threshold pair, selector and guarded override are writable.
use super::*;
use openme_protocol::{ChargeObservation, ChargePhase, ChargeState, Signal};
use serde_json::json;
use std::time::{Duration, Instant};

const MASK: u8 = 0x31;
const UP: u16 = ec::ADDR_BATTERY_LIMIT_UP;
const DOWN: u16 = ec::ADDR_BATTERY_LIMIT_DOWN;
const MODE: u16 = ec::ADDR_BATTERY_PROTECTION_MODE;
const OVERRIDE: u16 = 0x0770;
const GATE: u16 = 0x0742;
const _: () = assert!(UP == 0x07b9 && DOWN == 0x07d0 && MODE == 0x07a6 && OVERRIDE == 0x0770);

#[allow(dead_code)]
pub(super) fn external_power(p: u8) -> bool {
    p & 0x3e == 0 || p & 7 != 0
}
fn selector(target: u8) -> Option<u8> {
    match target {
        60 => Some(0x21),
        80 => Some(0x11),
        100 => Some(1),
        _ => None,
    }
}
fn reset([up, down, mode]: [u8; 3]) -> bool {
    up == 0 && down == 0 && mode & !(MASK | 0x08) == 0 && matches!(mode & MASK, 0 | 1 | 17 | 33)
}
fn threshold([up, _, mode]: [u8; 3], control: [u8; 4]) -> Option<u8> {
    let target = up & 0x7f;
    let actual = mode & MASK;
    let expected = selector(target)?;
    // Only the observed selector quirks depend on the EC project.
    let compatible = match (control[0], target) {
        (26, 80) => matches!(actual, 1 | 33),
        (16, 60 | 80) => actual == 1,
        _ => false,
    };
    (actual == expected || (compatible && family::charge_control(control))).then_some(target)
}
pub fn charge_observation(
    control: [u8; 4],
    bytes: usize,
    native: bool,
    raw: Option<[u8; 3]>,
    support6: Option<u8>,
    bound: bool,
) -> (Battery, Option<u8>) {
    let support2 = control[3];
    let percent = raw.and_then(|r| threshold(r, control));
    let eligible = native && bytes >= 80 && family::charge_control(control);
    // A matching live preset is evidence even on firmware without Support2
    // bit 6. With cleared thresholds, require an independent capability or
    // a limit previously verified on this device. Neither flag alone makes
    // missing, inconsistent or unrecognised register data writable.
    let reset_supported =
        support2 & 0x40 != 0 || support6.is_some_and(|v| v != 0xff && v & 0x08 != 0) || bound;
    let signature = percent.is_some() || (raw.is_some_and(reset) && reset_supported);
    (
        if eligible && signature {
            Battery::Confirmed
        } else {
            Battery::Pending
        },
        percent,
    )
}

trait Registers {
    fn support6(&mut self) -> Option<u8>;
    fn authorized(&self) -> bool;
    fn report_read(&self, _view: &Reading) {}
    fn read(&mut self) -> Option<[u8; 3]>;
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
    fn read(&mut self) -> Option<[u8; 3]> {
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
    raw: Option<[u8; 3]>,
    support6: Option<u8>,
    restored: bool,
    lower_sent: Option<bool>,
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
    let (capability, percent) =
        charge_observation(control, bytes, native, raw, support6, stored.is_some());
    let mut view = Reading {
        capability,
        percent,
        result: ChargeResult::Denied,
        raw,
        support6,
        restored: false,
        lower_sent: None,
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
    let Some(bits) = selector(target) else {
        return view;
    };
    // An initial reset grant may depend entirely on the live support byte.
    if reset(before) {
        view.support6 = io.support6();
    }
    let current = io.read();
    (view.capability, view.percent) = charge_observation(
        control,
        bytes,
        native,
        current,
        view.support6,
        stored.is_some(),
    );
    if !current
        .is_some_and(|v| v[0] == before[0] && v[2] == before[2] && (request.is_some() || reset(v)))
        || view.capability != Battery::Confirmed
        || !io.authorized()
    {
        view.raw = current;
        return view;
    }
    let mut matched = false;
    let sent = io.write_upper(target) && {
        view.lower_sent = Some(io.write_lower(target - 5));
        io.modify_mode(|cur| {
            matched = cur == before[2];
            if matched {
                (cur & !MASK) | bits
            } else {
                cur
            }
        }) && matched
    };
    view.raw = io.read();
    if sent
        && view.raw.is_some_and(|after| {
            io.authorized()
                && threshold(after, control) == Some(target)
                && (after[2] ^ before[2]) & !MASK == 0
        })
    {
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
    raw: [u8; 3],
}
impl Evidence {
    fn active(self) -> bool {
        self.gate != 255 && self.gate & 4 != 0
    }
    fn matches(self, target: u8) -> bool {
        self.raw[0] & 127 == target
    }
    fn effective(self) -> bool {
        self.active() || self.raw[0] & 128 != 0
    }
}
trait GateIo {
    fn override_allowed(&self) -> bool;
    // None includes changed identity. No register is writable without this evidence.
    fn evidence(&mut self) -> Option<Evidence>;
    fn exchange_slot(&mut self, expected: u8, next: u8) -> Option<bool>;
}
impl GateIo for &Physical {
    fn override_allowed(&self) -> bool {
        let p = &self.platform;
        family::override_eligible(&p.identity, p.control, p.charge_nvram)
    }
    fn evidence(&mut self) -> Option<Evidence> {
        if !self.charge_authorized() {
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
        let down = observed([DOWN]).map_or(255, |[n]| n);
        if !self.charge_authorized() {
            return None;
        }
        Some(Evidence {
            gate,
            slot,
            raw: [up, down, mode],
        })
    }
    fn exchange_slot(&mut self, expected: u8, next: u8) -> Option<bool> {
        if !self.override_allowed()
            || !self.charge_authorized()
            || !matches!((expected, next), (0xff, 4) | (4, 0xff))
        {
            return None;
        }
        let mut matched = false;
        let wrote = ec::wmi_modify_ec_checked(OVERRIDE, |cur| {
            matched = cur == expected;
            if matched {
                next
            } else {
                cur
            }
        });
        matched.then(|| {
            wrote == Some(next) && observed([OVERRIDE]) == Some([next]) && self.charge_authorized()
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GateResult {
    Native,
    Unowned,
    Owned,
    Retained { active: bool },
    Reverted,
    Failed,
}

// Keep the threshold even if the firmware does not implement the override.
// Never clean an unrecognized value, even after an ambiguous write result.
fn apply_gate(io: &mut impl GateIo, target: u8, owned: bool, repair_only: bool) -> GateResult {
    use GateResult::*;
    let Some(v) = io.evidence().filter(|v| v.matches(target)) else {
        return Failed;
    };
    if !io.override_allowed() {
        // Threshold-only families may observe another owner's gate, never
        // acquire it or report a full handoff while a non-default slot remains.
        return match target {
            100 if v.slot != 0xff => Failed,
            60 | 80 if v.effective() => Native,
            _ => Unowned,
        };
    }
    match target {
        100 if !repair_only => {
            if v.slot == 0xff {
                Unowned
            } else if v.slot == 4 && io.exchange_slot(4, 0xff) == Some(true) {
                Reverted
            } else {
                Failed
            }
        }
        // A lit gate may be the result of our own override. Retaining it is a read.
        60 | 80 if v.slot == 4 && owned => Retained { active: v.active() },
        60 | 80 if v.effective() => Native,
        60 | 80 if v.slot == 0xff && (!repair_only || owned) => {
            match io.exchange_slot(0xff, 4) {
                Some(true) => Owned,
                // A compare miss did not attempt a write. Never undo a third-party 04.
                None => Failed,
                Some(false) => {
                    if io
                        .evidence()
                        .is_some_and(|cur| cur.matches(target) && cur.slot == 4)
                    {
                        let _ = io.exchange_slot(4, 0xff);
                    }
                    Failed
                }
            }
        }
        _ => Unowned,
    }
}
#[derive(Debug, Clone, Copy)]
pub(super) struct Watch {
    target: u8,
    generation: u64,
    started: Instant,
    final_check: bool,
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
    pub(super) prior: Option<(u8, bool)>,
    pub(super) state: ChargeState,
}
fn repair_target(view: &Reading, stored: Option<(u8, bool)>) -> Option<u8> {
    let (target, owned) = stored?;
    (view.capability == Battery::Confirmed
        && view.result == ChargeResult::Denied
        && owned
        && matches!(target, 60 | 80)
        && view.percent == Some(target))
    .then_some(target)
}

fn settle_gate(view: &mut Reading, result: GateResult) {
    if result == GateResult::Failed && matches!(view.result, ChargeResult::Verified(_)) {
        view.result = ChargeResult::Unconfirmed;
        view.percent = None;
        view.restored = false;
    }
}
impl GateState {
    fn begin(
        &mut self,
        io: &mut impl GateIo,
        target: u8,
        previous: bool,
        repair: bool,
    ) -> GateResult {
        self.watch = None;
        self.generation = self
            .generation
            .checked_add(1)
            .expect("charge generation exhausted");
        let result = apply_gate(io, target, previous, repair);
        self.owned = matches!(result, GateResult::Owned | GateResult::Retained { .. });
        // A new threshold always needs its own observation, even when the gate is lit.
        if self.owned && !matches!(result, GateResult::Retained { active: true } if repair) {
            self.watch = Some(Watch {
                target,
                generation: self.generation,
                started: Instant::now(),
                final_check: false,
            });
        }
        result
    }
    fn finish(&mut self) -> Option<Instant> {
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
        if let Some(current) = v.filter(|v| self.owned && v.matches(plan.target) && v.slot == 4) {
            if !current.effective() {
                if plan.final_check {
                    reverted = io
                        .evidence()
                        .is_some_and(|e| e.matches(plan.target) && e.slot == 4 && !e.effective())
                        && io.exchange_slot(4, 0xff) == Some(true);
                    if reverted {
                        self.owned = false;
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
impl Physical {
    fn update_owner(&self, target: u8, owned: bool) -> bool {
        let p = &self.platform;
        self.store
            .update_ownership(&p.device_key, [p.control[2], p.control[3]], target, owned)
            == Save::Saved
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
        if self.gate.device != self.platform.device_key {
            self.gate.watch = None;
            return None;
        }
        let mut gate = std::mem::take(&mut self.gate);
        let result = gate.check(&mut &*self, now);
        self.gate = gate;
        let (plan, before, reverted) = result?;
        let v = if reverted {
            (&*self).evidence()
        } else {
            before
        };
        let stable = v.filter(|e| e.matches(plan.target));
        let valid = stable.filter(|e| e.slot == if reverted { 255 } else { 4 });
        let state = &mut self.gate.state;
        state.gate_active = stable.map(|e| e.active().into()).unwrap_or_default();
        state.reached = stable
            .map(|e| (e.raw[0] & 128 != 0).into())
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
        let saved = reverted.then(|| self.update_owner(plan.target, false));
        let extra = v.and_then(|_| observed([0x087f, 0x07cc]));
        eprintln!(
            "battery.effect {}",
            json!({
                "stage":if closing {"closing"} else if plan.final_check {"7s"} else {"2s"},
                "target":plan.target,"gate":v.map(|v|v.gate),"gate_active":v.map(Evidence::active),
                "override_reg":v.map(|v|v.slot),"upper_raw":v.map(|v|v.raw[0]),
                "reached":v.map(|v|v.raw[0]&128!=0),"lower":v.map(|v|v.raw[1]),"mode":v.map(|v|v.raw[2]),
                "latch":extra.map(|e|e[0]),"power":extra.map(|e|e[1]),
                "reverted_override":observation.state.phase==ChargePhase::RolledBack,"ownership_saved":saved,
            })
        );
        Some(observation)
    }
    pub(super) fn limit_transaction(&mut self, request: Option<u8>) -> Reading {
        let p = &self.platform;
        let held = self
            .store
            .battery_limit(&p.device_key, [p.control[2], p.control[3]]);
        let stored = held.as_ref().map(|(_, v)| (v.percent, v.override_owned));
        let previous = stored.is_some_and(|(n, owned)| owned && n != 100);
        let route = family::classify(&p.identity, p.control, p.charge_nvram, self.native_switch());
        let mut io = &*self;
        let mut view = transaction(
            &mut io,
            p.control,
            // GPU route discovery can fail after reading a valid firmware header.
            // Use the same independent measurement as the startup probe.
            p.charge_nvram.unwrap_or_default(),
            route == Battery::Confirmed,
            stored.map(|v| v.0),
            request,
        );
        if route != Battery::Confirmed {
            view.capability = route;
        }
        if view.result == ChargeResult::Unconfirmed {
            self.gate.watch = None;
            self.gate.generation = self.gate.generation.saturating_add(1);
        }
        let repair = request.is_none() && view.result == ChargeResult::Denied;
        let target = match view.result {
            ChargeResult::Verified(n) => Some(n),
            _ if repair => repair_target(&view, stored),
            _ => None,
        };
        let mut outcome = None;
        if let Some(n) = target {
            let mut gate = GateState {
                generation: self.gate.generation,
                device: p.device_key.clone(),
                prior: stored,
                ..Default::default()
            };
            let status = gate.begin(&mut &*self, n, previous, repair);
            self.gate = gate;
            outcome = Some(status);
            settle_gate(&mut view, status);
            drop(held);
            if request.is_none()
                && !repair
                && status != GateResult::Failed
                && previous != self.gate.owned
            {
                if !self.update_owner(n, self.gate.owned) {
                    eprintln!("battery.persistence {}", json!({"saved":false}));
                }
            }
        }
        if request.is_none() || view.result != ChargeResult::Denied {
            let evidence = (&*self)
                .evidence()
                .filter(|e| Some(e.raw[0] & 127) == view.percent);
            if let ChargeResult::Verified(n) = view.result {
                // A changed selector, lost shared bit or displaced slot invalidates the receipt.
                if !evidence.is_some_and(|e| {
                    view.raw.is_some_and(|raw| (raw[2] ^ e.raw[2]) & !MASK == 0)
                        && (n != 100 || e.slot == 255)
                        && (!self.gate.owned || e.slot == 4)
                }) {
                    settle_gate(&mut view, GateResult::Failed);
                    self.gate.watch = None;
                    self.gate.owned = false;
                }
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
                    .map(|v| (v[0] & 128 != 0).into())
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
                nvram_modern: p.charge_nvram.map(|v| (v >= 80).into()).unwrap_or_default(),
            };
        }
        if request.is_some()
            || view.result != ChargeResult::Denied
            || matches!(outcome, Some(GateResult::Owned | GateResult::Failed))
        {
            self.report_charge("battery.write", &view);
        }
        view
    }
    fn report_charge(&self, kind: &str, view: &Reading) {
        let p = &self.platform;
        let [project, platform, support1, support2] = p.control;
        let extras = observed([0x0770, 0x0742, 0x087f, 0x07cc]);
        let upper = view.raw.map(|r| r[0]);
        eprintln!(
            "{} {}",
            kind,
            json!({
                "project":project,"platform":platform,"override_reg":extras.map(|v|v[0]),"gate":extras.map(|v|v[1]),
                "support1":support1,"support2":support2,"support6":view.support6,
                "upper_raw":upper,"upper":upper.map(|v|v&127),"reached":upper.map(|v|v&128!=0),
                "lower":view.raw.map(|v|v[1]),"mode":view.raw.map(|v|v[2]),"latch":extras.map(|v|v[2]),
                "power":extras.map(|v|v[3]),"nvram_bytes":p.charge_nvram,"capability":format!("{:?}",view.capability),
                "lower_sent":view.lower_sent,"percent":view.percent,"restored":view.restored,"override_owned":self.gate.owned
            })
        );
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
        fn read(&mut self) -> Option<[u8; 3]> {
            self.reads += 1;
            match (self.reads, self.fault) {
                (1, "missing") | (3, "timeout") => return None,
                (2, "outside") => self.raw = [80, 75, 17],
                (3, "shared") => self.raw[2] ^= 0x80,
                (3, "lower") => self.raw[1] = 1,
                (3, "upper") => self.raw[0] = 99,
                (3, "selector") => self.raw[2] = 0x31,
                (3, "fallback") => self.raw[2] = 1,
                (3, "zero") => self.raw = [0xd0, 0, 0x21],
                _ => (),
            }
            Some(self.raw)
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
                    raw: [target, target - 5, selector(target).unwrap()],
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
        fn exchange_slot(&mut self, expected: u8, next: u8) -> Option<bool> {
            if self.fault == "raced" {
                self.v.slot = 4;
            }
            if self.v.slot != expected {
                return None;
            }
            assert!(matches!((expected, next), (0xff, 4) | (4, 0xff)));
            self.writes.push((OVERRIDE, next));
            if self.fault == "blocked" {
                return Some(false);
            }
            self.v.slot = if self.fault == "oem" { 7 } else { next };
            Some(self.v.slot == next && !(self.fault == "lost_ack" && next == 4))
        }
    }
    #[test]
    fn gated_limits_never_overwrite_oem_and_full_charge_releases_only_four() {
        use GateResult::*;
        for (target, gate, slot, owned, expected, written) in [
            (60, 6, 255, false, Native, None),
            (80, 6, 4, true, Retained { active: true }, None),
            (60, 2, 255, false, Owned, Some(4)),
            (80, 2, 255, false, Owned, Some(4)),
            (60, 2, 7, true, Unowned, None),
            (80, 2, 4, false, Unowned, None),
            (60, 2, 4, true, Retained { active: false }, None),
            (100, 6, 4, false, Reverted, Some(255)),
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
        for (fault, written, after) in [
            ("lost_ack", vec![4, 255], 255),
            ("blocked", vec![4], 255),
            ("raced", vec![], 4),
            ("oem", vec![4], 7),
        ] {
            let mut slot = Slot::new(60, 2, 255);
            slot.fault = fault;
            assert_eq!(apply_gate(&mut slot, 60, false, false), Failed);
            assert_eq!(
                slot.writes,
                written
                    .into_iter()
                    .map(|v| (OVERRIDE, v))
                    .collect::<Vec<_>>()
            );
            assert_eq!(slot.v.slot, after);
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
            let mut io = Slot::new(60, 2, 255);
            gate.begin(&mut io, 60, false, false);
            let start = gate.watch.unwrap().started;
            assert!(gate
                .check(&mut io, start + Duration::from_millis(1999))
                .is_none());
            if case == "early" {
                io.v.gate = 6;
            }
            if case == "reached" {
                io.v.raw[0] |= 128;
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
                "target" => io.v.raw[0] = 80,
                "slot" => io.v.slot = 7,
                "late" => io.v.gate = 6,
                "cancel" => gate.watch = None,
                "superseded" => {
                    io.v.raw[0] = 100;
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
                    2
                } else {
                    1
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
    fn lit_override_survives_direct_limit_changes_and_persistence() {
        crate::storage::tests::exercise(|root, _| {
            let store = Store::open(root).unwrap();
            let key = "a".repeat(64);
            let support = [GM[2], GM[3]];
            let mut state = GateState::default();
            let mut io = Slot::new(60, 2, 255);
            assert_eq!(state.begin(&mut io, 60, false, false), GateResult::Owned);
            assert_eq!(
                store.save_limit(&key, support, 60, state.owned),
                Save::Saved
            );
            io.v.gate = 6;
            for (from, to) in [(60, 80), (80, 60)] {
                let prior = store.battery_limit(&key, support).unwrap().1;
                assert_eq!(prior.percent, from);
                assert!(prior.override_owned);
                let mut bank = Fake::new(io.v.raw, "");
                let view = transaction(&mut bank, GM, 180, true, Some(from), Some(to));
                assert_eq!(view.result, ChargeResult::Verified(to));
                io.v.raw = bank.raw;
                state.begin(&mut io, to, prior.override_owned, false);
                assert!(state.owned);
                let watch = state.watch.unwrap();
                assert_eq!(watch.target, to);
                assert!(!watch.final_check);
                assert_eq!(io.writes, [(OVERRIDE, 4)]);
                assert_eq!(
                    store.save_limit(&key, support, to, state.owned),
                    Save::Saved
                );
                let saved = store.battery_limit(&key, support).unwrap().1;
                assert_eq!((saved.percent, saved.override_owned), (to, true));
            }
        });
    }

    #[test]
    fn resume_keeps_owned_slot_read_only_and_observes_only_if_inactive() {
        for active in [true, false] {
            let mut io = Slot::new(80, if active { 6 } else { 2 }, 4);
            let mut bank = Fake::new(io.v.raw, "");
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
    fn resume_repairs_only_matching_owned_limit_once() {
        for (target, owned, gate, slot, reopen) in [
            (60, true, 2, 255, true),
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
        assert!(state.owned && state.watch.is_some());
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
                assert!(!family::override_eligible(&id, control, Some(180)));
                // A clean reset without any support evidence never authorizes a write.
                let unsupported = [project, platform, 0x80, 0];
                let route = family::classify(&id, unsupported, Some(80), true);
                let mut io = Fake::new([0, 0, 8], "");
                let v = transaction(&mut io, unsupported, 80, route.writable(), None, Some(80));
                assert_eq!(v.capability, Battery::Pending, "{unsupported:?}");
                assert!(io.writes.is_empty());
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
                assert_eq!(io.raw[2] & !MASK, 8);
            }
            assert_eq!(
                threshold([80, 0, 1], control).is_some(),
                matches!(project, 16 | 26)
            );
            assert_eq!(threshold([80, 0, 33], control).is_some(), project == 26);
            for (flags, raw, support6, fault, allowed) in [
                ([0x20, 0], [0, 0, 8], Some(8), "", true),
                ([0x20, 0], [0, 0, 8], Some(8), "lost", false),
                ([0x20, 0], [0, 0, 8], Some(255), "", false),
                ([0xa1, 0x94], [0, 0, 8], None, "", false),
                ([0xa1, 0x97], [0xbc, 0, 0x29], None, "", true),
                ([0x80, 0x40], [0, 0, 0], None, "missing", false),
                ([0x80, 0x40], [80, 75, 0x31], Some(8), "", false),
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
        assert!(!family::override_eligible(&id, control, Some(180)));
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
                assert_eq!(io.raw[2] & !MASK, 8);
            }
        }
        for (raw, support, fault) in [
            ([0; 3], None, ""),
            ([0; 3], Some(8), "lost"),
            ([0; 3], Some(8), "missing"),
            ([80, 0, 0x21], Some(8), ""),
        ] {
            let mut io = Fake::new(raw, fault);
            io.support6 = support;
            let v = transaction(&mut io, control, 80, route.writable(), None, Some(60));
            assert_eq!(v.capability, Battery::Pending);
            assert!(io.writes.is_empty());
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
    fn cold_reset_uses_only_valid_support_and_rechecks_before_write() {
        for (support, bytes, fault, raw, granted) in [
            (Some(0xec), 180, "", [0; 3], true),
            (None, 180, "", [0; 3], false),
            (Some(0xff), 180, "", [0; 3], false),
            (Some(0xe4), 180, "", [0; 3], false),
            (Some(0xec), 79, "", [0; 3], false),
            (Some(0xec), 180, "lost", [0; 3], false),
            (Some(0xec), 180, "", [0, 0, 0x80], false),
        ] {
            let mut io = Fake::new(raw, fault);
            io.support6 = support;
            let initial = transaction(&mut io, GM, bytes, true, None, None);
            assert_eq!(initial.support6, support);
            assert_eq!(
                initial.capability == Battery::Confirmed,
                granted || fault == "lost"
            );
            assert_eq!(initial.percent, None);
            assert!(io.writes.is_empty());
            io.support6 = support;
            let r = transaction(&mut io, GM, bytes, true, None, Some(80));
            if granted {
                assert_eq!(r.result, ChargeResult::Verified(80));
                assert_eq!(io.writes, [(UP, 80), (DOWN, 75), (MODE, 17)]);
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
    fn q69_s002_lower_optional_selector_and_release() {
        for down in [0, 75, 255, 1] {
            for mode in [0x11, 0x21, 1] {
                let raw = [0xd0, down, mode | 8];
                assert_eq!(
                    charge_observation(S002, 180, false, Some(raw), Some(8), true),
                    (Battery::Pending, Some(80))
                );
                for fault in ["down", "lower", "fallback", ""] {
                    let mut io = Fake::new(raw, fault);
                    let v = transaction(&mut io, S002, 180, true, None, Some(80));
                    if fault == "fallback" {
                        assert_eq!(v.result, ChargeResult::Unconfirmed)
                    } else {
                        assert_eq!(v.result, ChargeResult::Verified(80));
                        assert_eq!(io.raw[2] & !MASK, 8);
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
        slot.v.raw[0] |= 128;
        assert_eq!(apply_gate(&mut slot, 80, false, false), GateResult::Native);
        assert!(slot.writes.is_empty());
    }
    #[test]
    fn q69_shutdown_pending_only() {
        for active in [false, true] {
            let mut state = GateState::default();
            let mut io = Slot::new(60, 2, 255);
            state.begin(&mut io, 60, false, false);
            if active {
                io.v.gate = 6;
            }
            let when = state.finish().unwrap();
            assert_eq!(state.check(&mut io, when).unwrap().2, !active);
            assert!(state.watch.is_none() && state.finish().is_none());
            assert_eq!(io.v.slot, if active { 4 } else { 255 });
            assert_eq!(io.v.raw[0], 60);
        }
    }
    #[test]
    fn q69_same_target_stale_generation() {
        let mut s = GateState::default();
        let mut slot = Slot::new(80, 2, 255);
        s.begin(&mut slot, 80, false, false);
        let stale = s.watch;
        s.begin(&mut slot, 80, true, false);
        let new = s.watch.unwrap();
        s.watch = stale;
        assert!(s
            .check(&mut slot, new.started + Duration::from_secs(9))
            .is_none());
        assert_eq!(slot.writes, [(OVERRIDE, 4)]);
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
                charge_observation(control, 80, true, Some(raw), None, false),
                (Battery::Confirmed, Some(n))
            );
            let mut io = Fake::new(raw, "");
            assert_eq!(
                transaction(&mut io, control, 180, true, None, Some(100)).result,
                ChargeResult::Verified(100)
            );
            assert_eq!(io.raw, [100, 95, 1]);
        }
        for v in [0, 1, 2, 4, 6, 9, 10, 12, 14] {
            assert!(external_power(v))
        }
        for v in [8, 16, 32, 56] {
            assert!(!external_power(v))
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
            for raw in [[0, 0, 0], [0xd0, 0, 33]] {
                let mut io = Fake::new(raw, "");
                for req in [None, Some(100)] {
                    assert_eq!(
                        transaction(&mut io, control, bytes, native, Some(60), req).capability,
                        Battery::Pending
                    );
                }
                assert!(io.writes.is_empty());
            }
        }
        for raw in [
            [128, 0, 0],
            [0, 0, 0x80],
            [0, 0, 0x31],
            [0, 5, 1],
            [80, 0, 49],
            [99, 0, 1],
        ] {
            let mut io = Fake::new(raw, "");
            let r = transaction(&mut io, [16, 0, 1, 64], 180, true, Some(60), Some(100));
            assert_eq!((r.capability, r.percent), (Battery::Pending, None));
            assert!(io.writes.is_empty());
        }
    }
    #[test]
    fn checked_rmw_keeps_all_shared_bits_and_stops_on_failure() {
        for shared in (0..=255u8).filter(|v| v & MASK == 0) {
            for target in [60, 80, 100] {
                let mut io = Fake::new([0xd0, 75, shared | 17], "");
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
                Battery::Pending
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

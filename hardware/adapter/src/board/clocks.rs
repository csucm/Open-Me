//! One P0 transaction on the resident owner. All values here are native NVML MHz.
use super::*;
#[cfg(test)]
mod tests;
use openme_protocol::ClockResult;
use serde::{Deserialize, Serialize};
use std::cell::Cell;

/// Both arrays are [graphics, memory]. A missing read must never look like zero.
#[derive(Default, Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reading {
    pub nvml_mhz: Option<[i32; 2]>,
    pub nvapi_khz: Option<[i32; 2]>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Confirmed,
    AlreadyOriginal,
    Asleep,
    Device,
    Route,
    Supply,
    Driver,
    Readback,
    Unstable,
    Drift,
    Write,
    Verify,
    Range,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trace {
    pub restoring: bool,
    #[serde(default)]
    pub wake_attempted: bool,
    pub original_mhz: Option<[i32; 2]>,
    pub before_mhz: Option<[i32; 2]>,
    pub target_mhz: [i32; 2],
    pub attempted: [bool; 2],
    pub observed: Reading,
    pub reason: Reason,
}
impl Trace {
    fn new(restoring: bool, target_mhz: [i32; 2]) -> Self {
        Self {
            restoring,
            wake_attempted: false,
            original_mhz: None,
            before_mhz: None,
            target_mhz,
            attempted: [false; 2],
            observed: Reading::default(),
            reason: Reason::Confirmed,
        }
    }
    fn stable(&mut self, io: &dyn Device) -> Result<Image, Reason> {
        let mut read = || {
            self.observed = Reading::default();
            io.read(&mut self.observed).ok_or(Reason::Readback)
        };
        let image = read()?;
        if image != read()? {
            return Err(Reason::Unstable);
        }
        if !image.iter().all(|d| (d.min..=d.max).contains(&d.value)) {
            return Err(Reason::Range);
        }
        Ok(image)
    }
    fn write(&mut self, io: &dyn Device, i: usize, next: Image) -> Result<(), Reason> {
        self.attempted[i] = true;
        let ok = io.set(i, next[i].value);
        let actual = self.stable(io)?;
        if !ok {
            return Err(Reason::Write);
        }
        if actual != next {
            return Err(Reason::Verify);
        }
        Ok(())
    }
}
fn stock(mut image: Image) -> Image {
    for domain in &mut image {
        domain.value = 0;
    }
    image
}
pub(super) fn khz(image: Image) -> Option<[i32; 2]> {
    Some([
        image[0].value.checked_mul(1000)?,
        image[1].value.checked_mul(500)?,
    ])
}
fn values(image: Image) -> [i32; 2] {
    image.map(|d| d.value)
}
type Permit<'a> = &'a dyn Fn(bool, bool) -> Result<(), Reason>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Domain {
    pub value: i32,
    pub min: i32,
    pub max: i32,
    pub editable: bool,
}
type Image = [Domain; 2];

pub trait Device {
    /// None unless the same unique GPU and both independent readings agree.
    fn read(&self, observed: &mut Reading) -> Option<Image>;
    fn set(&self, domain: usize, native: i32) -> bool;
}

#[derive(Clone, Copy)]
pub(super) struct Owner {
    id: u64,
    // During an incomplete write this is the exact rollback image. After
    // confirmation it is always the fixed stock pair, never the preimage.
    restore_to: Image,
    last: Image,
    pending: Image,
    wake_used: bool,
    pub(super) confirmed: bool,
}

pub(super) struct Plan {
    device: Box<dyn Device>,
    before: Owner,
    target: Image,
}

impl Plan {
    fn prepare(
        device: Box<dyn Device>,
        id: u64,
        offsets: [i32; 2],
        trace: &mut Trace,
    ) -> Result<Self, Reason> {
        let original = trace.stable(&*device)?;
        trace.original_mhz = Some(values(original));
        trace.before_mhz = trace.original_mhz;
        let mut target = original;
        for i in 0..2 {
            if !openme_model::LIMITS[6 + i].valid(offsets[i]) {
                return Err(Reason::Range);
            }
            let value = offsets[i].checked_mul([1, 2][i]).ok_or(Reason::Range)?;
            let d = &mut target[i];
            // A nonzero request is admissible only when exit can return it to stock.
            if (value != d.value || value != 0)
                && (!d.editable
                    || !(d.min..=d.max).contains(&value)
                    || !(d.min..=d.max).contains(&0))
            {
                return Err(Reason::Range);
            }
            d.value = value;
        }
        trace.target_mhz = values(target);
        Ok(Self {
            device,
            before: Owner {
                id,
                restore_to: original,
                last: original,
                pending: original,
                confirmed: false,
                wake_used: false,
            },
            target,
        })
    }
    fn commit(
        self,
        slot: &Cell<Option<Owner>>,
        permit: Permit<'_>,
        report: &dyn Fn(Trace),
    ) -> ClockResult {
        let mut owner = self.before;
        let io = &*self.device;
        let mut trace = Trace::new(false, values(self.target));
        trace.original_mhz = Some(values(owner.restore_to));
        trace.before_mhz = trace.original_mhz;
        let result = (|| {
            for i in 0..2 {
                if owner.last[i] == self.target[i] {
                    continue;
                }
                permit(false, false)?;
                if trace.stable(io)? != owner.last {
                    return Err(Reason::Drift);
                }
                permit(false, false)?;
                owner.pending[i] = self.target[i];
                // Keep both admissible images even if the setter reports failure.
                slot.set(Some(owner));
                trace.write(io, i, owner.pending)?;
                owner.last = owner.pending;
                slot.set(Some(owner));
            }
            permit(false, false)?;
            if trace.stable(io)? != self.target {
                return Err(Reason::Verify);
            }
            Ok(())
        })();
        trace.reason = result.err().unwrap_or(Reason::Confirmed);
        if result.is_ok() {
            // A matching nonzero pair also belongs to the confirmed custom
            // session. Zero is absolute even if the driver was already offset.
            owner.restore_to = stock(self.target);
            owner.confirmed = true;
            slot.set((owner.last != owner.restore_to).then_some(owner));
            report(trace);
            return ClockResult::Confirmed;
        }
        report(trace);
        if slot.get().is_some() && restore(slot, permit, report, || Ok(io)) {
            ClockResult::Restored
        } else {
            ClockResult::Unconfirmed
        }
    }
}

// Open lazily so a sleeping or changed device is never probed to produce a log.
fn restore<'a>(
    slot: &Cell<Option<Owner>>,
    permit: Permit<'_>,
    report: &dyn Fn(Trace),
    open: impl FnOnce() -> Result<&'a dyn Device, Reason>,
) -> bool {
    let Some(mut owner) = slot.get() else {
        return true;
    };
    let mut trace = Trace::new(true, values(owner.restore_to));
    trace.original_mhz = Some(trace.target_mhz);
    let result = (|| {
        permit(true, false)?;
        let io = open()?;
        let current = trace.stable(io)?;
        trace.before_mhz = Some(values(current));
        // A driver reset may already have restored both domains. Never
        // write or accept a partial match, changed limits or another adapter.
        if current == owner.restore_to {
            return Ok(Reason::AlreadyOriginal);
        }
        if current != owner.last && current != owner.pending {
            return Err(Reason::Drift);
        }
        owner.last = current;
        owner.pending = current;
        for i in [1, 0] {
            let original = owner.restore_to[i].value;
            if owner.last[i].value == original {
                continue;
            }
            if trace.stable(io)? != owner.last {
                return Err(Reason::Drift);
            }
            permit(true, original > owner.last[i].value)?;
            owner.confirmed = false;
            owner.pending[i] = owner.restore_to[i];
            slot.set(Some(owner));
            trace.write(io, i, owner.pending)?;
            owner.last = owner.pending;
            slot.set(Some(owner));
        }
        if trace.stable(io)? != owner.restore_to {
            return Err(Reason::Verify);
        }
        Ok(Reason::Confirmed)
    })();
    if result.is_ok() {
        slot.set(None);
    }
    trace.reason = result.unwrap_or_else(|r| r);
    report(trace);
    result.is_ok()
}

// Spend the single attempt before probing. Failed or interrupted attempts
// must not be repeated on exit. A setter without readback is not proof of a change.
fn wake_pending(
    slot: &Cell<Option<Owner>>,
    allowed: bool,
    eligible: impl FnOnce(u64) -> bool,
    wake: impl FnOnce(),
) -> bool {
    let Some(mut owner) = slot.get() else {
        return false;
    };
    if !allowed || owner.wake_used || owner.last == owner.restore_to || !eligible(owner.id) {
        return false;
    }
    owner.wake_used = true;
    slot.set(Some(owner));
    wake();
    true
}

fn can_resume(image: Image) -> bool {
    let [core, memory] = values(image);
    [core, memory] != [0, 0]
        && openme_model::LIMITS[6].valid(core)
        && memory % 2 == 0
        && openme_model::LIMITS[7].valid(memory / 2)
        && image
            .iter()
            .all(|d| d.value == 0 || d.editable && (d.min..=d.max).contains(&0))
}

impl Physical {
    fn clocks_allowed(&self, id: u64, restoring: bool, raising: bool) -> Result<(), Reason> {
        if !self.gpu_power_platform() {
            return Err(Reason::Device);
        }
        match (self.platform.device_state)() {
            Some((key, true)) if key == id => (),
            Some((key, false)) if key == id => return Err(Reason::Asleep),
            _ => return Err(Reason::Device),
        }
        if (self.platform.tuning_route)() != self.platform.route {
            return Err(Reason::Route);
        }
        if self.performance_power()
            || restoring && !raising && self.same() && (self.platform.ac_online)() == Some(false)
        {
            Ok(())
        } else {
            Err(Reason::Supply)
        }
    }
    pub(super) fn manages_clocks(&self, id: u64, image: Image) -> bool {
        self.clocks.get().is_some_and(|o| {
            o.id == id
                && o.last == image
                && o.pending == image
                && o.restore_to == stock(image)
                && image != o.restore_to
        })
    }
    pub(super) fn read_clocks(&self, id: u64) -> Option<Image> {
        self.clocks_allowed(id, true, false).ok()?;
        let io = self.open_driver(id).ok()?;
        let image = Trace::new(false, [0, 0]).stable(&*io).ok()?;
        self.clocks_allowed(id, true, false).ok()?;
        Some(image)
    }
    pub(super) fn startup_offsets_match(&self, row: &crate::storage::CustomRestore) -> bool {
        if row.gpu == openme_protocol::GpuPower::Keep {
            return row.tuning.offsets().is_none();
        }
        let target = row.tuning.offsets().unwrap_or_default().map(|v| v * 1000);
        if let Some(o) = self.clocks.get() {
            return self.manages_clocks(o.id, o.last) && khz(o.last) == Some(target);
        }
        target == [0, 0]
            && (self.platform.device_state)().is_some_and(|(id, awake)| {
                awake && self.read_clocks(id).and_then(khz) == Some(target)
            })
    }
    pub(super) fn inspect_clocks(&self, s: &mut Snapshot, startup: bool) {
        // Catalogue matches with zero offsets require an actual zero reading.
        let name = s.custom_targets.matched_name.take();
        // Read only, with an already awake device. Never infer ownership from
        // a preset, a mode name, or a matching instantaneous clock.
        if !self.gpu_power_platform() {
            return;
        }
        let Some((id, true)) = (self.platform.device_state)() else {
            return;
        };
        let Some(image) = self.read_clocks(id) else {
            return;
        };
        let live = values(image);
        let known = can_resume(image)
            && self
                .store
                .clock_matches(&self.platform.device_key, id, live);
        if startup && !known && self.store.has_clock_receipt() {
            self.remember_clocks(id, [0, 0]);
        }
        if live == [0, 0] {
            s.custom_targets.matched_name = name;
            s.startup_clock_warning = false;
            return;
        }
        s.startup_clock_warning = !known || s.mode != 3;
        if known {
            self.clocks.set(Some(Owner {
                id,
                restore_to: stock(image),
                last: image,
                pending: image,
                confirmed: true,
                wake_used: false,
            }));
        }
    }
    fn remember_clocks(&self, id: u64, pair: [i32; 2]) {
        if self.store.record_clock(&self.platform.device_key, id, pair) != Save::Saved {
            eprintln!("频偏恢复记录保存失败");
        }
    }
    fn open_driver(&self, id: u64) -> Result<Box<dyn Device>, Reason> {
        // The host binds the live D0 device to NVML and NVAPI.
        (self.platform.open_clocks)(id, self.platform.trace.clone()).ok_or(Reason::Driver)
    }
    pub(super) fn prepare_clocks(&self, id: u64, offsets: [i32; 2]) -> Option<Plan> {
        if self.clocks.get().is_some() {
            return None;
        }
        let mut trace = Trace::new(false, [offsets[0], offsets[1].checked_mul(2)?]);
        let result = self
            .clocks_allowed(id, false, false)
            .and_then(|_| self.open_driver(id))
            .and_then(|io| Plan::prepare(io, id, offsets, &mut trace))
            .and_then(|plan| {
                if self.clock_sample.take() != Some((id, plan.before.last)) {
                    return Err(Reason::Drift);
                }
                Ok(plan)
            });
        if let Err(reason) = result.as_ref() {
            trace.reason = *reason;
            (self.platform.clock_report)(trace);
        }
        result.ok()
    }
    pub(super) fn commit_clocks(&self, plan: Plan) -> ClockResult {
        let id = plan.before.id;
        let target = values(plan.target);
        let result = plan.commit(
            &self.clocks,
            &|r, up| self.clocks_allowed(id, r, up),
            &*self.platform.clock_report,
        );
        if result == ClockResult::Confirmed {
            self.remember_clocks(id, target);
        }
        result
    }
    pub(super) fn release_clocks(&self, allow_wake: bool) -> Checked<()> {
        let Some(owner) = self.clocks.get() else {
            return Ok(());
        };
        let wake_attempted = wake_pending(
            &self.clocks,
            allow_wake,
            |id| {
                self.clocks_allowed(id, true, false) == Err(Reason::Asleep)
                    && self.power()
                    && (self.platform.tuning_route)() == self.platform.route
                    && (self.platform.ac_online)() == Some(true)
                    && (self.platform.device_state)() == Some((id, false))
            },
            self.platform.wake_clocks,
        );
        let permit = |r, up| self.clocks_allowed(owner.id, r, up);
        let mut session = None;
        let session = &mut session;
        if restore(
            &self.clocks,
            &permit,
            &|mut trace| {
                trace.wake_attempted = wake_attempted;
                (self.platform.clock_report)(trace);
            },
            move || {
                let io = session.insert(self.open_driver(owner.id)?);
                Ok(&**io)
            },
        ) {
            if self.clock_sample.get() == Some((owner.id, owner.last)) {
                self.clock_sample.set(Some((owner.id, owner.restore_to)));
            }
            if values(owner.restore_to) != [0, 0] {
                // Finishing a failed transaction's rollback does not prove stock.
                return Err("频偏恢复未确认");
            }
            self.remember_clocks(owner.id, [0, 0]);
            Ok(())
        } else {
            Err("频偏恢复未确认")
        }
    }
}

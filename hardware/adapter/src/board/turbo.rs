//! Native-only turbo variants. The only mutable register is OEM byte B bit 0.
use super::{ec, mode::Mode, observed, FactoryImage, Physical};
use openme_model::{TurboSubmode as Variant, TurboSubmodeState as State};
use openme_protocol::{
    diagnostics::{MailboxStep, ProbeDetail, TurboProbe, TurboReport},
    Snapshot,
};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

const OEM_B: u16 = 0x0728;
const _: () = assert!(OEM_B == 1832);
const BUDGET: Duration = Duration::from_millis(2400);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Probe,
    Select(Variant),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Unavailable,
    Invalid,
    Timeout,
    Uncertain,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredLimit {
    Sixty,
    Eighty,
    Clear,
}
pub use openme_protocol::diagnostics::MailboxOutcome as StorageResult;

pub trait Bus {
    fn mailbox_step(&self) -> Option<MailboxStep> {
        None
    }
    fn probe_detail(&self) -> Option<ProbeDetail> {
        None
    }
    fn store_limit(&mut self, project: u8, limit: StoredLimit, end: Instant) -> StorageResult;
    fn refresh_topology(&mut self) -> bool;
    fn current(&self) -> bool;
    fn busy(&self) -> bool;
    fn call(&mut self, request: Request, end: Instant) -> Result<u64, Fault>;
}
pub struct Channel {
    bus: Box<dyn Bus>,
    report: Rc<RefCell<Option<TurboReport>>>,
    retry: Option<Instant>,
    blocked: bool,
    drift: bool,
    storage_fault: Option<StorageResult>,
    storage_trace: (Option<MailboxStep>, Option<ProbeDetail>),
}
impl Channel {
    pub fn new(bus: Box<dyn Bus>, report: Rc<RefCell<Option<TurboReport>>>) -> Self {
        Self {
            bus,
            report,
            retry: None,
            blocked: false,
            drift: false,
            storage_fault: None,
            storage_trace: (None, None),
        }
    }
    pub fn busy(&self) -> bool {
        self.bus.busy()
    }
    pub fn supported(&self) -> bool {
        self.report.borrow().is_some_and(|r| {
            r.probe_status == TurboProbe::Returned && r.probe_low_byte == Some(0x55)
        })
    }
    pub fn common_bank(&self) -> bool {
        self.firmware_bank() && !self.supported()
    }
    // A verified zero-table controller delegates restoration to firmware.
    // This permission never authorizes borrowing a live variant's RAM.
    pub fn firmware_bank(&self) -> bool {
        !self.restricted()
            && self.report.borrow().is_none_or(|r| {
                !matches!(r.probe_status, TurboProbe::Timeout)
                    && !matches!(
                        r.probe_detail,
                        Some(ProbeDetail::Deadline | ProbeDetail::TopologyChanged)
                    )
            })
    }
    pub fn isolate(&self, image: &FactoryImage) -> bool {
        image.mode.table_index() == Some(2)
            && (self.restricted()
                || self.report.borrow().is_some_and(|r| {
                    matches!(r.probe_status, TurboProbe::Timeout)
                        || matches!(
                            r.probe_detail,
                            Some(ProbeDetail::Deadline | ProbeDetail::TopologyChanged)
                        )
                        || (r.probe_status == TurboProbe::Returned
                            && r.probe_low_byte == Some(0x55))
                }))
    }
    pub fn probe(&mut self, eligible: bool) {
        if !eligible
            || self.blocked
            || self.supported()
            || self.busy()
            || self.retry.is_some_and(|when| Instant::now() < when)
        {
            return;
        }
        if !self.bus.refresh_topology() {
            return;
        }
        let end = Instant::now() + BUDGET;
        let result = self.bus.call(Request::Probe, end);
        let (probe_status, probe_low_byte) = match result {
            Ok(v) if self.bus.current() && Instant::now() < end => {
                (TurboProbe::Returned, Some(v as u8))
            }
            Err(Fault::Timeout) => (TurboProbe::Timeout, None),
            Err(Fault::Unavailable) => (TurboProbe::Unavailable, None),
            _ => (TurboProbe::Invalid, None),
        };
        let probe_detail = match (probe_status, result) {
            (TurboProbe::Returned, _) => self
                .bus
                .probe_detail()
                .filter(|d| *d == ProbeDetail::UniqueInstance),
            (TurboProbe::Timeout, _) => Some(ProbeDetail::Deadline),
            (_, Ok(_)) if Instant::now() >= end => Some(ProbeDetail::Deadline),
            (_, Ok(_)) => Some(ProbeDetail::TopologyChanged),
            _ => self.bus.probe_detail(),
        };
        self.retry =
            (probe_low_byte != Some(0x55)).then(|| Instant::now() + Duration::from_secs(5));
        self.report.replace(Some(TurboReport {
            probe_status,
            probe_detail,
            probe_low_byte,
            ec_1832: None,
            active: None,
            variant_changed: self.drift && probe_low_byte == Some(0x55),
        }));
    }
    pub(super) fn reset(&mut self) {
        self.report.replace(None);
        self.retry = None;
        self.blocked = self.busy();
        self.drift = false;
    }
    pub(super) fn restricted(&self) -> bool {
        self.drift || self.selection_blocked()
    }
    pub(super) fn selection_blocked(&self) -> bool {
        self.blocked || self.busy()
    }
}
fn variant(byte: u8) -> Variant {
    if byte & 1 == 1 {
        Variant::Silent
    } else {
        Variant::High
    }
}
fn merge(current: u8, expected: Variant, target: Variant) -> u8 {
    if variant(current) == expected {
        (current & !1) | u8::from(target == Variant::Silent)
    } else {
        current
    }
}
impl Physical {
    pub(super) fn probe_turbo(&mut self) {
        let eligible = self.native_switch()
            && self.platform.refresh_factory.is_some()
            && self.platform.charge_nvram.is_some_and(|n| {
                super::family::accepts_presets(&self.platform.identity, self.platform.control, n)
            });
        self.platform.turbo.probe(eligible);
        if !self.native_switch() {
            self.platform.turbo.reset();
        }
    }
    fn turbo_identity(&self) -> bool {
        self.native_switch() && self.platform.turbo.bus.current() && self.platform.turbo.supported()
    }
    /// Collapse unrelated OEM bits. An unavailable read cannot bind a variant.
    pub(super) fn tuning_variant(&self) -> Option<Option<Variant>> {
        if !self.platform.turbo.supported() {
            return Some(None);
        }
        if self.platform.turbo.restricted() || !self.turbo_identity() {
            return None;
        }
        let [byte] = observed([OEM_B])?;
        (byte != 255).then_some(Some(variant(byte)))
    }
    fn turbo_sample(&self, previous: Option<super::ModeEvidence>) -> Option<(u8, FactoryImage)> {
        if !self.turbo_identity() {
            return None;
        }
        let [before] = observed([OEM_B])?;
        let image = (self.platform.capture)(&self.platform, previous)?;
        let [after] = observed([OEM_B])?;
        (before == after && image.mode.classify(true) == Mode::Factory(2) && self.turbo_identity())
            .then_some((after, image))
    }
    fn turbo_write_gate(&self) -> bool {
        self.platform.native_modes
            && !self.platform.turbo.selection_blocked()
            && self.turbo_identity()
            && self.turbo_supply()
            && (self.platform.current_mode)().is_some_and(|m| m.classify(true) == Mode::Factory(2))
    }
    fn change_turbo_bit(&self, expected: Variant, target: Variant) -> bool {
        if !self.turbo_write_gate() {
            return false;
        }
        let mut matched = false;
        let result = ec::wmi_modify_ec_checked(OEM_B, |current| {
            matched = variant(current) == expected;
            merge(current, expected, target)
        });
        matched
            && result.is_some_and(|v| variant(v) == target)
            && observed([OEM_B]).is_some_and(|[v]| variant(v) == target)
    }
    fn turbo_supply(&self) -> bool {
        let Some(ac) = (self.platform.ac_online)() else {
            return false;
        };
        let Some([power]) = observed([0x07cc]) else {
            return false;
        };
        super::quick::supply_ok(2, self.battery_performance, Some(ac), Some(power))
    }
    pub(super) fn read_turbo(&self, s: &mut Snapshot) {
        s.turbo_submode = State::default();
        let channel = &self.platform.turbo;
        if s.profile == 2
            || s.declarative
            || s.released()
            || !channel.supported()
            || channel.selection_blocked()
            || !self.turbo_identity()
            || s.mode_pending
        {
            return;
        }
        let saved = self
            .store
            .turbo_preference(&self.platform.device_key, self.platform.control);
        let byte = (s.mode == 2 && !s.mode_pending)
            .then(|| self.turbo_sample(None))
            .flatten()
            .map(|(v, _)| v);
        s.turbo_submode = channel.read_state(saved, byte);
        if let Some(r) = channel.report.borrow_mut().as_mut() {
            r.ec_1832 = byte;
        }
    }
    fn transact_turbo(&mut self, target: Variant) -> Option<u8> {
        let end = Instant::now() + BUDGET;
        if !self.turbo_write_gate() {
            return None;
        }
        let (old, before) = self.turbo_sample(None)?;
        let previous = variant(old);
        if Instant::now() >= end {
            return None;
        }
        if !self.change_turbo_bit(previous, target) {
            self.platform.turbo.blocked = true;
            return None;
        }
        if !self.turbo_write_gate() || Instant::now() >= end {
            if previous != target && !self.change_turbo_bit(target, previous) {
                self.platform.turbo.blocked = true;
            }
            return None;
        }
        match self.platform.turbo.bus.call(Request::Select(target), end) {
            Err(Fault::Unavailable | Fault::Invalid) => {
                // Only failures known to precede provider invocation are reversible.
                if previous != target && !self.change_turbo_bit(target, previous) {
                    self.platform.turbo.blocked = true;
                }
                return None;
            }
            Ok(_) if Instant::now() < end => (),
            _ => {
                self.platform.turbo.blocked = true;
                return None;
            }
        }
        let after = self.turbo_sample(Some(before.mode));
        let Some((byte, image)) = after else {
            self.platform.turbo.blocked = true;
            return None;
        };
        let changed = different_tables(&before, &image);
        if let Some(r) = self.platform.turbo.report.borrow_mut().as_mut() {
            r.ec_1832 = Some(byte);
            r.variant_changed |= changed;
        }
        if changed {
            self.platform.turbo.drift = true;
            if let Some(report) = self.platform.diagnostic.borrow_mut().as_mut() {
                report.mark_cached();
            }
        }
        if !image.mode.follows(before.mode)
            || variant(byte) != target
            || !self.turbo_identity()
            || !self.turbo_supply()
            || Instant::now() >= end
        {
            self.platform.turbo.blocked = true;
            return None;
        }
        Some(byte)
    }
    pub(super) fn settle_turbo(
        &mut self,
        s: &mut Snapshot,
        target: Option<Variant>,
        manual: bool,
    ) -> Option<&'static str> {
        let Some(target) = target else {
            // A mode readback cannot import preferences or grant/revoke a channel.
            // Re-read the firmware choice without issuing a default command.
            let byte = (!self.platform.turbo.selection_blocked() && !s.turbo_submode.pending)
                .then(|| self.turbo_sample(None))
                .flatten()
                .map(|(byte, _)| byte);
            s.turbo_submode.active = byte.map(variant);
            if let Some(r) = self.platform.turbo.report.borrow_mut().as_mut() {
                r.ec_1832 = byte;
            }
            return None;
        };
        s.turbo_submode.active = None;
        if let Some(r) = self.platform.turbo.report.borrow_mut().as_mut() {
            r.ec_1832 = None;
        }
        let confirmed = self.transact_turbo(target).is_some();
        s.turbo_submode.variant_changed |= self.platform.turbo.drift;
        if !confirmed {
            s.turbo_submode.pending = true;
            return Some("狂暴子模式未确认，请重新读取并接管");
        }
        s.turbo_submode.active = Some(target);
        s.turbo_submode.pending = false;
        if manual {
            if !self.store.save_turbo_preference(
                &self.platform.device_key,
                self.platform.control,
                target,
            ) {
                return Some("子模式已生效，但偏好未保存");
            }
            s.turbo_submode.saved = Some(target);
        }
        self.platform
            .turbo
            .drift
            .then_some("狂暴子模式已确认，原厂表不同，调校已暂停")
    }
}
impl Channel {
    // A late write can outlive the receiver. Keep this fence for the entire
    // native lease, independent of topology probes, wake and turbo reset.
    pub(super) fn storage_fault(&self) -> Option<StorageResult> {
        self.storage_fault
    }
    pub(super) fn mailbox_trace(&self) -> (Option<MailboxStep>, Option<ProbeDetail>) {
        self.storage_trace
    }
    pub(super) fn store_limit(&mut self, project: u8, limit: StoredLimit) -> StorageResult {
        if let Some(fault) = self.storage_fault {
            self.storage_trace = (Some(MailboxStep::Blocked), None);
            return fault;
        }
        if self.busy() {
            self.storage_trace = (Some(MailboxStep::Blocked), Some(ProbeDetail::Worker));
            return StorageResult::Uncertain;
        }
        let end = Instant::now() + BUDGET;
        let result = self.bus.store_limit(project, limit, end);
        // Turbo probes share the worker and replace its diagnostic fields.
        self.storage_trace = (self.bus.mailbox_step(), self.bus.probe_detail());
        let result = if Instant::now() >= end || self.busy() {
            self.storage_trace.1 = Some(ProbeDetail::Deadline);
            StorageResult::Uncertain
        } else {
            result
        };
        if matches!(
            result,
            StorageResult::Uncertain | StorageResult::IdentityConflict | StorageResult::Mismatch
        ) {
            self.storage_fault = Some(result);
        }
        result
    }
    pub(super) fn resume(&mut self) {
        // Revalidate the provider, never clear a table restriction or an
        // uncertain in-flight transaction on a mere Windows power edge.
        self.report.replace(None);
        self.retry = None;
    }
    fn read_state(&self, saved: Option<Variant>, byte: Option<u8>) -> State {
        if self.selection_blocked() || !self.supported() {
            return State::default();
        }
        State {
            supported: true,
            variant_changed: self.drift,
            saved,
            active: byte.map(variant),
            pending: false,
        }
    }
}
fn different_tables(before: &FactoryImage, after: &FactoryImage) -> bool {
    before.table != after.table || before.limits != after.limits
}
#[test]
fn bit_zero_only_even_on_conditional_rollback() {
    use Variant::*;
    for b in 0..=255 {
        for to in [High, Silent] {
            let new = merge(b, variant(b), to);
            assert_eq!(new & !1, b & !1);
            assert_eq!(variant(new), to);
            let changed = new ^ 0xfe;
            assert_eq!(merge(changed, to, variant(b)), b ^ 0xfe);
            assert_eq!(merge(new ^ 1, to, variant(b)), new ^ 1);
        }
    }
}

#[cfg(test)]
mod channel_tests {
    use super::*;
    use std::cell::Cell;

    struct Fake {
        calls: Rc<Cell<u32>>,
        pending: Rc<Cell<bool>>,
        result: Result<u64, Fault>,
    }
    impl Bus for Fake {
        fn probe_detail(&self) -> Option<ProbeDetail> {
            Some(ProbeDetail::Signature)
        }
        fn store_limit(&mut self, _: u8, _: StoredLimit, _: Instant) -> StorageResult {
            self.calls.set(self.calls.get() + 1);
            StorageResult::Uncertain
        }
        fn refresh_topology(&mut self) -> bool {
            true
        }
        fn current(&self) -> bool {
            true
        }
        fn busy(&self) -> bool {
            self.pending.get()
        }
        fn call(&mut self, op: Request, _: Instant) -> Result<u64, Fault> {
            assert_eq!(op, Request::Probe);
            self.calls.set(self.calls.get() + 1);
            self.result
        }
    }
    fn store(ch: &mut Channel, limit: StoredLimit) -> StorageResult {
        ch.store_limit(26, limit)
    }
    #[test]
    fn late_storage_write_fences_followups_across_resume_and_reset() {
        let calls = Rc::new(Cell::new(0));
        let mut ch = Channel::new(
            Box::new(Fake {
                calls: calls.clone(),
                pending: Default::default(),
                result: Ok(0),
            }),
            Default::default(),
        );
        assert!(!ch.supported());
        assert_eq!(
            store(&mut ch, StoredLimit::Eighty),
            StorageResult::Uncertain
        );
        ch.resume();
        ch.reset();
        assert_eq!(store(&mut ch, StoredLimit::Clear), StorageResult::Uncertain);
        assert_eq!(calls.get(), 1);
    }
    struct TraceBus {
        writes: Rc<Cell<u32>>,
        busy: bool,
        late: bool,
        step: Option<MailboxStep>,
    }
    impl Bus for TraceBus {
        fn mailbox_step(&self) -> Option<MailboxStep> {
            self.step
        }
        fn probe_detail(&self) -> Option<ProbeDetail> {
            Some(if self.step.is_some() {
                ProbeDetail::ReturnValue
            } else {
                ProbeDetail::UniqueInstance
            })
        }
        fn store_limit(&mut self, _: u8, _: StoredLimit, _: Instant) -> StorageResult {
            self.writes.set(self.writes.get() + 1);
            self.step = Some(MailboxStep::ReadLimit);
            self.busy = self.late;
            StorageResult::Mismatch
        }
        fn refresh_topology(&mut self) -> bool {
            true
        }
        fn current(&self) -> bool {
            true
        }
        fn busy(&self) -> bool {
            self.busy
        }
        fn call(&mut self, op: Request, _: Instant) -> Result<u64, Fault> {
            assert_eq!(op, Request::Probe);
            self.step = None;
            Ok(0x55)
        }
    }
    fn traced(busy: bool, late: bool) -> (Channel, Rc<Cell<u32>>) {
        let writes = Rc::new(Cell::new(0));
        let bus = TraceBus {
            writes: writes.clone(),
            busy,
            late,
            step: None,
        };
        (Channel::new(Box::new(bus), Default::default()), writes)
    }
    #[test]
    fn r34_storage_trace_isolated_across_probe_and_latched_retry() {
        for probe in [false, true] {
            let (mut ch, writes) = traced(false, false);
            assert_eq!(store(&mut ch, StoredLimit::Eighty), StorageResult::Mismatch);
            let trace = (Some(MailboxStep::ReadLimit), Some(ProbeDetail::ReturnValue));
            assert_eq!(ch.mailbox_trace(), trace);
            if probe {
                ch.probe(true);
                assert_eq!(
                    ch.report.borrow().unwrap().probe_detail,
                    Some(ProbeDetail::UniqueInstance)
                );
            }
            assert_eq!(store(&mut ch, StoredLimit::Sixty), StorageResult::Mismatch);
            assert_eq!(ch.mailbox_trace(), (Some(MailboxStep::Blocked), None));
            assert_eq!(writes.get(), 1);
        }
    }
    #[test]
    fn r34_storage_trace_survives_shared_worker_probe() {
        let (mut ch, _) = traced(false, false);
        assert_eq!(store(&mut ch, StoredLimit::Eighty), StorageResult::Mismatch);
        ch.probe(true);
        assert!(ch.supported());
        assert_eq!(
            ch.mailbox_trace(),
            (Some(MailboxStep::ReadLimit), Some(ProbeDetail::ReturnValue))
        );
    }
    #[test]
    fn r34_storage_trace_distinguishes_busy_from_late_write() {
        let (mut ch, writes) = traced(true, false);
        assert_eq!(store(&mut ch, StoredLimit::Sixty), StorageResult::Uncertain);
        assert_eq!(writes.get(), 0);
        assert_eq!(ch.storage_fault(), None);
        assert_eq!(
            ch.mailbox_trace(),
            (Some(MailboxStep::Blocked), Some(ProbeDetail::Worker))
        );
        let (mut ch, writes) = traced(false, true);
        assert_eq!(store(&mut ch, StoredLimit::Sixty), StorageResult::Uncertain);
        assert_eq!(ch.storage_fault(), Some(StorageResult::Uncertain));
        assert_eq!(
            ch.mailbox_trace(),
            (Some(MailboxStep::ReadLimit), Some(ProbeDetail::Deadline))
        );
        assert_eq!(store(&mut ch, StoredLimit::Clear), StorageResult::Uncertain);
        assert_eq!(ch.mailbox_trace(), (Some(MailboxStep::Blocked), None));
        assert_eq!(writes.get(), 1);
    }
    #[test]
    fn r28_table_variation_is_not_a_lost_mode_or_a_write_grant() {
        let image = FactoryImage {
            mode: super::super::ModeEvidence([1, 16, 16, 0x81, 0, 0, 64, 0, 0, 0, 0]),
            limits: [20; 9],
            table: [30; 96],
        };
        assert_eq!(image.mode.table_index(), Some(2));
        let mut after = image;
        assert!(!different_tables(&image, &after));
        after.table[95] += 1;
        assert!(different_tables(&image, &after));
        after = image;
        after.limits[8] += 1;
        assert!(different_tables(&image, &after));
        for (result, isolated) in [
            (Err(Fault::Unavailable), false),
            (Ok(0), false),
            (Err(Fault::Timeout), true),
            (Err(Fault::Invalid), false),
            (Ok(0x55), true),
        ] {
            let mut ch = Channel::new(
                Box::new(Fake {
                    result,
                    calls: Default::default(),
                    pending: Default::default(),
                }),
                Default::default(),
            );
            ch.probe(true);
            assert_eq!(ch.isolate(&image), isolated);
            assert_eq!(ch.common_bank(), !isolated);
            assert_eq!(ch.firmware_bank(), result != Err(Fault::Timeout));
            ch.drift = true;
            assert!(!ch.firmware_bank());
            assert!(ch.restricted() && !ch.selection_blocked());
            ch.resume();
            ch.probe(true);
            assert_eq!(ch.report.borrow().unwrap().variant_changed, ch.supported());
            if ch.supported() {
                let state = ch.read_state(Some(Variant::High), Some(0x81));
                assert!(state.supported && state.variant_changed && ch.restricted());
                assert_eq!(state.active, Some(Variant::Silent));
                assert_eq!(state.saved, Some(Variant::High));
                assert!(!ch.selection_blocked());
            }
        }
    }
    #[test]
    fn r28_probe_is_generation_scoped_and_cools_down_without_polling() {
        for (result, status, supported) in [
            (Ok(0xff00_0000_0000_0055), TurboProbe::Returned, true),
            (Ok(0x5500), TurboProbe::Returned, false),
            (Err(Fault::Invalid), TurboProbe::Invalid, false),
            (Err(Fault::Timeout), TurboProbe::Timeout, false),
            (Err(Fault::Unavailable), TurboProbe::Unavailable, false),
        ] {
            let calls = Rc::new(Cell::new(0));
            let pending = Rc::new(Cell::new(false));
            let report = Rc::new(RefCell::new(None));
            let mut ch = Channel::new(
                Box::new(Fake {
                    result,
                    calls: calls.clone(),
                    pending: pending.clone(),
                }),
                report.clone(),
            );
            ch.probe(false);
            pending.set(true);
            ch.probe(true);
            assert_eq!(calls.get(), 0);
            pending.set(false);
            ch.probe(true);
            ch.probe(true);
            assert_eq!(calls.get(), 1);
            assert_eq!(ch.supported(), supported);
            let image = FactoryImage {
                mode: super::super::ModeEvidence([129, 16, 16, 131, 0, 0, 64, 0, 0, 0, 40]),
                table: [0; 96],
                limits: [0; 9],
            };
            assert_eq!(
                ch.isolate(&image),
                supported || status == TurboProbe::Timeout
            );
            assert_eq!(
                ch.common_bank(),
                !supported && status != TurboProbe::Timeout
            );
            ch.drift = true;
            assert!(!ch.common_bank() && ch.isolate(&image));
            ch.drift = false;
            let sample = report.borrow().unwrap();
            assert_eq!(sample.probe_status, status);
            assert_eq!(
                sample.probe_detail,
                match status {
                    TurboProbe::Returned => None,
                    TurboProbe::Timeout => Some(ProbeDetail::Deadline),
                    _ => Some(ProbeDetail::Signature),
                }
            );
            assert!(sample.valid(None, false) && sample.active.is_none());
            ch.retry = Some(Instant::now());
            ch.probe(true);
            assert_eq!(calls.get(), if supported { 1 } else { 2 });
            pending.set(true);
            ch.reset();
            pending.set(false);
            ch.probe(true);
            assert!(ch.restricted() && report.borrow().is_none());
            ch.reset();
            ch.probe(true);
            assert_eq!(calls.get(), if supported { 2 } else { 3 });
        }
    }
}

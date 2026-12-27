use super::*;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone)]
struct Fake(Rc<RefCell<Data>>);
struct Data {
    image: Image,
    writes: Vec<(usize, i32)>,
    fault: &'static str,
}
impl Fake {
    fn new(fault: &'static str) -> Self {
        let image = [-8, 13].map(|value| Domain {
            value,
            min: -2000,
            max: 2000,
            editable: true,
        });
        Self(Rc::new(RefCell::new(Data {
            image,
            writes: vec![],
            fault,
        })))
    }
    fn plan(&self, pair: [i32; 2]) -> Option<Plan> {
        Plan::prepare(
            Box::new(self.clone()),
            7,
            pair,
            &mut Trace::new(false, pair),
        )
        .ok()
    }
}
impl Device for Fake {
    fn read(&self, observed: &mut Reading) -> Option<Image> {
        let data = self.0.borrow();
        if data.fault == "lost" && !data.writes.is_empty() {
            return None;
        }
        observed.nvml_mhz = Some(values(data.image));
        observed.nvapi_khz = Some([data.image[0].value * 1000, data.image[1].value * 500]);
        Some(data.image)
    }
    fn set(&self, i: usize, value: i32) -> bool {
        let mut data = self.0.borrow_mut();
        data.writes.push((i, value));
        match (data.fault, data.writes.len()) {
            ("denied", 1) | ("second", 2) | ("rollback", 2..=3) => return false,
            ("ignored", 2) => return true,
            ("external", 2) => data.image[0].value = 99,
            _ => (),
        }
        data.image[i].value = value;
        !(data.fault == "changed-on-error" && data.writes.len() == 2)
    }
}
fn allow(_: bool, _: bool) -> Result<(), Reason> {
    Ok(())
}

#[test]
fn q46_residual_offsets_are_not_the_factory_baseline() {
    for pair in [[10, 0], [10, 100], [0, 0], [0, 85], [19, 85]] {
        let f = Fake::new("");
        let slot = Cell::new(None);
        f.0.borrow_mut().image[0].value = 10;
        f.0.borrow_mut().image[1].value = 200;
        let native = [pair[0], pair[1] * 2];
        assert_eq!(
            f.plan(pair).unwrap().commit(&slot, &allow, &|_| {}),
            ClockResult::Confirmed
        );
        assert_eq!(values(f.0.borrow().image), native);
        assert_eq!(slot.get().is_some(), pair != [0, 0]);
        assert!(restore(&slot, &allow, &|_| {}, || Ok(&f)));
        assert_eq!(values(f.0.borrow().image), [0, 0]);
        assert!(slot.get().is_none());
    }
}

#[test]
fn native_units_and_fixed_exit_baseline() {
    let f = Fake::new("");
    let slot = Cell::new(None);
    assert_eq!(
        f.plan([1, 5]).unwrap().commit(&slot, &allow, &|_| {}),
        ClockResult::Confirmed
    );
    assert!(restore(&slot, &allow, &|_| {}, || Ok(&f)));
    assert!(restore(&slot, &allow, &|_| {}, || Ok(&f)));
    assert_eq!(f.0.borrow().writes, [(0, 1), (1, 10), (1, 0), (0, 0)]);
    assert!(slot.get().is_none());
}

#[test]
fn matching_nonzero_needs_release_and_unwritable_changes_are_blocked() {
    let f = Fake::new("");
    f.0.borrow_mut().image[0].editable = false;
    let slot = Cell::new(None);
    assert!(f.plan([1, 5]).is_none());
    assert!(f.plan([0, 5]).is_none());
    f.0.borrow_mut().image[0].value = 0;
    assert!(f.plan([0, 3]).is_none());
    assert!(f.plan([0, 1005]).is_none());
    assert_eq!(
        f.plan([0, 5]).unwrap().commit(&slot, &allow, &|_| {}),
        ClockResult::Confirmed
    );
    assert!(restore(&slot, &allow, &|_| {}, || Ok(&f)));
    assert_eq!(f.0.borrow().writes, [(1, 10), (1, 0)]);
    f.0.borrow_mut().image[1].value = 10;
    assert_eq!(
        f.plan([0, 5]).unwrap().commit(&slot, &allow, &|_| {}),
        ClockResult::Confirmed
    );
    assert!(slot.get().is_some());
    assert_eq!(f.0.borrow().writes.len(), 2);
    assert!(restore(&slot, &allow, &|_| {}, || Ok(&f)));
    assert_eq!(values(f.0.borrow().image), [0, 0]);
}

#[test]
fn failed_calls_may_have_taken_effect_and_must_be_read_back() {
    for fault in ["denied", "second", "ignored", "changed-on-error"] {
        let f = Fake::new(fault);
        let before = f.read(&mut Reading::default());
        let slot = Cell::new(None);
        assert_eq!(
            f.plan([1, 5]).unwrap().commit(&slot, &allow, &|_| {}),
            ClockResult::Restored
        );
        assert_eq!(f.read(&mut Reading::default()), before);
        assert!(slot.get().is_none());
        assert_eq!(
            f.0.borrow().writes.len(),
            match fault {
                "denied" => 1,
                "changed-on-error" => 4,
                _ => 3,
            }
        );
    }
}

#[test]
fn missing_cross_read_drift_and_failed_restore_are_not_success() {
    for fault in ["lost", "external", "rollback"] {
        let f = Fake::new(fault);
        let slot = Cell::new(None);
        assert_eq!(
            f.plan([1, 5]).unwrap().commit(&slot, &allow, &|_| {}),
            ClockResult::Unconfirmed
        );
        assert!(!slot.get().unwrap().confirmed);
        assert_eq!(
            f.0.borrow().writes.len(),
            match fault {
                "lost" => 1,
                "external" => 2,
                _ => 3,
            }
        );
    }
}

#[test]
fn never_raise_on_dc_or_overwrite_a_foreign_change() {
    let f = Fake::new("");
    let slot = Cell::new(None);
    assert_eq!(
        f.plan([1, 5]).unwrap().commit(&slot, &allow, &|_| {}),
        ClockResult::Confirmed
    );
    assert!(restore(
        &slot,
        &|_, raising| if raising { Err(Reason::Supply) } else { Ok(()) },
        &|_| {},
        || Ok(&f)
    ));
    assert_eq!(values(f.0.borrow().image), [0, 0]);
    assert_eq!(
        f.plan([1, 5]).unwrap().commit(&slot, &allow, &|_| {}),
        ClockResult::Confirmed
    );
    f.0.borrow_mut().image[1].value = 500;
    assert!(!restore(&slot, &allow, &|_| {}, || Ok(&f)));
    assert_eq!(f.0.borrow().writes.len(), 6);
    let other = Fake::new("");
    let plan = other.plan([1, 5]).unwrap();
    other.0.borrow_mut().image[1].value = 0;
    let slot = Cell::new(None);
    assert_eq!(
        plan.commit(&slot, &allow, &|_| {}),
        ClockResult::Unconfirmed
    );
    assert!(other.0.borrow().writes.is_empty());
}

#[test]
fn driver_already_at_stock_is_not_a_failed_exit() {
    let f = Fake::new("");
    let slot = Cell::new(None);
    let reports = RefCell::new(Vec::new());
    let log = |t| reports.borrow_mut().push(t);
    let original = stock(f.0.borrow().image);
    assert_eq!(
        f.plan([20, 100]).unwrap().commit(&slot, &allow, &log),
        ClockResult::Confirmed
    );
    f.0.borrow_mut().image = original;
    assert!(restore(&slot, &allow, &log, || Ok(&f)));
    assert!(slot.get().is_none());
    assert_eq!(f.0.borrow().writes, [(0, 20), (1, 200)]);
    let rows = reports.borrow();
    assert_eq!(rows[0].before_mhz, Some([-8, 13]));
    assert_eq!(rows[0].target_mhz, [20, 200]);
    assert_eq!(rows[0].observed.nvml_mhz, Some([20, 200]));
    assert_eq!(rows[0].observed.nvapi_khz, Some([20000, 100000]));
    assert_eq!(rows[1].reason, Reason::AlreadyOriginal);
    assert_eq!(rows[1].attempted, [false, false]);
    assert_eq!(rows[1].observed.nvml_mhz, Some([0, 0]));
}

#[test]
fn wake_only_once_for_confirmed_unrestored_changes() {
    let f = Fake::new("");
    let slot = Cell::new(None);
    let calls = Cell::new(0);
    let wake = || calls.set(calls.get() + 1);
    let eligible = |id| id == 7;
    assert!(!wake_pending(&slot, true, eligible, wake));
    let plan = f.plan([20, 100]).unwrap();
    let mut uncertain = plan.before;
    uncertain.pending = plan.target;
    slot.set(Some(uncertain));
    assert!(!wake_pending(&slot, true, eligible, wake));
    slot.set(None);
    assert_eq!(plan.commit(&slot, &allow, &|_| {}), ClockResult::Confirmed);
    assert!(!wake_pending(
        &slot,
        false,
        |_| panic!("background probe"),
        wake
    ));
    assert!(!wake_pending(&slot, true, |_| false, wake));
    assert!(wake_pending(&slot, true, eligible, wake));
    assert!(!restore(
        &slot,
        &|_, _| Err(Reason::Asleep),
        &|_| {},
        || panic!("still asleep")
    ));
    assert!(!wake_pending(&slot, true, eligible, wake));
    assert_eq!(calls.get(), 1);
    assert!(restore(&slot, &allow, &|_| {}, || Ok(&f)));
    assert_eq!(values(f.0.borrow().image), [0, 0]);
    assert!(!wake_pending(&slot, true, eligible, wake));
}

#[test]
fn sleep_denial_preserves_preimage_and_never_opens_driver() {
    let f = Fake::new("");
    let slot = Cell::new(None);
    let reports = RefCell::new(Vec::new());
    let log = |t| reports.borrow_mut().push(t);
    assert_eq!(
        f.plan([20, 100]).unwrap().commit(&slot, &allow, &log),
        ClockResult::Confirmed
    );
    assert!(!restore(
        &slot,
        &|_, _| Err(Reason::Asleep),
        &log,
        || panic!("D3 probe")
    ));
    assert!(slot.get().unwrap().confirmed);
    assert_eq!(reports.borrow()[1].reason, Reason::Asleep);
    assert_eq!(reports.borrow()[1].observed.nvml_mhz, None);
    f.0.borrow_mut().image[1].value = 13;
    assert!(!restore(&slot, &allow, &log, || Ok(&f)));
    assert_eq!(reports.borrow()[2].reason, Reason::Drift);
    assert_eq!(f.0.borrow().writes.len(), 2);
}

#[test]
fn compensation_has_its_own_values_and_attempt_mask() {
    let f = Fake::new("second");
    let slot = Cell::new(None);
    let reports = RefCell::new(Vec::new());
    let log = |t| reports.borrow_mut().push(t);
    assert_eq!(
        f.plan([1, 5]).unwrap().commit(&slot, &allow, &log),
        ClockResult::Restored
    );
    let rows = reports.borrow();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].reason, Reason::Write);
    assert_eq!(rows[0].observed.nvml_mhz, Some([1, 13]));
    assert_eq!(rows[1].before_mhz, Some([1, 13]));
    assert_eq!(rows[1].attempted, [true, false]);
    assert_eq!(rows[1].observed.nvml_mhz, Some([-8, 13]));
    assert_eq!(rows[1].reason, Reason::Confirmed);
}

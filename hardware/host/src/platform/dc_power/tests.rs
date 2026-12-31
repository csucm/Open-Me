use super::*;
use std::{cell::RefCell, rc::Rc};
const INITIAL: [u32; 5] = [85, 1, 80, 80, 2];
const ECO: u128 = 0x961cc777_2547_4f9d_8174_7d86181b8a7a;

struct State {
    plan: u128,
    present: bool,
    values: [u32; 5],
    mode: Option<u128>,
    missing: Option<usize>,
    backup: Option<Backup>,
    creates: usize,
    refresh: usize,
    writes: Vec<usize>,
    fail: Option<usize>,
    fail_create: bool,
    fail_restore: bool,
    corrupt: bool,
    ignore_write: Option<usize>,
    wrong_effective: bool,
}
#[derive(Clone)]
struct Fake(Rc<RefCell<State>>);
impl Fake {
    fn new() -> Self {
        Self(Rc::new(RefCell::new(State {
            plan: 7,
            present: true,
            values: INITIAL,
            mode: Some(ECO),
            missing: None,
            backup: None,
            creates: 0,
            refresh: 0,
            writes: vec![],
            fail: None,
            fail_create: false,
            fail_restore: false,
            corrupt: false,
            ignore_write: None,
            wrong_effective: false,
        })))
    }
    fn begin(&self, on: bool) -> io::Result<DcChange> {
        transact(self.clone(), self.clone(), on)
    }
    fn commit(&self, on: bool) {
        self.begin(on).unwrap().commit()
    }
    fn baseline(&self) {
        let s = self.0.borrow();
        assert_eq!(s.values, INITIAL);
        assert_eq!(s.mode, Some(ECO));
        assert_eq!(s.backup, None);
    }
}
impl Journal for Fake {
    fn load(&mut self) -> io::Result<Option<Backup>> {
        let s = self.0.borrow();
        check(!s.corrupt)?;
        Ok(s.backup)
    }
    fn create(&mut self, b: Backup) -> io::Result<()> {
        let mut s = self.0.borrow_mut();
        assert!(s.backup.is_none());
        check(!s.fail_create)?;
        s.creates += 1;
        s.backup = Some(b);
        Ok(())
    }
    fn remove(&mut self) -> io::Result<()> {
        self.0.borrow_mut().backup.take().unwrap();
        Ok(())
    }
}
impl Policy for Fake {
    fn active(&self) -> io::Result<u128> {
        Ok(self.0.borrow().plan)
    }
    fn exists(&self, plan: u128) -> io::Result<bool> {
        assert_eq!(plan, 7);
        Ok(self.0.borrow().present)
    }
    fn read(&self, plan: u128, i: usize) -> io::Result<u32> {
        let s = self.0.borrow();
        assert!(plan == 7 && s.present);
        check(s.missing != Some(i))?;
        Ok(s.values[i])
    }
    fn write(&self, plan: u128, i: usize, value: u32) -> io::Result<()> {
        let mut s = self.0.borrow_mut();
        assert!(plan == 7 && s.present && s.backup.is_some());
        s.writes.push(i);
        if s.fail_restore && value == INITIAL[i] {
            return Err(invalid());
        }
        if s.ignore_write != Some(i) {
            s.values[i] = value;
        }
        if s.fail == Some(i) {
            s.fail = None;
            return Err(invalid());
        }
        Ok(())
    }
    fn refresh_if_active(&self, plan: u128) -> io::Result<()> {
        let mut s = self.0.borrow_mut();
        if s.plan == plan {
            s.refresh += 1;
        }
        if s.fail == Some(5) {
            s.fail = None;
            return Err(invalid());
        }
        Ok(())
    }
    fn mode(&self) -> io::Result<Option<u128>> {
        Ok(self.0.borrow().mode)
    }
    fn effective_dc(&self) -> io::Result<()> {
        check(!self.0.borrow().wrong_effective)
    }
    fn set_mode(&self, v: u128) -> io::Result<()> {
        let mut s = self.0.borrow_mut();
        assert!(s.mode.is_some() && s.backup.is_some());
        s.writes.push(6);
        s.mode = Some(v);
        if s.fail == Some(6) {
            s.fail = None;
            return Err(invalid());
        }
        Ok(())
    }
}

#[test]
fn old_install_startup_reapply_and_orphan_recovery() {
    let f = Fake::new();
    f.commit(false);
    f.baseline();
    f.commit(true);
    let original = f.0.borrow().backup.unwrap();
    assert_eq!(original.indices, INITIAL.map(Some));
    assert_eq!(original.mode, Some(ECO.to_be_bytes()));
    assert_eq!(f.0.borrow().values, TARGET);
    assert_eq!(f.0.borrow().mode, Some(BEST));
    f.0.borrow_mut().values[3] = 77;
    f.0.borrow_mut().mode = Some(0);
    f.commit(true);
    assert_eq!(f.0.borrow().backup, Some(original));
    assert_eq!(f.0.borrow().creates, 1);
    assert_eq!(f.0.borrow().values, TARGET);
    assert_eq!(f.0.borrow().mode, Some(BEST));
    f.commit(false);
    f.baseline();
}
#[test]
fn no_writes_before_durable_backup_or_with_bad_inputs() {
    for case in 0..5 {
        let f = Fake::new();
        match case {
            0 => f.0.borrow_mut().fail_create = true,
            1 => f.0.borrow_mut().corrupt = true,
            2 => f.0.borrow_mut().missing = Some(0),
            3 => f.0.borrow_mut().missing = Some(1),
            _ => f.0.borrow_mut().values[0] = 101,
        }
        assert!(f.begin(true).is_err());
        assert!(f.0.borrow().writes.is_empty());
        assert_eq!(f.0.borrow().refresh, 0);
    }
}
#[test]
fn compensation_reverses_even_failed_writes_and_keeps_uncertain_backup() {
    for i in 0..=6 {
        let f = Fake::new();
        f.0.borrow_mut().fail = Some(i);
        assert!(f.begin(true).is_err());
        f.baseline();
        if i == 2 {
            assert_eq!(f.0.borrow().writes, [0, 1, 2, 2, 1, 0]);
        }
    }
    let f = Fake::new();
    f.0.borrow_mut().fail = Some(2);
    f.0.borrow_mut().fail_restore = true;
    assert!(f.begin(true).is_err());
    assert!(f.0.borrow().backup.is_some());
    f.0.borrow_mut().fail_restore = false;
    f.commit(false);
    f.baseline();
}
#[test]
fn readback_and_config_commit_are_both_required() {
    let f = Fake::new();
    f.0.borrow_mut().ignore_write = Some(3);
    assert!(f.begin(true).is_err());
    f.baseline();
    f.0.borrow_mut().ignore_write = None;
    drop(f.begin(true).unwrap());
    f.baseline();
    f.commit(true);
    let saved = f.0.borrow().backup;
    drop(f.begin(false).unwrap());
    assert_eq!(f.0.borrow().backup, saved);
    assert_eq!(f.0.borrow().mode, Some(BEST));
    assert_eq!(f.0.borrow().values, TARGET);
    f.0.borrow_mut().fail = Some(4);
    assert!(f.begin(false).is_err());
    assert_eq!(f.0.borrow().backup, saved);
    assert_eq!(f.0.borrow().values, TARGET);
    f.commit(false);
    f.baseline();
}
#[test]
fn switch_or_delete_does_not_activate_or_touch_new_plan() {
    for deleted in [false, true] {
        let f = Fake::new();
        f.commit(true);
        f.0.borrow_mut().plan = 9;
        f.0.borrow_mut().present = !deleted;
        f.commit(false);
        let s = f.0.borrow();
        assert_eq!(s.plan, 9);
        assert_eq!(s.refresh, 1);
        assert_eq!(s.mode, Some(ECO));
        assert_eq!(s.backup, None);
        assert_eq!(s.values, if deleted { TARGET } else { INITIAL });
    }
}
#[test]
fn legacy_windows_only_uses_dc_indices_and_skips_unreadable_optional_keys() {
    for missing in [None, Some(2), Some(3), Some(4)] {
        let f = Fake::new();
        f.0.borrow_mut().mode = None;
        f.0.borrow_mut().missing = missing;
        f.commit(true);
        let mut expected = TARGET;
        if let Some(i) = missing {
            expected[i] = INITIAL[i];
        }
        assert_eq!(f.0.borrow().values, expected);
        assert_eq!(f.0.borrow().backup.unwrap().mode, None);
        f.0.borrow_mut().mode = Some(ECO);
        f.commit(true);
        f.commit(false);
        assert!(!f.0.borrow().writes.contains(&6));
        f.baseline();
    }
}
#[test]
fn configured_and_effective_disagreement_rolls_back_without_generic_setter() {
    let f = Fake::new();
    f.0.borrow_mut().wrong_effective = true;
    assert!(f.begin(true).is_err());
    f.baseline();
    f.0.borrow_mut().mode = None;
    f.commit(true);
    assert_eq!(f.0.borrow().values, TARGET);
}
#[test]
fn interrupted_reapply_never_replaces_the_opening_snapshot() {
    let f = Fake::new();
    f.commit(true);
    let original = f.0.borrow().backup;
    f.0.borrow_mut().values[2] = 36;
    f.0.borrow_mut().fail = Some(2);
    assert!(f.begin(true).is_err());
    assert_eq!(f.0.borrow().backup, original);
    assert_eq!(f.0.borrow().creates, 1);
    assert_eq!(f.0.borrow().values[2], 36);
    f.commit(false);
    f.baseline();
}
#[test]
fn missing_dc_api_after_upgrade_does_not_discard_a_real_mode() {
    let f = Fake::new();
    f.commit(true);
    f.0.borrow_mut().mode = None;
    assert!(f.begin(false).is_err());
    assert!(f.0.borrow().backup.is_some());
    assert_eq!(f.0.borrow().values, TARGET);
}

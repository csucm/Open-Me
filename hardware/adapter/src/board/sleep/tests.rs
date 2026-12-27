use super::*;
use openme_protocol::Scheme;
use std::cell::{Cell, RefCell};

struct Os {
    pairs: Cell<[Indices; 6]>,
    writes: RefCell<Vec<(PolicyKey, bool, u32)>>,
    activated: Cell<usize>,
    fault: &'static str,
}

impl Os {
    fn new(mask: u8) -> Self {
        Self {
            pairs: Cell::new(std::array::from_fn(|i| {
                let present = (mask & (1 << i)) != 0;
                Indices {
                    dc: present.then_some(2),
                    ac: (present && i != 5).then_some(2),
                }
            })),
            writes: RefCell::default(),
            activated: Cell::new(0),
            fault: "",
        }
    }
    fn edit(&self, i: usize, ac: bool, v: Option<u32>) {
        let mut raw = self.pairs.get();
        if ac {
            raw[i].ac = v;
        } else {
            raw[i].dc = v;
        }
        self.pairs.set(raw);
    }
}

impl Switches for Os {
    fn state(&self, _: usize) -> Option<bool> {
        unreachable!()
    }
    fn set(&self, _: usize, _: bool) -> bool {
        unreachable!()
    }
    fn camera(&self) -> Option<(String, bool)> {
        unreachable!()
    }
    fn enable_camera(&self, _: &str) -> bool {
        unreachable!()
    }
    fn power(&self, link: bool) -> Option<PowerSnapshot> {
        Some(PowerSnapshot::system(
            vec![Scheme::Balanced.plan()],
            "balanced".into(),
            link,
        ))
    }
    fn active_is(&self, id: &str) -> bool {
        assert_eq!(id, "balanced");
        let n = self.writes.borrow().len();
        match self.fault {
            "before" => false,
            "between" => n < 1,
            "after" => n < 2,
            "reread" => self.activated.get() == 0,
            _ => true,
        }
    }
    fn index(&self, id: &str, k: PolicyKey, ac: bool) -> Option<u32> {
        assert_eq!(id, "balanced");
        let i = PolicyKey::SLEEP.iter().position(|v| *v == k).unwrap();
        let pair = self.pairs.get()[i];
        if ac {
            assert_ne!(i, 5);
            pair.ac
        } else {
            pair.dc
        }
    }
    fn write_index(&self, id: &str, k: PolicyKey, ac: bool, v: u32) -> bool {
        assert!(self.active_is(id));
        self.writes.borrow_mut().push((k, ac, v));
        if self.fault == if ac { "ac" } else { "dc" } {
            return false;
        }
        let i = PolicyKey::SLEEP.iter().position(|v| *v == k).unwrap();
        self.edit(i, ac, Some(v));
        true
    }
    fn activate(&self, id: &str, expected: &str) -> bool {
        assert_eq!(id, expected);
        assert!(self.active_is(id));
        self.activated.set(self.activated.get() + 1);
        match self.fault {
            "activate" => return false,
            "wrong" => {
                self.edit(0, false, Some(2));
                self.edit(0, true, Some(2));
            }
            "lost" if self.activated.get() == 2 => self.edit(0, true, None),
            _ => (),
        }
        true
    }
}
fn op(key: PolicyKey, enabled: bool) -> PowerCommand {
    PowerCommand::SetPowerPolicy {
        key,
        enabled,
        expected: "balanced".into(),
    }
}

#[test]
fn q52_windows_sleep_change_preserves_resident_office() {
    let os = Os::new(63);
    let mut p = read(&os, false).unwrap();
    p.supply[..2].copy_from_slice(&PowerSnapshot::default().supply[..2]);
    p.supply[0].enabled = Some(true);
    p.supply[3].supported = true;
    p.supply[3].enabled = Some(true);
    let after = apply(&os, &op(PolicyKey::Master, true), &p).unwrap();
    assert_eq!(after.supply, p.supply);
}

#[test]
fn all_support_subsets_and_both_presets_on_one_scheme() {
    for mask in 0u8..64 {
        for enabled in [true, false] {
            let os = Os::new(mask);
            let p = read(&os, true).unwrap();
            assert_eq!(p.counts(), (0, mask.count_ones() as usize));
            let result = apply(&os, &op(PolicyKey::Master, enabled), &p);
            if mask == 0 {
                assert_eq!(result, Err(Rejected));
                assert!(os.writes.borrow().is_empty());
                continue;
            }
            let actual = result.unwrap();
            assert_eq!(actual.master().enabled, Some(enabled));
            assert_eq!(actual.supply, p.supply);
            let mut expected = vec![];
            for (i, k) in PolicyKey::SLEEP.into_iter().enumerate() {
                if mask & (1 << i) == 0 {
                    assert_eq!(actual.sleep[i], p.sleep[i]);
                    continue;
                }
                let v = if enabled {
                    [0, 0, 0, 0, 1, 1800]
                } else {
                    [1, 1, 1, 1, 0, 0]
                };
                expected.push((k, false, v[i]));
                if i != 5 {
                    expected.push((k, true, v[i]));
                }
            }
            assert_eq!(*os.writes.borrow(), expected);
            assert_eq!(os.activated.get(), mask.count_ones() as usize);
        }
    }
}

#[test]
fn mixed_missing_and_nonstandard_indices_do_not_fake_enabled() {
    let os = Os::new(63);
    os.edit(0, false, Some(0));
    os.edit(1, true, None);
    os.edit(2, false, None);
    os.edit(5, false, Some(7200));
    let p = read(&os, false).unwrap();
    assert!(p.sleep[0].supported && p.sleep[0].enabled.is_none());
    assert!(!p.sleep[1].supported && !p.sleep[2].supported);
    assert_eq!(p.sleep[3].enabled, Some(false));
    assert_eq!(p.sleep[5].enabled, Some(false));
    for k in PolicyKey::SUPPLY
        .into_iter()
        .chain([PolicyKey::BlockAway, PolicyKey::IgnoreSysreq])
    {
        assert_eq!(apply(&os, &op(k, true), &p), Err(Rejected));
    }
    assert!(os.writes.borrow().is_empty());
    let powered = apply(&os, &op(PolicyKey::DisconnectNet, true), &p).unwrap();
    assert_eq!(powered.sleep[0].enabled, Some(true));
    assert_eq!(powered.sleep[1..], p.sleep[1..]);
    assert_eq!(os.writes.borrow().len(), 2);
    os.edit(5, false, None);
    assert_eq!(
        apply(&os, &op(PolicyKey::Master, true), &powered),
        Err(Rejected)
    );
    assert_eq!(os.writes.borrow().len(), 2);
}

#[test]
fn no_rollback_or_continuation_after_first_fault() {
    for (fault, n, activations) in [
        ("before", 0, 0),
        ("dc", 1, 0),
        ("between", 1, 0),
        ("ac", 2, 0),
        ("after", 2, 0),
        ("activate", 2, 1),
        ("reread", 2, 1),
        ("wrong", 2, 1),
        ("lost", 4, 2),
    ] {
        let mut os = Os::new(63);
        let p = read(&os, false).unwrap();
        os.fault = fault;
        assert_eq!(
            apply(&os, &op(PolicyKey::Master, fault != "wrong"), &p),
            Err(if n == 0 { Rejected } else { Unknown }),
            "{fault}"
        );
        assert_eq!(os.writes.borrow().len(), n, "{fault}");
        assert_eq!(os.activated.get(), activations, "{fault}");
    }
}

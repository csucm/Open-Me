use super::*;
use crate::board::ModeEvidence;
use openrevo_core::driver::nvapi::NativeClockState;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
};

#[derive(Default)]
struct Fake {
    reset: Option<ModeEvidence>,
    owner: Cell<Option<tuning::OwnedGpu>>,
    compatible: bool,
    values: RefCell<BTreeMap<u16, u8>>,
    log: RefCell<Vec<(u16, u8)>>,
    fault: Cell<&'static str>,
}
#[test]
fn q64_factory_only_never_changes_tables_or_accepts_drift() {
    let expected = ModeEvidence([129, 0, 0, 131, 0, 0, 64, 0, 0, 0, 0]);
    for target in 0..=2 {
        for changed in 0..=11 {
            let b = Fake::default();
            for (i, k) in ModeEvidence::KEYS.into_iter().enumerate() {
                b.put(k, expected.0[i] ^ u8::from(changed == i));
            }
            let result = tuning::factory_only(&b, target, expected, |n| {
                ModeEvidence(ModeEvidence::KEYS.map(|k| b.read(k).unwrap())).factory_index()
                    == Some(n)
            });
            if changed < 11 {
                assert!(result.is_err() && b.log.borrow().is_empty());
            } else {
                result.unwrap();
                assert!(b
                    .log
                    .borrow()
                    .iter()
                    .all(|(k, _)| ModeEvidence::KEYS[..8].contains(k)));
                assert_eq!(
                    ModeEvidence(ModeEvidence::KEYS.map(|k| b.read(k).unwrap())).factory_index(),
                    Some(target)
                );
            }
        }
    }
    for (i, flag) in [(6, 65), (7, 8), (7, 128), (8, 4), (9, 128), (10, 64)] {
        let mut m = expected;
        m.0[i] = flag;
        assert!(m.factory_index().is_none());
    }
}
#[test]
fn q64_factory_profile_failure_distinguishes_rejection_from_uncertain_write() {
    let initial = ModeEvidence([129, 0, 0, 131, 0, 0, 64, 0, 0, 0, 0]);
    for failure in ["before", "after", "lost", "none"] {
        let b = Fake::default();
        for (k, v) in ModeEvidence::KEYS.into_iter().zip(initial.0) {
            b.put(k, v);
        }
        let checked = RefCell::new(Vec::new());
        let result = tuning::factory_only(&b, 2, initial, |n| {
            checked.borrow_mut().push(n);
            if n == 1 {
                assert!(b.log.borrow().is_empty());
                return failure != "before";
            }
            if failure == "lost" {
                b.fault.set("lost");
            }
            failure != "after"
        });
        if failure == "before" {
            assert!(result.is_err() && result != Err(MANUAL));
            assert!(b.log.borrow().is_empty());
            assert_eq!(*checked.borrow(), [1]);
        } else {
            assert_eq!(*checked.borrow(), [1, 2]);
            assert_eq!(
                result,
                if failure == "none" {
                    Ok(())
                } else {
                    Err(MANUAL)
                }
            );
            let log = b.log.borrow();
            assert_eq!(
                log.iter().filter(|(k, _)| *k == ADDR_TRIGGER_BYTE).count(),
                1
            );
            assert!(log.iter().all(|(k, _)| ModeEvidence::KEYS[..8].contains(k)));
        }
    }
}
#[test]
fn q61_reset_rechecks_every_byte_before_factory_transaction() {
    let expected = ModeEvidence([0, 16, 16, 0, 0, 0, 64, 0, 0, 0, 0]);
    for n in 0..3 {
        for changed in 0..=11 {
            let b = Fake {
                reset: Some(expected),
                ..Default::default()
            };
            for (i, k) in ModeEvidence::KEYS.into_iter().enumerate() {
                b.put(k, expected.0[i] ^ u8::from(i == changed));
            }
            let result = tuning::standard(&b, n, None);
            if changed == 11 {
                result.unwrap();
                assert_eq!(
                    ModeEvidence(ModeEvidence::KEYS.map(|k| b.read(k).unwrap())).projected(true),
                    Some(n)
                );
            } else {
                assert!(result.is_err() && b.log.borrow().is_empty());
            }
        }
    }
}
impl Fake {
    fn put(&self, k: u16, n: u8) {
        self.values.borrow_mut().insert(k, n);
    }
}
impl Bank for Fake {
    fn expected_reset(&self) -> Option<ModeEvidence> {
        self.reset
    }
    fn gpu_ac(&self) -> bool {
        self.authorized() && self.fault.get() != "dc"
    }
    fn gpu_device(&self, id: u64, _: bool) -> bool {
        self.compatible && id == 42 && self.fault.get() != "gpu-moved"
    }
    fn owned_gpu(&self) -> Option<tuning::OwnedGpu> {
        self.owner.get()
    }
    fn track_gpu(&self, v: Option<tuning::OwnedGpu>) {
        self.owner.set(v)
    }
    fn ram_fan_compat(&self) -> bool {
        self.compatible
    }
    fn authorized(&self) -> bool {
        !matches!(self.fault.get(), "lost" | "battery" | "swapped")
    }
    fn read(&self, k: u16) -> Option<u8> {
        self.values.borrow().get(&k).copied()
    }
    fn toggle_indicator(&self, field: tuning::Indicator, old: u8) -> bool {
        let k = field.address();
        if self.read(k) != Some(old) || self.fault.get() == "indicator-cas" {
            return false;
        }
        let new = old ^ field.mask();
        self.log.borrow_mut().push((k, new));
        if self.fault.get() != "indicator-readback" {
            self.put(k, new);
        }
        true
    }
    fn exchange(&self, k: u16, old: u8, new: u8) -> bool {
        if matches!(k, ADDR_AC_RECOVERY | ADDR_CAMERA_CUTOFF) && !crate::board::bank_writable(k) {
            return false;
        }
        assert!(self.read(k).is_some_and(|actual| observed(k, old, actual)));
        let mut log = self.log.borrow_mut();
        log.push((k, new));
        if k == ADDR_DB_WATTS1 && self.fault.get() == "gpu-write" {
            self.put(k, new);
            return false;
        }
        if log.len() == 1 && self.fault.get() == "disconnect" {
            self.fault.set("lost")
        }
        if log.len() == 3 {
            match self.fault.get() {
                "write" => return false,
                "ambiguous" => {
                    self.put(k, new);
                    return false;
                }
                "tampered" => {
                    self.put(1, 77);
                    return false;
                }
                "mismatch" => {
                    self.put(k, 99);
                    return true;
                }
                "silent" => return true,
                _ => (),
            }
        }
        if self.fault.get() == "office_clear"
            && (k == ADDR_TRIGGER_BYTE || k == ADDR_TURBO_TRIGGER_1115)
        {
            self.put(k, 0);
            return true;
        }
        if k == ADDR_TRIGGER_BYTE {
            match self.fault.get() {
                "ambiguous_latch" => {
                    self.put(k, new & !0x20);
                    self.fault.set("");
                    return false;
                }
                "latch" => {
                    self.put(k, new & !0x20);
                    return true;
                }
                "shared" => {
                    self.put(k, new ^ 0x10);
                    return true;
                }
                _ => (),
            }
        }
        self.put(k, new);
        true
    }
}
fn seed() -> (Fake, Plan) {
    let b = Fake::default();
    let mut p = Plan::default();
    for k in 1..=3 {
        b.put(k, 0);
        p.byte(&b, k, 1).unwrap();
    }
    (b, p)
}
#[test]
fn denied_or_stale_before_first_write() {
    let (b, p) = seed();
    for f in ["battery", "lost", "swapped"] {
        b.fault.set(f);
        assert!(p.commit(&b).is_err())
    }
    b.fault.set("");
    b.put(2, 7);
    assert!(p.commit(&b).is_err());
    assert!(Plan::default().byte(&b, 4, 1).is_err());
    assert!(b.log.borrow().is_empty())
}
#[test]
fn write_error_and_missing_ack_restore_only_owned_bytes_in_reverse() {
    for f in ["write", "ambiguous", "silent"] {
        let (b, p) = seed();
        b.fault.set(f);
        assert_eq!(p.commit(&b), Err(RESTORED));
        assert!(p.matches(&b, 0));
        let log = b.log.borrow();
        assert_eq!(&log[log.len() - 2..], &[(2, 0), (1, 0)]);
        assert_eq!(log.len(), if f == "ambiguous" { 6 } else { 5 });
    }
}
#[test]
fn lost_authority_or_external_change_stops_compensation() {
    for f in ["tampered", "mismatch", "disconnect"] {
        let (b, p) = seed();
        b.fault.set(f);
        assert_eq!(p.commit(&b), Err(MANUAL));
        assert_eq!(b.log.borrow().len(), if f == "disconnect" { 1 } else { 3 });
        if f == "tampered" {
            assert_eq!(b.read(1), Some(77))
        }
    }
}
#[test]
fn tongfang_mode_preserves_logo_usb_and_clears_force() {
    for (index, mode, trig, quiet, clamp) in [
        (0, 0, 0x38, 1, 0xe0),
        (1, 0, 0x30, 0, 0x40),
        (2, 16, 0x30, 0, 0x50),
    ] {
        let b = Fake::default();
        for k in [
            ADDR_AP_OEM_BYTE,
            ADDR_CUSTOM_MODE,
            ADDR_FAN_ISOLATED,
            ADDR_AC_RECOVERY,
            ADDR_CAMERA_CUTOFF,
            ADDR_MODE_INDEX,
            ADDR_TRIGGER_BYTE,
            ADDR_FAN_BOOST_CLAMP,
            ADDR_FAN_RAMP_RATE,
            ADDR_TURBO_TRIGGER_1115,
        ] {
            b.put(k, 0xfe)
        }
        b.put(ADDR_MODE_INDEX, 0xe1);
        let mut p = Plan::default();
        p.mode(&b, index, false).unwrap();
        p.commit(&b).unwrap();
        assert_eq!(b.read(ADDR_MODE_INDEX), Some(0xe1 | mode));
        assert_eq!(
            b.read(ADDR_FAN_BOOST_CLAMP).unwrap() & (0xb0 | FAN_BOOST_CLAMP_BIT),
            clamp
        );
        assert_eq!(b.read(ADDR_TRIGGER_BYTE), Some(trig | 0x80));
        assert_eq!(b.read(ADDR_TURBO_TRIGGER_1115), Some(quiet));
        assert_eq!(b.read(ADDR_AP_OEM_BYTE), Some(255));
        assert_eq!(b.read(ADDR_FAN_RAMP_RATE), Some(0x83));
        assert!(b.log.borrow().iter().all(|(k, _)| ![
            ADDR_CUSTOM_PL1,
            ADDR_CUSTOM_PL2,
            ADDR_CUSTOM_PL4,
            ADDR_CUSTOM_TCC,
            ADDR_DB_FLAG1,
            ADDR_DB_WATTS1,
            ADDR_DB_CTRL1
        ]
        .contains(k)
            && !(3840..3936).contains(k)));
        for fault in ["latch", "shared"] {
            b.put(ADDR_TRIGGER_BYTE, 0x90);
            b.fault.set(fault);
            let mut p = Plan::default();
            p.mode(&b, index, false).unwrap();
            if fault == "latch" {
                p.commit(&b).unwrap();
                assert_eq!(b.read(ADDR_TRIGGER_BYTE), Some((trig | 0x80) & !0x20));
            } else {
                assert_eq!(p.commit(&b), Err(MANUAL));
            }
        }
    }
}
fn rgb_board(raw: [u8; 6]) -> Fake {
    let b = Fake::default();
    for (key, x) in rgb::KEYS.into_iter().zip(raw) {
        b.put(key, x);
    }
    b
}
fn raw(b: &Fake) -> [u8; 6] {
    rgb::KEYS.map(|k| b.read(k).unwrap())
}
#[test]
fn ec_rgb_round_trip_masks_palette_and_real_undo() {
    use openme_protocol::*;
    let base = openme_core_domain::SimHost::isolated(
        0,
        OperationLease {
            generation: SessionGeneration(1),
            serial: 1,
        },
    )
    .unwrap();
    let mut s = base.current().clone();
    for (white, level) in [(0x20, 1), (0x40, 2), (0x70, 3), (0x80, 4)] {
        rgb::Image::decode([white, 0, 0, 0, 0, 0x80])
            .unwrap()
            .project(&mut s);
        assert!(s.rainbow && s.light == level);
    }
    let initial = [0x0d, 0xf8, 0, 50, 50, 0x53];
    let old = rgb::Image::decode(initial).unwrap();
    old.project(&mut s);
    assert_eq!((s.light, s.prefs.custom_rgb), (1, Some(0xffff)));
    let b = rgb_board(initial);
    b.fault.set("latch");
    for level in 1..=4 {
        s.light = level;
        s.prefs.custom_rgb = Some(0xffffff);
        let target = rgb::Image::target(&s).unwrap();
        let before = target.commit(&b, None).unwrap();
        assert_eq!(raw(&b), [0x1d + 0x20 * level as u8, 0xf8, 50, 40, 40, 0x53]);
        let mut decoded = s.clone();
        rgb::Image::decode(raw(&b)).unwrap().project(&mut decoded);
        assert_eq!((decoded.light, decoded.prefs.custom_rgb), (level, None));
        assert_eq!(before, old);
        before.commit(&b, Some(target)).unwrap();
        assert_eq!(raw(&b), initial);
    }
    s.prefs.custom_rgb = None;
    for i in 0..8 {
        s.color = i;
        let x = rgb::Image::target(&s).unwrap();
        x.commit(&b, None).unwrap();
        if i == 7 {
            assert_eq!(raw(&b)[2..5], [50, 40, 40]);
        }
        let mut check = s.clone();
        check.color = 7 - i;
        rgb::Image::decode(raw(&b)).unwrap().project(&mut check);
        assert_eq!((check.color, check.prefs.custom_rgb), (i, None));
    }
    s.prefs.custom_rgb = Some(0x0100fe);
    rgb::Image::target(&s).unwrap().commit(&b, None).unwrap();
    assert_eq!(raw(&b), [0x9d, 0xf8, 1, 0, 49, 0x53]);
    s.light = 0;
    rgb::Image::target(&s).unwrap().commit(&b, None).unwrap();
    assert_eq!(raw(&b), [0x1f, 0xf8, 0, 0, 0, 0x53]);
    for bytes in [[0x32, 0, 5, 6, 7, 0], [0x90, 0, 0, 0, 0, 0]] {
        rgb::Image::decode(bytes).unwrap().project(&mut s);
        assert_eq!(s.light, 0);
    }
}
#[test]
fn single_zone_guard_order_level_and_rainbow() {
    let b = rgb_board([0x20, 7, 50, 50, 50, 0x10]);
    let target = rgb::Image::decode([0x90, 0, 50, 40, 40, 0]).unwrap();
    assert!(target.write(&b, None, true).is_err() && b.log.borrow().is_empty());
    b.put(ADDR_RGB_CONTROL, 0);
    let before = target.write(&b, None, true).unwrap();
    assert_eq!(raw(&b), [0x90, 0, 50, 50, 50, 0x30]);
    assert_eq!(
        b.log.borrow().iter().map(|v| v.0).collect::<Vec<_>>(),
        [1897, 1898, 1899, 1932, 1895]
    );
    b.put(ADDR_BACKLIGHT_WHITE, 0x80);
    b.put(ADDR_TRIGGER_BYTE, 0x10);
    let rainbow = rgb::Image::decode([0x50, 0, 0, 0, 0, 0x80]).unwrap();
    rainbow
        .commit(&b, Some(target.resolved(before, true).unwrap()))
        .unwrap();
    assert_eq!(raw(&b), [0x50, 0, 0, 0, 0, 0xb0]);
    assert!(!rgb::equal(1895, 0, 0x10));
    assert!(!rgb::equal(1932, 0, 2));
}
#[test]
fn ec_rgb_fails_closed_before_and_after_partial_write() {
    let initial = [0x0d, 0xf8, 0, 50, 50, 0x90];
    let target = rgb::Image::decode([0x50, 0, 12, 23, 34, 0]).unwrap();
    for k in rgb::KEYS {
        let b = rgb_board(initial);
        b.values.borrow_mut().remove(&k);
        assert!(target.commit(&b, None).is_err() && b.log.borrow().is_empty());
    }
    for fault in [
        "write",
        "ambiguous",
        "silent",
        "shared",
        "lost",
        "mismatch",
        "disconnect",
    ] {
        let b = rgb_board(initial);
        b.fault.set(fault);
        let result = target.commit(&b, None);
        match fault {
            "lost" => assert!(result.is_err() && b.log.borrow().is_empty()),
            "shared" | "mismatch" | "disconnect" => assert_eq!(result, Err(MANUAL)),
            _ => {
                assert_eq!(result, Err(RESTORED));
                assert_eq!(raw(&b), initial);
            }
        }
    }
    let b = rgb_board(initial);
    assert!(target.commit(&b, Some(target)).is_err() && b.log.borrow().is_empty());
    let undo = target.commit(&b, None).unwrap();
    assert_eq!(raw(&b), [0x5d, 0xf8, 12, 23, 34, 0x30]);
    b.put(ADDR_TRIGGER_BYTE, 0);
    b.put(ADDR_RGB_CONTROL, 0x80);
    b.put(ADDR_BACKLIGHT_WHITE, 0x51);
    undo.commit(&b, Some(target)).unwrap();
    assert_eq!(raw(&b), [1, 0x80, 0, 50, 50, 0xa0]);
}
#[test]
fn only_pwm_may_self_clear_and_an_unacknowledged_latch_is_unknown() {
    for k in [
        ADDR_TRIGGER_BYTE,
        ADDR_BACKLIGHT_WHITE,
        ADDR_RGB_CONTROL,
        ADDR_MODE_INDEX,
        ADDR_TURBO_TRIGGER_1115,
        ADDR_FAN_BOOST_CLAMP,
        ADDR_FAN_RAMP_RATE,
    ] {
        for bit in 0..8 {
            assert_eq!(
                observed(k, 255, 255 ^ (1 << bit)),
                k == ADDR_TRIGGER_BYTE && bit == 5
            );
            assert!(!observed(k, 0, 1 << bit));
        }
    }
    let initial = [0x0d, 0xf8, 0, 50, 50, 0x90];
    let b = rgb_board(initial);
    let target = rgb::Image::decode([0x50, 0, 12, 23, 34, 0]).unwrap();
    b.fault.set("ambiguous_latch");
    assert_eq!(target.commit(&b, None), Err(MANUAL));
    assert_eq!(raw(&b), initial);
}
#[test]
fn thermal_factory_and_enabled_round_trip_without_fallback() {
    for (enc, factory, enabled) in [
        (Thermal::Offset(105), 5, 138),
        (Thermal::Offset(100), 5, 133),
        (Thermal::Literal, 95, 223),
    ] {
        assert_eq!(enc.encode(Some(95), factory), Ok(enabled));
        assert_eq!(enc.decode(enabled), Ok(Some(95)));
        assert_eq!(enc.encode(None, factory | 128), Ok(factory));
        assert!(enc.encode(None, 0).is_err());
        assert!(enc.encode(Some(106), factory).is_err());
    }
    assert_eq!(Thermal::Offset(100).encode(Some(100), 1), Ok(128));
    assert_eq!(Thermal::Offset(100).decode(128), Ok(Some(100)));
}
#[test]
fn full_and_wide_checked_vectors_reject_bad_flags_limits_and_units() {
    for (floor, base, cap, off) in [(115, 115, 135, 0), (50, 90, 110, 40)] {
        let b = Fake::default();
        for (k, x) in [
            (ADDR_DB_FLAG1, 255),
            (ADDR_DB_CTRL1, 0x85),
            (ADDR_TGP_OFFSET, 0),
            (ADDR_DB_WATTS1, 0),
        ] {
            b.put(k, x)
        }
        let mut p = Plan::default();
        let caps = Graphics {
            floor,
            base: 115,
            db: 25,
        };
        let g = Gpu {
            base,
            boost: Some(20),
            turbo: false,
            core: 0,
            memory: 0,
        };
        assert_eq!(p.graphics(&b, caps, g), Ok(cap));
        p.commit(&b).unwrap();
        assert_eq!(b.read(ADDR_DB_CTRL1), Some(0x87));
        assert_eq!(b.read(ADDR_TGP_OFFSET), Some(off));
        assert_eq!(b.read(ADDR_DB_WATTS1), Some(20));
        let mut p = Plan::default();
        assert_eq!(
            p.graphics(&b, caps, Gpu { boost: None, ..g }),
            Ok(base.into())
        );
        p.commit(&b).unwrap();
        assert_eq!(b.read(ADDR_DB_CTRL1), Some(0x85));
        assert_eq!(b.read(ADDR_DB_WATTS1), Some(0));
        for bad in [
            Gpu { base: 0, ..g },
            Gpu {
                boost: Some(1),
                ..g
            },
            Gpu {
                boost: Some(30),
                ..g
            },
        ] {
            assert!(Plan::default().graphics(&b, caps, bad).is_err())
        }
        b.put(ADDR_DB_FLAG1, 0);
        assert!(Plan::default().graphics(&b, caps, g).is_err());
    }
}
struct Clock {
    value: Cell<(i32, i32)>,
    editable: bool,
    calls: Cell<usize>,
    sleep: bool,
}
impl optional::Clocks for Clock {
    fn active(&self) -> bool {
        !self.sleep
    }
    fn state(&self) -> Option<NativeClockState> {
        assert!(!self.sleep);
        let (core_mhz, memory_mhz) = self.value.get();
        Some(NativeClockState {
            core_mhz,
            memory_mhz,
            core_min_mhz: 0,
            core_max_mhz: 100,
            memory_min_mhz: 0,
            memory_max_mhz: 500,
            core_editable: self.editable,
            memory_editable: self.editable,
        })
    }
    fn set(&self, p: (i32, i32)) -> bool {
        assert!(!self.sleep);
        self.calls.set(self.calls.get() + 1);
        if p.1 == 200 {
            return false;
        }
        self.value.set(p);
        true
    }
}
#[test]
fn sleeping_or_locked_offsets_do_not_undo_confirmed_power() {
    let (b, p) = seed();
    p.commit(&b).unwrap();
    let mut c = Clock {
        sleep: true,
        editable: true,
        value: Cell::new((0, 0)),
        calls: Cell::new(0),
    };
    assert!(optional::adjust(&c, (50, 100)).is_err());
    c.sleep = false;
    c.editable = false;
    assert!(optional::adjust(&c, (50, 100)).is_err());
    c.editable = true;
    assert!(optional::adjust(&c, (101, 100)).is_err());
    assert_eq!(c.calls.get(), 0);
    assert!(optional::adjust(&c, (50, 200)).is_err());
    assert_eq!(c.value.get(), (0, 0));
    assert!(optional::adjust(&c, (50, 100)).is_ok());
    assert_eq!(c.value.get(), (50, 100));
    assert!(p.matches(&b, 3))
}
#[test]
fn overlay_failure_compensates_original_guid_independently() {
    thread_local! {static GUID:Cell<u128>=const{Cell::new(42)}}
    let (b, p) = seed();
    p.commit(&b).unwrap();
    let msg = overlay(
        &b,
        (
            || Some(GUID.get()),
            |id| {
                GUID.set(id);
                id == 42
            },
        ),
        2,
    );
    assert!(msg.contains("已恢复"));
    assert_eq!(GUID.get(), 42);
    assert!(p.matches(&b, 3));
    let msg = overlay(&b, (|| None, |_| panic!()), 2);
    assert!(msg.contains("未联动"));
}

#[test]
fn custom_transaction_checks_cpu_fans_tcc_and_db_as_one_snapshot() {
    let b = Fake::default();
    for k in [
        ADDR_AP_OEM_BYTE,
        ADDR_CUSTOM_MODE,
        ADDR_FAN_ISOLATED,
        ADDR_AC_RECOVERY,
        ADDR_CAMERA_CUTOFF,
        ADDR_MODE_INDEX,
        ADDR_TRIGGER_BYTE,
        ADDR_FAN_BOOST_CLAMP,
        ADDR_TURBO_TRIGGER_1115,
        ADDR_FAN_RAMP_RATE,
    ] {
        b.put(k, 0)
    }
    for (k, v) in [
        (ADDR_CUSTOM_PL1, 40),
        (ADDR_CUSTOM_PL2, 55),
        (ADDR_CUSTOM_PL4, 90),
        (ADDR_TURBO_TCC, 5),
        (ADDR_CUSTOM_TCC, 5),
        (ADDR_DB_FLAG1, 255),
        (ADDR_DB_CTRL1, 5),
        (ADDR_TGP_OFFSET, 0),
        (ADDR_DB_WATTS1, 0),
    ] {
        b.put(k, v)
    }
    let cpu = Cpu {
        pl: [50, 65, 105],
        temperature: Some(95),
        smooth: true,
        step_ms: 500,
    };
    let gpu = Gpu {
        base: 115,
        boost: Some(25),
        turbo: true,
        core: 0,
        memory: 0,
    };
    let mut fans = [0; 96];
    fans[47] = 200;
    fans[95] = 200;
    for i in 0..96 {
        b.put(3840 + i, 0)
    }
    let t = Tune {
        cpu,
        gpu: Some(gpu),
        fans: &fans,
        dual: true,
    };
    assert!(Plan::default().cpu(&b, cpu, None, false).is_err());
    let mut p = Plan::default();
    p.cpu(&b, cpu, Some(Thermal::Offset(105)), false).unwrap();
    p.fans(&b, t).unwrap();
    assert_eq!(
        p.graphics(
            &b,
            Graphics {
                floor: 115,
                base: 115,
                db: 25
            },
            gpu
        ),
        Ok(140)
    );
    p.mode(&b, 3, true).unwrap();
    p.commit(&b).unwrap();
    assert_eq!(b.log.borrow()[0], (ADDR_AP_OEM_BYTE, 1));
    assert_eq!(b.read(ADDR_CUSTOM_TCC), Some(138));
    assert_eq!(b.read(ADDR_DB_WATTS1), Some(25));
    assert_eq!(b.read(ADDR_FAN_BOOST_CLAMP), Some(16));
    assert_eq!(b.read(3935), Some(200));
}

#[test]
fn office_pulses_can_clear_once_but_never_assert_other_bits() {
    let b = Fake::default();
    b.fault.set("office_clear");
    let mut plan = Plan::default();
    for (k, v) in [(ADDR_TRIGGER_BYTE, 0x28), (ADDR_TURBO_TRIGGER_1115, 1)] {
        b.put(k, 0);
        plan.byte(&b, k, v).unwrap();
    }
    plan.commit(&b).unwrap();
    assert_eq!(b.log.borrow().len(), 2);
    assert!(!observed(ADDR_TURBO_TRIGGER_1115, 0, 1));
    assert!(!observed(ADDR_TURBO_TRIGGER_1115, 1, 2));
    assert!(!observed(ADDR_TRIGGER_BYTE, 0x20, 8));
}

fn q40_fixture(pl: [u8; 3]) -> (Fake, tuning::Evidence, Cpu) {
    let b = Fake::default();
    let mode = crate::board::ModeEvidence([129, 0x10, 16, 0x83, 0, 0, 64, 8, 0, 0, 0]);
    for (key, v) in crate::board::ModeEvidence::KEYS.into_iter().zip(mode.0) {
        b.put(key, v)
    }
    let limits = [pl[0], pl[1], pl[2], 10, 140, 165, 250, 10];
    for (k, v) in [1923, 1924, 1925, 1926, 1959, 1960, 1961, 2010]
        .into_iter()
        .zip(limits)
    {
        b.put(k, v)
    }
    b.put(1996, 1);
    for i in 3840..3936 {
        b.put(i, 0);
    }
    (
        b,
        tuning::Evidence {
            mode,
            limits,
            power: 1,
            fans: [0; 96],
            device: None,
            gpu: [0; 4],
        },
        Cpu {
            pl: [60, 80, 120],
            temperature: None,
            smooth: true,
            step_ms: 100,
        },
    )
}
use crate::driver::TuningFailure;
use openme_protocol::{CpuThermal, GpuPower, TuningStage};
fn q41_fixture(image: [u8; 4]) -> (Fake, tuning::Evidence, Cpu) {
    let (mut b, mut e, cpu) = q40_fixture([40, 60, 100]);
    b.compatible = true;
    e.device = Some(42);
    e.gpu = image;
    for (i, v) in image.into_iter().enumerate() {
        b.put(1859 + i as u16, v)
    }
    (b, e, cpu)
}
fn image(b: &Fake) -> [u8; 4] {
    std::array::from_fn(|i| b.read(1859 + i as u16).unwrap())
}
#[test]
fn mode_white_custom_and_all_factory_exits_preserve_neighbor_bits() {
    for mode in 0..3 {
        let (b, mut e, cpu) = q41_fixture([0, 0, 255, 0]);
        e.mode.0[9..].copy_from_slice(&[0x39, 0x8d]);
        b.put(1830, 0x39);
        b.put(1831, 0x8d);
        tuning::apply(
            &b,
            e,
            cpu,
            None,
            None,
            CpuThermal::Keep,
            None,
            GpuPower::Super,
        )
        .unwrap();
        assert_eq!([1830, 1831].map(|k| b.read(k).unwrap()), [0xb9, 0xcd]);
        let writes = b.log.borrow().len();
        tuning::indicators(&b, true);
        assert_eq!(b.log.borrow().len(), writes);
        tuning::standard(&b, mode, None).unwrap();
        assert_eq!([1830, 1831].map(|k| b.read(k).unwrap()), [0x39, 0x8d]);
    }
}
#[test]
fn mode_white_stops_on_failure_without_invalidating_confirmed_power() {
    for fault in ["indicator-cas", "indicator-readback"] {
        let (b, e, cpu) = q41_fixture([0, 0, 255, 0]);
        b.fault.set(fault);
        tuning::apply(
            &b,
            e,
            cpu,
            None,
            None,
            CpuThermal::Keep,
            None,
            GpuPower::Super,
        )
        .unwrap();
        assert_eq!(b.read(ADDR_CUSTOM_MODE), Some(65));
        assert_eq!(b.read(ADDR_FAN_BOOST_CLAMP).unwrap() & 0x40, 0);
        assert_eq!(image(&b), [7, 0, 255, 25]);
        assert!(!b.log.borrow().iter().any(|&(k, _)| k == 1831));
    }
    let (b, _, _) = q40_fixture([40, 60, 100]);
    tuning::indicators(&b, true);
    b.put(ADDR_CUSTOM_MODE, 65);
    b.fault.set("lost");
    tuning::indicators(&b, true);
    b.fault.set("");
    b.values.borrow_mut().remove(&1831);
    tuning::indicators(&b, true);
    assert!(b.log.borrow().is_empty());
}
#[test]
fn q47_custom_never_writes_factory_cpu_limits_or_temperature() {
    use openrevo_core::driver::wmi_ec::*;
    let factory = [
        ADDR_OFFICE_PL1,
        ADDR_OFFICE_PL2,
        ADDR_OFFICE_PL4,
        ADDR_BALANCE_PL1,
        ADDR_BALANCE_PL2,
        ADDR_BALANCE_PL4,
        ADDR_TURBO_PL1,
        ADDR_TURBO_PL2,
        ADDR_TURBO_PL4,
        ADDR_TURBO_TCC,
    ];
    for mode in 0..3 {
        let (b, e, cpu) = q41_fixture([7, 0, 255, 12]);
        for (key, value) in factory.into_iter().zip([45, 45, 100, 75, 75, 125]) {
            b.put(key, value);
        }
        let original = factory.map(|k| b.read(k).unwrap());
        tuning::apply(
            &b,
            e,
            cpu,
            None,
            None,
            CpuThermal::Keep,
            None,
            GpuPower::Super,
        )
        .unwrap();
        assert_eq!(b.read(ADDR_CUSTOM_MODE), Some(65));
        assert_eq!(
            [ADDR_CUSTOM_PL1, ADDR_CUSTOM_PL2, ADDR_CUSTOM_PL4].map(|k| b.read(k).unwrap()),
            [60, 80, 120]
        );
        tuning::standard(&b, mode, None).unwrap();
        assert_eq!(b.read(ADDR_CUSTOM_MODE), Some(64));
        assert_eq!(factory.map(|k| b.read(k).unwrap()), original);
        assert!(!b.log.borrow().iter().any(|(k, _)| factory.contains(k)));
        assert!(b.owner.get().is_none());
        assert_eq!(image(&b), if mode == 0 { [5, 0, 255, 0] } else { e.gpu });
    }
}
#[test]
fn unlatched_gpu_applies_and_exits_without_replaying_firmware_state() {
    for initial in [[0; 4], [2, 0, 255, 25], [0, 0, 255, 0]] {
        check_unlatched_gpu(initial);
    }
}

fn check_unlatched_gpu(initial: [u8; 4]) {
    for (mode, power, expected) in [
        (0, GpuPower::Base, [5, 0, 255, 0]),
        (1, GpuPower::Super, [7, 0, 255, 25]),
        (2, GpuPower::Dynamic(10), [7, 0, 255, 10]),
    ] {
        let (b, e, mut cpu) = q41_fixture(initial);
        cpu.pl = [108, 140, 175];
        cpu.step_ms = 500;
        let curve = gm6_curve();
        let factory = crate::board::fans::defaults();
        tuning::apply(
            &b,
            e,
            cpu,
            Some(&curve),
            Some(&factory[2]),
            CpuThermal::Target(95),
            Some(Thermal::Offset(100)),
            power,
        )
        .unwrap();
        assert_eq!(image(&b), expected);
        assert_eq!(b.read(1873).unwrap() & 16 != 0, power == GpuPower::Super);
        assert!(b.owner.get().unwrap().matches(42, expected));
        assert!(!b.owner.get().unwrap().matches(42, initial));
        assert!(b.owner.get().unwrap().reset_on_wake(42, initial));
        assert_eq!(
            tuning::FixedGpuState::decode(initial),
            Some(tuning::FixedGpuState::Unlatched)
        );
        let writes: Vec<_> = b
            .log
            .borrow()
            .iter()
            .copied()
            .filter(|(k, _)| (1859..=1862).contains(k))
            .collect();
        assert_eq!(writes.first(), Some(&(ADDR_DB_CTRL1, 5)));
        assert_eq!(writes.contains(&(ADDR_DB_FLAG1, 255)), initial[2] == 0);
        tuning::standard(&b, mode, None).unwrap();
        assert_eq!(image(&b), [5, 0, 255, 0]);
        assert!(!b.log.borrow().iter().any(|&(k, v)| k == 1860
            || (k == 1861 && v != 255)
            || (k == 1859 && !matches!(v, 5 | 7))));
    }
}

#[test]
fn q51_unrecognized_and_changed_preimages_fail_before_writes() {
    for bad in [
        [0, 0, 255, 1],
        [0, 0, 255, 25],
        [0, 1, 255, 0],
        [0, 0, 254, 0],
        [1, 0, 255, 0],
        [4, 0, 255, 0],
        [128, 0, 255, 0],
        [2, 0, 255, 24],
        [2, 1, 255, 25],
        [2, 0, 0, 25],
        [3, 0, 255, 25],
        [130, 0, 255, 25],
    ] {
        assert_eq!(tuning::FixedGpuState::decode(bad), None);
        let (b, e, cpu) = q41_fixture(bad);
        assert!(tuning::apply(
            &b,
            e,
            cpu,
            None,
            None,
            CpuThermal::Keep,
            None,
            GpuPower::Super
        )
        .is_err());
        assert!(b.log.borrow().is_empty());
    }
    let (b, e, cpu) = q41_fixture([2, 0, 255, 25]);
    b.put(1859, 7);
    assert!(tuning::apply(
        &b,
        e,
        cpu,
        None,
        None,
        CpuThermal::Keep,
        None,
        GpuPower::Super
    )
    .is_err());
    assert!(b.log.borrow().is_empty());
}
#[test]
fn unlatched_gpu_rechecks_identity_supply_and_every_byte_before_writing() {
    for case in 0..7 {
        let (mut b, e, cpu) = q41_fixture([0, 0, 255, 0]);
        match case {
            0 => b.fault.set("dc"),
            1 => b.fault.set("gpu-moved"),
            2 => b.compatible = false,
            // Even drift to another valid preimage requires a new read.
            3 => b.put(ADDR_DB_CTRL1, 5),
            4 => b.put(ADDR_TGP_OFFSET, 1),
            5 => b.put(ADDR_DB_FLAG1, 0),
            _ => b.put(ADDR_DB_WATTS1, 25),
        }
        assert!(matches!(
            tuning::apply(
                &b,
                e,
                cpu,
                None,
                None,
                CpuThermal::Keep,
                None,
                GpuPower::Super
            ),
            Err(TuningFailure::Rejected(_))
        ));
        assert!(b.log.borrow().is_empty() && b.owner.get().is_none());
    }
}
#[test]
fn q41_fixed_power_and_exit_preserve_forced_cooling() {
    for (gpu, expected) in [
        (GpuPower::Base, [5, 0, 255, 0]),
        (GpuPower::Dynamic(5), [7, 0, 255, 5]),
        (GpuPower::Dynamic(10), [7, 0, 255, 10]),
        (GpuPower::Dynamic(25), [7, 0, 255, 25]),
        (GpuPower::Super, [7, 0, 255, 25]),
    ] {
        let (b, mut e, cpu) = q41_fixture([7, 0, 255, 12]);
        e.mode.0[1] |= 64;
        b.put(1873, e.mode.0[1]);
        tuning::apply(&b, e, cpu, None, None, CpuThermal::Keep, None, gpu).unwrap();
        assert_eq!(image(&b), expected);
        assert_eq!(
            b.read(1873),
            Some(if gpu == GpuPower::Super { 80 } else { 64 })
        );
        tuning::standard(&b, 1, None).unwrap();
        assert_eq!(image(&b), e.gpu);
        assert_eq!(b.read(1873), Some(64));
        assert!(b.owner.get().is_none());
        assert!(!b.log.borrow().iter().any(|&(k, _)| k == 1860));
    }
}
#[test]
fn q41_reject_unknown_image_drift_identity_and_bad_watts_before_writes() {
    for case in 0..6 {
        let (b, e, cpu) = q41_fixture(if case == 0 {
            [5, 1, 255, 10]
        } else {
            [5, 0, 255, 10]
        });
        let gpu = match case {
            1 => GpuPower::Dynamic(4),
            2 => GpuPower::Dynamic(26),
            3 => {
                b.fault.set("gpu-moved");
                GpuPower::Base
            }
            4 => {
                b.put(1861, 0);
                GpuPower::Super
            }
            5 => {
                b.fault.set("dc");
                GpuPower::Base
            }
            _ => GpuPower::Super,
        };
        assert!(matches!(
            tuning::apply(&b, e, cpu, None, None, CpuThermal::Keep, None, gpu),
            Err(TuningFailure::Rejected(_))
        ));
        assert!(b.log.borrow().is_empty());
    }
}
#[test]
fn q41_consumed_trigger_pulse_is_not_a_drift_in_persistent_bits() {
    for v in [0, 16] {
        let (b, mut e, cpu) = q41_fixture([5, 0, 255, 0]);
        e.mode.0[4] = 32;
        b.put(1895, v);
        let result = tuning::apply(
            &b,
            e,
            cpu,
            None,
            None,
            CpuThermal::Keep,
            None,
            GpuPower::Super,
        );
        if v == 0 {
            result.unwrap()
        } else {
            assert!(matches!(result, Err(TuningFailure::Rejected(_))));
            assert!(b.log.borrow().is_empty());
        }
    }
}
#[test]
fn q41_dc_balances_even_when_external_change_blocks_db_release() {
    let (b, e, cpu) = q41_fixture([7, 0, 255, 12]);
    tuning::apply(
        &b,
        e,
        cpu,
        None,
        None,
        CpuThermal::Keep,
        None,
        GpuPower::Super,
    )
    .unwrap();
    b.put(1862, 11);
    b.fault.set("dc");
    assert!(tuning::standard(&b, 1, None).is_err());
    assert_eq!(image(&b), [7, 0, 255, 11]);
    assert_eq!(b.read(1798), Some(64));
    assert_eq!(b.read(1873), Some(64));
    assert!(b.owner.get().is_some());
}
#[test]
fn q41_uncertain_exchange_stops_chain_and_unplug_exits_without_replay() {
    for initial in [[0; 4], [0, 0, 255, 0], [2, 0, 255, 25], [7, 0, 255, 12]] {
        let (b, e, cpu) = q41_fixture(initial);
        b.fault.set("gpu-write");
        assert_eq!(
            tuning::apply(
                &b,
                e,
                cpu,
                None,
                None,
                CpuThermal::Keep,
                None,
                GpuPower::Dynamic(10)
            ),
            Err(TuningFailure::Unknown {
                stage: TuningStage::Gpu,
                cooling_confirmed: true
            })
        );
        assert_eq!(b.log.borrow().last(), Some(&(1873, 64)));
        assert!(!b.log.borrow().iter().any(|&(k, _)| k == 1895));
        b.fault.set("dc");
        tuning::standard(&b, 1, None).unwrap();
        assert_eq!(image(&b), [5, 0, 255, 0]);
        assert_eq!(b.read(1873), Some(64));
        assert!(b.owner.get().is_none());
    }
}

#[test]
fn q40_seed_order_keep_cold_ram_and_trigger() {
    for (pl, expected) in [
        ([0; 3], vec![1923, 1924, 1925, 1923, 1924, 1925]),
        ([20, 30, 60], vec![1925, 1924, 1923]),
    ] {
        let (b, e, cpu) = q40_fixture(pl);
        b.fault.set("latch");
        tuning::apply(
            &b,
            e,
            cpu,
            None,
            None,
            CpuThermal::Keep,
            Some(Thermal::Offset(100)),
            openme_protocol::GpuPower::Keep,
        )
        .unwrap();
        let keys: Vec<_> = b.log.borrow().iter().map(|v| v.0).collect();
        assert_eq!(
            keys.iter()
                .copied()
                .filter(|k| (1923..=1925).contains(k))
                .collect::<Vec<_>>(),
            expected
        );
        assert!(!keys
            .iter()
            .any(|k| matches!(*k,1859..=1862|1873|1926|1990|3840..=3935)));
        assert_eq!(b.read(1927), Some(129));
        assert_eq!(b.read(1895), Some(0));
        assert_eq!(b.read(1830), Some(128));
        assert_eq!(b.read(1831), Some(64));
    }
}
#[test]
fn q40_preflight_fails_closed() {
    for i in 0..6 {
        let (b, mut e, cpu) = q40_fixture(if i == 1 { [0, 50, 90] } else { [0; 3] });
        match i {
            0 => {
                e.mode.0[1] = 0;
                b.put(1873, 0);
            }
            2 => b.put(3890, 9),
            3 => {
                b.values.borrow_mut().remove(&1989);
            }
            4 => b.put(1895, 8),
            _ => (),
        }
        let enc = (i != 5).then_some(Thermal::Offset(100));
        assert!(matches!(
            tuning::apply(
                &b,
                e,
                cpu,
                None,
                None,
                CpuThermal::Keep,
                enc,
                openme_protocol::GpuPower::Keep
            ),
            Err(TuningFailure::Rejected(_))
        ));
        assert!(b.log.borrow().is_empty());
    }
}
#[test]
fn q40_target_factory_curve_and_restore() {
    for index in 0..3 {
        let (b, mut e, mut cpu) = q40_fixture([50, 60, 100]);
        e.mode.0[8] = 4;
        b.put(1990, 4);
        cpu.step_ms = 12700;
        let thermal = [
            CpuThermal::Target(80),
            CpuThermal::Target(100),
            CpuThermal::Factory,
        ][index]
            .clone();
        tuning::apply(
            &b,
            e,
            cpu,
            Some(&[7; 96]),
            Some(&[8; 96]),
            thermal,
            Some(Thermal::Offset(100)),
            openme_protocol::GpuPower::Keep,
        )
        .unwrap();
        assert_eq!(b.read(1926), Some([148, 128, 10][index]));
        assert_eq!(b.read(1927), Some(255));
        let target = [index as u8 + 10; 96];
        tuning::standard(&b, index, Some(&target)).unwrap();
        assert!((3840..3936).all(|k| b.read(k) == Some(target[0])));
        assert_eq!(b.read(1989), Some(8));
        assert_eq!(b.read(1927), Some(0x83));
        assert_eq!(b.read(1830), Some(0));
        assert_eq!(b.read(1831), Some(0));
        assert_eq!(
            b.log
                .borrow()
                .iter()
                .filter(|e| e.0 == 1990)
                .map(|e| e.1)
                .collect::<Vec<_>>(),
            [0, 4, 0, 4]
        );
        b.log.borrow_mut().clear();
        tuning::standard(&b, 1, None).unwrap();
        assert!(!b
            .log
            .borrow()
            .iter()
            .any(|e| matches!(e.0, 1990 | 3840..=3935)));
        b.values.borrow_mut().remove(&1989);
        assert!(tuning::standard(&b, 2, None).is_err());
    }
}

#[test]
fn q40_read_loss_after_each_write_has_one_emergency_path() {
    struct Loss {
        bank: Fake,
        after: usize,
        fail_cooling: bool,
    }
    impl Bank for Loss {
        fn authorized(&self) -> bool {
            self.bank.log.borrow().len() < self.after
        }
        fn emergency_authorized(&self) -> bool {
            true
        }
        fn read(&self, key: u16) -> Option<u8> {
            if key != 1873 && self.bank.log.borrow().len() == self.after {
                return None;
            }
            self.bank.read(key)
        }
        fn exchange(&self, k: u16, old: u8, new: u8) -> bool {
            let ok = self.bank.exchange(k, old, new);
            ok && !(k == 1873 && self.fail_cooling)
        }
    }
    let (b, e, cpu) = q40_fixture([0; 3]);
    let apply = |b: &Loss| {
        tuning::apply(
            b,
            e,
            cpu,
            None,
            None,
            CpuThermal::Target(95),
            Some(Thermal::Offset(100)),
            openme_protocol::GpuPower::Keep,
        )
    };
    let normal = Loss {
        bank: b,
        after: usize::MAX,
        fail_cooling: false,
    };
    apply(&normal).unwrap();
    let count = normal
        .bank
        .log
        .borrow()
        .iter()
        .position(|v| v.0 == 1895)
        .unwrap()
        + 1;
    for after in 1..=count {
        for fail_cooling in [false, true] {
            let b = Loss {
                bank: q40_fixture([0; 3]).0,
                after,
                fail_cooling,
            };
            assert!(
                matches!(apply(&b), Err(TuningFailure::Unknown {cooling_confirmed, ..}) if cooling_confirmed != fail_cooling)
            );
            let log = b.bank.log.borrow();
            assert_eq!(log.len(), after + 1);
            assert_eq!(log.last(), Some(&(1873, 0x50)));
        }
    }
}

#[test]
fn q40_guard_restores_override_before_keep_and_preserves_unrelated_bits() {
    let (b, mut e, cpu) = q40_fixture([40, 60, 100]);
    for (i, v) in [(6, 65), (7, 136), (8, 4), (4, 0x99), (1, 0x50)] {
        e.mode.0[i] = v;
        b.put(crate::board::ModeEvidence::KEYS[i], v);
    }
    tuning::apply(
        &b,
        e,
        cpu,
        None,
        Some(&[9; 96]),
        CpuThermal::Keep,
        None,
        openme_protocol::GpuPower::Keep,
    )
    .unwrap();
    assert_eq!(b.read(1895), Some(0xb1));
    assert_eq!(b.read(1873), Some(0x50));
    assert_eq!(b.read(1989), Some(8));
    assert_eq!(b.read(1990), Some(4));
    assert!((3840..3936).all(|k| b.read(k) == Some(9)));
}

fn gm6_curve() -> [u8; 96] {
    let mut t = [0; 96];
    for row in t.chunks_exact_mut(48) {
        for i in 1..16 {
            let up = 25 + 5 * i as u8;
            row[i] = up;
            row[16 + i] = up - if up <= 55 { 8 } else { 5 };
            row[32 + i] = (i as u8 * 14).min(200);
        }
    }
    crate::board::fans::encode(t)
}

#[test]
fn q50_mixed_wake_image_requires_fresh_turbo_before_custom() {
    use crate::board::{fans, ModeEvidence};
    let (mut b, mut e, cpu) = q40_fixture([0; 3]);
    b.compatible = true;
    let image = ModeEvidence([0, 160, 16, 0, 0, 0, 65, 0, 0, 128, 64]);
    assert!(image.mixed_custom() && !image.classic_turbo() && image.startup(true).is_none());
    for (key, v) in ModeEvidence::KEYS.into_iter().zip(image.0) {
        b.put(key, v);
    }
    tuning::standard(&b, 2, None).unwrap();
    e.mode = ModeEvidence(ModeEvidence::KEYS.map(|k| b.read(k).unwrap()));
    assert!(e.mode.classic_turbo());
    let curve = gm6_curve();
    tuning::apply(
        &b,
        e,
        cpu,
        Some(&curve),
        Some(&fans::defaults()[2]),
        CpuThermal::Keep,
        Some(Thermal::Offset(100)),
        openme_protocol::GpuPower::Keep,
    )
    .unwrap();
    assert_eq!(
        ModeEvidence(ModeEvidence::KEYS.map(|k| b.read(k).unwrap())).startup(true),
        Some(3)
    );
    assert!((0..96).all(|i| b.read(3840 + i as u16) == Some(curve[i])));
}

#[test]
fn q40_gm6_cold_apply_then_restore_all_modes() {
    use crate::board::{fans, ModeEvidence};
    let defaults = fans::defaults();
    assert_eq!(&defaults[0][93..], &[110, 110, 160]);
    assert_eq!(&defaults[1][93..], &[160; 3]);
    assert_eq!(&defaults[2][93..], &[180; 3]);
    let curve = gm6_curve();
    assert_eq!(&curve[93..], &[200; 3]);
    for ap in [0, 128] {
        let (mut b, mut e, cpu) = q40_fixture([0; 3]);
        b.compatible = true;
        e.mode = ModeEvidence([ap, 0, 16, 0, 128, 0, 64, 0, 0, 0, 0]);
        for (key, v) in ModeEvidence::KEYS.into_iter().zip(e.mode.0) {
            b.put(key, v);
        }
        assert!(fans::ready(e.mode, &e.fans));
        tuning::standard(&b, 2, None).unwrap();
        assert!(!b
            .log
            .borrow()
            .iter()
            .any(|p| matches!(p.0, 1990 | 3840..=3935)));
        e.mode = ModeEvidence(ModeEvidence::KEYS.map(|k| b.read(k).unwrap()));
        assert!(e.mode.classic_turbo());
        tuning::apply(
            &b,
            e,
            cpu,
            Some(&curve),
            Some(&defaults[2]),
            CpuThermal::Keep,
            Some(Thermal::Offset(100)),
            openme_protocol::GpuPower::Keep,
        )
        .unwrap();
        let writes = b.log.borrow().clone();
        let commit = writes.iter().position(|v| *v == (1990, 4)).unwrap();
        assert!(writes
            .iter()
            .enumerate()
            .all(|(i, (k, _))| !matches!(*k, 3840..=3935) || i < commit));
        assert_eq!(writes.iter().filter(|p| p.0 == 1990).count(), 1);
        assert!(!writes.iter().any(|p| matches!(p.0, 1859..=1862)));
        assert!(fans::ready(
            ModeEvidence(ModeEvidence::KEYS.map(|k| b.read(k).unwrap())),
            &curve
        ));
        assert!((0..96).all(|i| b.read(3840 + i as u16) == Some(curve[i])));
        for n in [1, 0, 2] {
            tuning::standard(&b, n, None).unwrap();
            assert_eq!(b.read(1989), Some(0));
            assert_eq!(b.read(1990), Some(4));
            assert!((0..96).all(|i| b.read(3840 + i as u16) == Some(defaults[n][i])));
        }
    }
}

#[test]
fn q40_gm6_reject_drift_boost_or_partial_image_and_stop_on_fault() {
    let defaults = crate::board::fans::defaults();
    for scenario in 0..6 {
        let (mut b, mut e, cpu) = q40_fixture([40, 60, 100]);
        b.compatible = scenario != 0;
        let mut curve = gm6_curve();
        match scenario {
            0 => (),
            1 => {
                e.fans[2] = 33;
                b.put(3842, 33);
            }
            2 => {
                e.mode.0[1] |= 64;
                b.put(1873, e.mode.0[1]);
            }
            3 => {
                curve[95] = 0;
            }
            4 => b.put(1990, 4),
            _ => b.fault.set("ambiguous"),
        }
        let r = tuning::apply(
            &b,
            e,
            cpu,
            Some(&curve),
            Some(&defaults[2]),
            CpuThermal::Keep,
            None,
            openme_protocol::GpuPower::Keep,
        );
        if scenario == 5 {
            assert!(matches!(
                r,
                Err(TuningFailure::Unknown {
                    cooling_confirmed: true,
                    ..
                })
            ));
            assert_eq!(b.read(1990), Some(0));
            assert_eq!(b.log.borrow().last().unwrap().0, 1873);
        } else {
            assert!(matches!(r, Err(TuningFailure::Rejected(_))));
            assert!(b.log.borrow().is_empty());
        }
    }
}

#[test]
fn q74c_preset_without_factory_tables_never_touches_ram_or_gpu() {
    for latch in [0, 4] {
        for n in 0..3 {
            let b = Fake::default();
            let m = ModeEvidence([129, 0x40, 0, 131, 0, 0, 64, 8, latch, 0, 0]);
            for (k, v) in ModeEvidence::KEYS.into_iter().zip(m.0) {
                b.put(k, v);
            }
            tuning::family_preset(&b, n, m, None).unwrap();
            assert_eq!(
                ModeEvidence(ModeEvidence::KEYS.map(|k| b.read(k).unwrap())).startup(true),
                Some(n)
            );
            assert_eq!(b.read(ADDR_FAN_BOOST_CLAMP).unwrap() & 0x40, 0x40);
            assert!(b
                .log
                .borrow()
                .iter()
                .all(|(k, _)| ModeEvidence::KEYS[..8].contains(k)));
            assert_eq!(b.read(1990), Some(latch));
        }
    }
    for i in 0..14 {
        let b = Fake::default();
        let mut m = ModeEvidence([129, 0x10, 16, 131, 0, 0, 64, 8, 0, 0, 0]);
        if i == 11 {
            m.0[1] = 0xa0;
        }
        if i == 12 {
            m.0[6] = 65;
            m.0[7] = 128;
            m.0[8] = 4;
        }
        if i == 13 {
            b.fault.set("swapped");
        }
        for (j, k) in ModeEvidence::KEYS.into_iter().enumerate() {
            b.put(k, m.0[j] ^ u8::from(j == i));
        }
        assert!(tuning::family_preset(&b, 1, m, None).is_err());
        assert!(b.log.borrow().is_empty());
    }
}
#[test]
fn q74c_cpu_keep_factory_returns_to_all_three_presets() {
    for n in 0..3 {
        let (b, e, cpu) = q40_fixture([45, 70, 105]);
        tuning::apply(
            &b,
            e,
            cpu,
            None,
            None,
            openme_protocol::CpuThermal::Keep,
            None,
            openme_protocol::GpuPower::Keep,
        )
        .unwrap();
        let read = || ModeEvidence(ModeEvidence::KEYS.map(|k| b.read(k).unwrap()));
        assert_eq!(read().startup(true), Some(3));
        assert_eq!(&read().0[9..], &[0x80, 0x40]);
        tuning::family_preset(&b, n, read(), None).unwrap();
        assert_eq!(read().startup(true), Some(n));
        assert_eq!(&read().0[9..], &[0, 0]);
        assert!(b
            .log
            .borrow()
            .iter()
            .all(|(k, _)| !matches!(*k, 1990 | 3840..=3935)));
    }
}
#[test]
fn q74c_white_requires_support_preserves_bits_and_verifies_trigger() {
    for raw in [0, 0xff, 0x20, 0x40, 0x81] {
        assert_eq!(rgb::white_level(raw), None);
    }
    for target in 0..3 {
        let b = Fake::default();
        b.put(ADDR_BACKLIGHT_WHITE, 0x2d);
        b.put(ADDR_TRIGGER_BYTE, 0x80);
        assert!(rgb::white(&b, 0, target).is_err());
        assert!(b.log.borrow().is_empty());
        rgb::white(&b, 1, target).unwrap();
        assert_eq!(
            rgb::white_level(b.read(ADDR_BACKLIGHT_WHITE).unwrap()),
            Some(target)
        );
        assert_eq!(b.read(ADDR_BACKLIGHT_WHITE).unwrap() & 0x0d, 0x0d);
        assert!(b
            .log
            .borrow()
            .iter()
            .all(|(k, _)| matches!(*k, ADDR_TRIGGER_BYTE | ADDR_BACKLIGHT_WHITE)));
    }
    for fault in ["shared", "disconnect", "swapped"] {
        let b = Fake::default();
        b.put(ADDR_BACKLIGHT_WHITE, 0x23);
        b.put(ADDR_TRIGGER_BYTE, 0x80);
        b.fault.set(fault);
        assert!(rgb::white(&b, 0, 2).is_err());
    }
}

use super::*;
use crate::board::ModeEvidence;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
};

#[derive(Default)]
struct Fake {
    owner: Cell<Option<tuning::OwnedGpu>>,
    compatible: bool,
    family_gpu: bool,
    values: RefCell<BTreeMap<u16, u8>>,
    log: RefCell<Vec<(u16, u8)>>,
    fault: Cell<&'static str>,
}
fn transition(b: &Fake, index: usize, table: Option<&[u8; 96]>) -> Checked<()> {
    let mode = ModeEvidence(ModeEvidence::KEYS.map(|k| b.read(k).unwrap_or(255)));
    tuning::preset(b, index, mode, table)
}

impl Fake {
    fn put(&self, k: u16, n: u8) {
        self.values.borrow_mut().insert(k, n);
    }
}
impl Bank for Fake {
    fn mark_factory_load(&self, _table: &[u8; 96]) -> bool {
        self.fault.get() != "origin-failed"
    }
    fn gpu_ac(&self) -> bool {
        self.authorized() && self.fault.get() != "dc"
    }
    fn gpu_device(&self, id: u64, _: bool) -> bool {
        (self.compatible || self.family_gpu) && id == 42 && self.fault.get() != "gpu-moved"
    }
    fn owned_gpu(&self) -> Option<tuning::OwnedGpu> {
        self.owner.get()
    }
    fn track_gpu(&self, v: Option<tuning::OwnedGpu>) {
        self.owner.set(v)
    }
    fn firmware_fans(&self) -> bool {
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
        if k == ADDR_CUSTOM_MODE && new == 64 {
            let count = log.iter().filter(|(key, _)| *key == k).count();
            match self.fault.get() {
                "always-lock" => {
                    self.put(k, 65);
                    return true;
                }
                "twice" if count < 3 => {
                    self.put(k, 65);
                    return true;
                }
                _ => (),
            }
        }
        if k == ADDR_TRIGGER_BYTE {
            match self.fault.get() {
                "twice" | "always-lock" => self.put(ADDR_CUSTOM_MODE, 65),
                "lost-slot" => self.put(ADDR_CUSTOM_MODE, 255),
                "invalid-slot" => self.put(ADDR_CUSTOM_MODE, 0),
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
fn overlay_failure_compensates_original_guid_independently() {
    thread_local! {static GUID:Cell<u128>=const{Cell::new(42)}}
    let b = Fake::default();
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
    let msg = overlay(&b, (|| None, |_| panic!()), 2);
    assert!(msg.contains("未联动"));
}

#[test]
fn office_pulses_can_clear_once_but_never_assert_other_bits() {
    let b = preset_bank(ModeEvidence([1, 0, 0, 0, 0, 0, 64, 0, 0, 0, 0]));
    b.fault.set("office_clear");
    transition(&b, 0, None).unwrap();
    assert_eq!(b.read(1895), Some(0));
    assert_eq!(b.read(1115), Some(0));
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
            limits: limits[..7].try_into().unwrap(),
            office_balance: [0; 6],
            turbo_tcc: Some(limits[7]),
            power: 1,
            fans: Some([0; 96]),
            device: None,
            gpu: Some([0; 4]),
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
    e.gpu = Some(image);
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
        transition(&b, mode, None).unwrap();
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
        transition(&b, mode, None).unwrap();
        assert_eq!(b.read(ADDR_CUSTOM_MODE), Some(64));
        assert_eq!(factory.map(|k| b.read(k).unwrap()), original);
        assert!(!b.log.borrow().iter().any(|(k, _)| factory.contains(k)));
        assert!(b.owner.get().is_none());
        assert_eq!(
            image(&b),
            if mode == 0 {
                [5, 0, 255, 0]
            } else {
                e.gpu.unwrap()
            }
        );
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
        let curve = dual_fixture();
        tuning::apply(
            &b,
            e,
            cpu,
            Some(&curve),
            None,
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
        transition(&b, mode, None).unwrap();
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
        [2, 0, 255, 4],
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
        transition(&b, 1, None).unwrap();
        assert_eq!(Some(image(&b)), e.gpu);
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
    assert!(transition(&b, 1, None).is_err());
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
        transition(&b, 1, None).unwrap();
        assert_eq!(image(&b), [5, 0, 255, 0]);
        assert_eq!(b.read(1873), Some(64));
        assert!(b.owner.get().is_none());
    }
}

#[test]
fn q40_seed_order_keep_cold_ram_and_trigger() {
    for (pl, expected) in [
        ([0; 3], vec![1925, 1924, 1923, 1923, 1924, 1925]),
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
            2 => b.put(1959, 9),
            3 => {
                b.values.borrow_mut().remove(&1989);
            }
            4 => b.put(1895, 8),
            5 => {
                e.limits[3] |= 128;
                b.put(1926, e.limits[3]);
            }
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
fn r31_custom_fan_tail_and_byte_exact_factory_restore() {
    let points = crate::commands::curve([10, 20, 30, 40, 50, 60, 80, 100]);
    let custom = crate::session::dual_curve(&points, &points).unwrap();
    assert_eq!(&custom[93..], &[200; 3]);
    assert_eq!(&custom[45..48], &[171, 200, 200]);
    for tail in [[180; 3], [200; 3], [175, 185, 195]] {
        let (b, mut e, cpu) = q40_fixture([50, 60, 100]);
        let mut original = dual_fixture();
        for row in original.chunks_exact_mut(48) {
            for v in &mut row[32..] {
                *v = (*v).min(160);
            }
        }
        original[93..].copy_from_slice(&tail);
        assert!(crate::board::factory_shape(&original));
        for (i, &v) in original.iter().enumerate() {
            b.put(3840 + i as u16, v);
        }
        e.fans = Some(original);
        e.mode.0[8] = 4;
        b.put(1990, 4);
        tuning::apply(
            &b,
            e,
            cpu,
            Some(&custom),
            Some(&original),
            CpuThermal::Keep,
            None,
            GpuPower::Keep,
        )
        .unwrap();
        assert!((0..96).all(|i| b.read(3840 + i as u16) == Some(custom[i])));
        transition(&b, 1, Some(&original)).unwrap();
        assert!((0..96).all(|i| b.read(3840 + i as u16) == Some(original[i])));
        assert!(!b.log.borrow().contains(&(3935, 0)));
    }
}

#[test]
fn r31_fan_zero_control_is_never_a_target_or_reversible_preimage() {
    let (b, mut e, cpu) = q40_fixture([50, 60, 100]);
    let points = crate::commands::curve([10, 20, 30, 40, 50, 60, 80, 100]);
    let curve = crate::session::dual_curve(&points, &points).unwrap();
    b.put(3935, 180);
    b.put(1990, 4);
    e.mode.0[8] = 4;
    let mut original = [0; 96];
    original[95] = 180;
    e.fans = Some(original);
    let mut invalid = curve;
    invalid[95] = 0;
    assert!(tuning::apply(
        &b,
        e,
        cpu,
        Some(&invalid),
        Some(&original),
        CpuThermal::Keep,
        None,
        GpuPower::Keep
    )
    .is_err());
    assert!(!b
        .log
        .borrow()
        .iter()
        .any(|(k, _)| matches!(*k, 1990 | 3840..=3935)));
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
            Some(&dual_fixture()),
            Some(&dual_fixture()),
            thermal,
            Some(Thermal::Offset(100)),
            openme_protocol::GpuPower::Keep,
        )
        .unwrap();
        assert_eq!(b.read(1926), Some([148, 128, 10][index]));
        assert_eq!(b.read(1927), Some(255));
        let mut target = dual_fixture();
        target[33] = 10 + index as u8;
        transition(&b, index, Some(&target)).unwrap();
        assert!((0..96).all(|i| b.read(3840 + i as u16) == Some(target[i])));
        assert_eq!(b.read(1989), Some(8));
        assert_eq!(b.read(1927), Some(if index == 2 { 0 } else { 0x83 }));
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
        transition(&b, 1, None).unwrap();
        assert!(!b
            .log
            .borrow()
            .iter()
            .any(|e| matches!(e.0, 1990 | 3840..=3935)));
        b.values.borrow_mut().remove(&1989);
        assert!(transition(&b, 2, None).is_err());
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
        Some(&dual_fixture()),
        CpuThermal::Keep,
        None,
        openme_protocol::GpuPower::Keep,
    )
    .unwrap();
    assert_eq!(b.read(1895), Some(0xb1));
    assert_eq!(b.read(1873), Some(0x50));
    assert_eq!(b.read(1989), Some(8));
    assert_eq!(b.read(1990), Some(4));
    assert!((0..96).all(|i| b.read(3840 + i as u16) == Some(dual_fixture()[i])));
}

fn dual_fixture() -> [u8; 96] {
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
fn r33_jiguang_cold_custom_applies_ranged_power_with_or_without_a_curve() {
    let curve = dual_fixture();
    for fans in [None, Some(&curve)] {
        let (b, mut e, cpu) = q41_fixture([0; 4]);
        e.mode = ModeEvidence([1, 16, 16, 0, 16, 0, 64, 0, 0, 8, 128]);
        e.office_balance = [45, 45, 145, 75, 85, 145];
        e.limits = [0, 0, 0, 0, 145, 155, 145];
        e.turbo_tcc = Some(5);
        for (k, v) in ModeEvidence::KEYS.into_iter().zip(e.mode.0) {
            b.put(k, v);
        }
        for (k, v) in [1923, 1924, 1925, 1926, 1959, 1960, 1961]
            .into_iter()
            .zip(e.limits)
        {
            b.put(k, v);
        }
        b.put(2010, 5);
        let gpu = GpuPower::Ranged {
            floor: 50,
            maximum: 100,
            allowance: 15,
            base: 100,
            boost: 15,
            super_perf: false,
        };
        let apply = || {
            tuning::apply(
                &b,
                e,
                cpu,
                fans,
                None,
                CpuThermal::Factory,
                Some(Thermal::Offset(100)),
                gpu,
            )
        };
        for fault in ["gpu-moved", "dc"] {
            b.fault.set(fault);
            assert!(matches!(apply(), Err(TuningFailure::Rejected(_))));
            assert!(b.log.borrow().is_empty());
        }
        b.fault.set("");
        apply().unwrap();
        assert_eq!(b.read(1798), Some(65));
        assert_eq!(image(&b), [7, 50, 255, 15]);
        assert_eq!(
            [1959, 1960, 1961].map(|k| b.read(k).unwrap()),
            [145, 155, 145]
        );
        assert!(b.log.borrow().contains(&(1925, 175)));
        assert_eq!(b.read(1990), Some(if fans.is_some() { 4 } else { 0 }));
        assert_eq!(
            b.log
                .borrow()
                .iter()
                .any(|(k, _)| matches!(*k, 3840..=3935)),
            fans.is_some()
        );
        assert!(b
            .log
            .borrow()
            .iter()
            .all(|(k, _)| !matches!(*k, 1959..=1961)));
    }
}

#[test]
fn v71_firmware_bank_cold_apply_then_restore_all_modes() {
    use crate::board::{fans, ModeEvidence};
    let curve = dual_fixture();
    assert_eq!(&curve[93..], &[200; 3]);
    for ap in [0, 128] {
        let (mut b, mut e, cpu) = q40_fixture([0; 3]);
        b.compatible = true;
        e.mode = ModeEvidence([ap, 0, 16, 0, 128, 0, 64, 0, 0, 0, 0]);
        for (key, v) in ModeEvidence::KEYS.into_iter().zip(e.mode.0) {
            b.put(key, v);
        }
        assert!(fans::ready(e.mode, e.fans.as_ref().unwrap()));
        transition(&b, 2, None).unwrap();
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
            None,
            CpuThermal::Keep,
            Some(Thermal::Offset(100)),
            openme_protocol::GpuPower::Keep,
        )
        .unwrap();
        let writes = b.log.borrow().clone();
        let commit = writes.iter().position(|v| *v == (1990, 4)).unwrap();
        let slot = writes.iter().position(|v| *v == (1798, 65)).unwrap();
        let pulse = writes[..slot]
            .iter()
            .rposition(|v| v.0 == ADDR_TRIGGER_BYTE)
            .unwrap();
        assert!(writes[..pulse].iter().any(|v| v.0 == ADDR_CUSTOM_PL1) && slot < commit);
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
        e.mode = ModeEvidence(ModeEvidence::KEYS.map(|k| b.read(k).unwrap()));
        e.limits[..3].copy_from_slice(&[60, 80, 120]);
        e.fans = Some(curve);
        b.log.borrow_mut().clear();
        tuning::apply(
            &b,
            e,
            cpu,
            Some(&curve),
            None,
            CpuThermal::Keep,
            None,
            GpuPower::Keep,
        )
        .unwrap();
        assert!(!b.log.borrow().iter().any(|v| v.0 == ADDR_CUSTOM_MODE));
        for n in [1, 0, 2] {
            b.log.borrow_mut().clear();
            transition(&b, n, None).unwrap();
            assert!(!b
                .log
                .borrow()
                .iter()
                .any(|(k, _)| matches!(*k, 1990 | 3840..=3935)));
            assert_eq!(b.read(1989), Some(0));
            assert_eq!(b.read(1990), Some(4));
            assert!((0..96).all(|i| b.read(3840 + i as u16) == Some(curve[i])));
        }
    }
}

#[test]
fn v71_firmware_bank_reject_drift_boost_or_partial_image_and_stop_on_fault() {
    for scenario in 0..6 {
        let (mut b, mut e, cpu) = q40_fixture([40, 60, 100]);
        b.compatible = scenario != 0;
        let mut curve = dual_fixture();
        match scenario {
            0 => (),
            1 => {
                e.fans.as_mut().unwrap()[2] = 33;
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
            None,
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

const S009: ModeEvidence = ModeEvidence([1, 16, 0, 0, 0, 0, 255, 32, 4, 0, 136]);
const S010: ModeEvidence = ModeEvidence([1, 0, 0, 0, 0, 0, 65, 0, 4, 0, 8]);

fn preset_bank(image: ModeEvidence) -> Fake {
    let b = Fake::default();
    for (k, v) in ModeEvidence::KEYS.into_iter().zip(image.0) {
        b.put(k, v);
    }
    b
}

#[test]
fn v71_presets_preserve_shared_bits_and_never_write_absent_slot() {
    for mut m in [
        S009,
        S010,
        ModeEvidence([4, 0, 0, 0, 0, 0, 64, 0, 0, 8, 128]),
    ] {
        m.0[1] |= 0x43;
        m.0[2] |= 0xe1;
        m.0[4] = 0x97;
        for n in 0..3 {
            let bank = preset_bank(m);
            tuning::preset(&bank, n, m, None).unwrap();
            let post = ModeEvidence(ModeEvidence::KEYS.map(|k| bank.read(k).unwrap()));
            assert_eq!(post.startup(true), Some(n));
            assert_eq!(post.0[1] & 0x4f, 0x43);
            assert_eq!(post.0[2] & 0xe1, 0xe1);
            assert_eq!(post.0[4] & !0x28, 0x97);
            assert_eq!(post.0[3], if n == 2 { 0 } else { 0x83 });
            assert_eq!(post.0[7], m.0[7]);
            let log = bank.log.borrow();
            if !m.custom_slot() {
                assert!(!log.iter().any(|v| v.0 == 1798));
                assert_eq!(post.0[6], 255);
            }
            if m.0[6] == 65 {
                assert!(
                    log.iter().position(|v| v.0 == 1895).unwrap()
                        < log.iter().position(|v| v.0 == 1798).unwrap()
                );
            }
        }
    }
}
#[test]
fn v71_unknown_drift_and_supply_loss_fail_before_writes() {
    for i in [0, 1, 2, 4, 7, 8] {
        let mut bad = S010;
        bad.0[i] = 255;
        let b = preset_bank(bad);
        assert!(tuning::preset(&b, 0, bad, None).is_err());
        assert!(b.log.borrow().is_empty());
    }
    let b = preset_bank(S010);
    b.put(1873, 16);
    assert!(tuning::preset(&b, 1, S010, None).is_err());
    assert!(b.log.borrow().is_empty());
    b.fault.set("battery");
    assert!(transition(&b, 2, None).is_err());
    assert!(b.log.borrow().is_empty());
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
            tuning::preset(&b, n, m, None).unwrap();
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
            m.0[1] = 0x30;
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
        assert!(tuning::preset(&b, 1, m, None).is_err());
        if i == 12 {
            assert_eq!(b.log.borrow().last(), Some(&(1873, 0x50)));
        } else {
            assert!(b.log.borrow().is_empty());
        }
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
        tuning::preset(&b, n, read(), None).unwrap();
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

#[test]
fn r29_cpu_seed_uses_safe_custom_peak_without_touching_factory_or_fan_ram() {
    for (thermal, request, source, final_tcc) in [
        (None, CpuThermal::Keep, 0, 10),
        (Some(Thermal::Literal), CpuThermal::Target(90), 95, 218),
        (Some(Thermal::Literal), CpuThermal::Factory, 95, 95),
        (Some(Thermal::Offset(100)), CpuThermal::Target(90), 10, 138),
    ] {
        let (b, mut e, cpu) = q40_fixture([0; 3]);
        e.fans = None;
        b.values.borrow_mut().remove(&3840);
        e.limits[4..].copy_from_slice(&[145, 155, 145]);
        e.turbo_tcc = thermal.map(|_| source);
        if thermal.is_some() {
            b.put(2010, source);
        } else {
            b.values.borrow_mut().remove(&2010);
        }
        for (key, v) in [1959, 1960, 1961]
            .into_iter()
            .zip(e.limits[4..].iter().copied())
        {
            b.put(key, v);
        }
        tuning::apply(&b, e, cpu, None, None, request, thermal, GpuPower::Keep).unwrap();
        assert!(b.log.borrow().contains(&(1925, 175)));
        assert_eq!(b.read(1961), Some(145));
        assert_eq!(b.read(1926), Some(final_tcc));
        assert!(!b
            .log
            .borrow()
            .iter()
            .any(|(k, _)| matches!(*k,1990|3840..=3935|1959..=1961)));
    }
}

#[test]
fn r29_configurable_gpu_orders_handshake_and_restores_full_offset() {
    for (before, after) in [
        ([0; 4], [5, 60, 255, 0]),
        ([7, 28, 255, 8], [7, 28, 255, 8]),
    ] {
        let (mut b, e, cpu) = q41_fixture(before);
        b.compatible = false;
        b.family_gpu = true;
        let plan = GpuPower::Ranged {
            floor: 55,
            maximum: 115,
            allowance: 25,
            base: 95,
            boost: 15,
            super_perf: false,
        };
        tuning::apply(&b, e, cpu, None, None, CpuThermal::Keep, None, plan).unwrap();
        assert_eq!(image(&b), [7, 40, 255, 15]);
        let sequence: Vec<_> = b
            .log
            .borrow()
            .iter()
            .copied()
            .filter(|(k, _)| (1859..=1862).contains(k))
            .collect();
        assert_eq!(sequence.first(), Some(&(1859, 5)));
        assert!(sequence.ends_with(&[(1860, 40), (1862, 15), (1859, 7)]));
        let mode = ModeEvidence(ModeEvidence::KEYS.map(|k| b.read(k).unwrap()));
        let mut stale = mode;
        stale.0[9] ^= 8;
        let count = b.log.borrow().len();
        assert!(tuning::preset(&b, 1, stale, None).is_err());
        assert_eq!(b.log.borrow().len(), count);
        tuning::preset(&b, 1, mode, None).unwrap();
        assert_eq!(image(&b), after);
        assert!(b.owner.get().is_none());
    }
}

#[test]
fn r29_missing_origin_record_falls_back_to_cooling_before_ram_write() {
    let mode = ModeEvidence([129, 16, 16, 131, 0, 0, 65, 128, 4, 128, 64]);
    let bank = Fake::default();
    for (k, v) in ModeEvidence::KEYS.into_iter().zip(mode.0) {
        bank.put(k, v);
    }
    for k in 3840..3936 {
        bank.put(k, 17);
    }
    bank.fault.set("origin-failed");
    assert_eq!(
        tuning::preset(&bank, 1, mode, Some(&dual_fixture())),
        Err(MANUAL)
    );
    assert_eq!(*bank.log.borrow(), vec![(1873, 0x50)]);
}

#[test]
fn v71_recheck_the_slot_after_trigger_without_replaying_the_mode() {
    for (fault, success, clears) in [
        ("twice", true, 3),
        ("always-lock", false, 3),
        ("lost-slot", false, 0),
        ("invalid-slot", false, 0),
    ] {
        let mut m = S010;
        m.0[6] = 64;
        let b = preset_bank(m);
        b.fault.set(fault);
        assert_eq!(tuning::preset(&b, 1, m, None).is_ok(), success);
        let log = b.log.borrow();
        assert_eq!(log.iter().filter(|v| v.0 == ADDR_TRIGGER_BYTE).count(), 1);
        assert_eq!(
            log.iter().filter(|v| v.0 == ADDR_CUSTOM_MODE).count(),
            clears
        );
        if !success {
            assert_ne!(b.read(ADDR_FAN_BOOST_CLAMP).unwrap() & 64, 0);
        }
    }
}

#[test]
fn r33_chain_reapply_keeps_first_gpu_image_and_never_claims_foreign_state() {
    let original = [7, 28, 255, 8];
    let (b, mut e, cpu) = q41_fixture(original);
    let plan = |base| GpuPower::Ranged {
        floor: 55,
        maximum: 115,
        allowance: 25,
        base,
        boost: 15,
        super_perf: false,
    };
    let apply = |e, gpu| tuning::apply(&b, e, cpu, None, None, CpuThermal::Keep, None, gpu);
    apply(e, plan(95)).unwrap();
    e.mode = ModeEvidence(ModeEvidence::KEYS.map(|k| b.read(k).unwrap()));
    e.gpu = Some(image(&b));
    e.limits[..3].copy_from_slice(&[60, 80, 120]);
    let count = b.log.borrow().len();
    b.put(1860, 42);
    assert!(matches!(
        apply(e, plan(90)),
        Err(crate::driver::TuningFailure::Rejected("显卡功耗归属未确认"))
    ));
    b.put(1860, 40);
    assert_eq!(b.log.borrow().len(), count);
    let owner = b.owner.get().unwrap();
    let mut pending = serde_json::to_value(owner).unwrap();
    pending["pending"][1] = 41.into();
    b.owner.set(Some(serde_json::from_value(pending).unwrap()));
    assert!(apply(e, plan(90)).is_err());
    assert!(apply(e, GpuPower::Keep).is_err());
    b.owner.set(Some(owner));
    assert_eq!(b.log.borrow().len(), count);
    apply(e, GpuPower::Keep).unwrap();
    assert_eq!(image(&b), [7, 40, 255, 15]);
    e.mode = ModeEvidence(ModeEvidence::KEYS.map(|k| b.read(k).unwrap()));
    apply(e, plan(90)).unwrap();
    assert_eq!(image(&b), [7, 35, 255, 15]);
    assert!(!b.log.borrow()[count..]
        .iter()
        .any(|&(k, _)| k == 1873 || k == 1798));
    transition(&b, 1, None).unwrap();
    assert_eq!(image(&b), original);
}

#[test]
fn r33_chain_isolated_refusal_reports_cooling_without_claiming_apply() {
    for lost in [false, true] {
        let (b, mut e, cpu) = q41_fixture([0; 4]);
        e.mode.0[6] = 65;
        e.mode.0[7] |= 128;
        b.put(1798, 65);
        b.put(1989, e.mode.0[7]);
        if lost {
            b.fault.set("lost");
        }
        let failure = tuning::apply(
            &b,
            e,
            cpu,
            None,
            None,
            CpuThermal::Keep,
            None,
            GpuPower::Keep,
        )
        .unwrap_err();
        assert!(
            matches!(failure,TuningFailure::Protected { cooling_confirmed, .. } if cooling_confirmed != lost)
        );
        assert_eq!(b.log.borrow().len(), usize::from(!lost));
        if !lost {
            assert_eq!(b.log.borrow()[0], (1873, 0x50));
        }
    }
}

#[test]
fn r33_chain_office_entry_and_wide_updates_preserve_boost_and_original() {
    for super_perf in [false, true] {
        let (b, mut e, cpu) = q41_fixture([0; 4]);
        e.mode.0[1] = 0xe2;
        b.put(1873, 0xe2);
        let plan = |base| GpuPower::Ranged {
            floor: 50,
            maximum: 100,
            allowance: 15,
            base,
            boost: 15,
            super_perf,
        };
        for base in [100, 95] {
            let count = b.log.borrow().len();
            tuning::apply(&b, e, cpu, None, None, CpuThermal::Keep, None, plan(base)).unwrap();
            assert_eq!(b.read(1873), Some(if super_perf { 0x52 } else { 0x42 }));
            if base == 95 {
                assert!(!b.log.borrow()[count..].iter().any(|v| v.0 == 1873));
            }
            e.mode = ModeEvidence(ModeEvidence::KEYS.map(|k| b.read(k).unwrap()));
            e.gpu = Some(image(&b));
            e.limits[..3].copy_from_slice(&[60, 80, 120]);
            assert_eq!(
                b.owner
                    .get()
                    .unwrap()
                    .observed_plan(42, image(&b), e.mode.0[1] & 16 != 0),
                Some(plan(base))
            );
        }
        transition(&b, 1, None).unwrap();
        assert_eq!(image(&b), [5, 50, 255, 0]);
    }
}
#[test]
fn r33_chain_recovery_refusal_distinguishes_cooling_from_no_write() {
    let b = Fake::default();
    b.put(1873, 0x10);
    assert!(matches!(
        tuning::recovery_refusal(&b, false, "test"),
        TuningFailure::Rejected(_)
    ));
    assert!(b.log.borrow().is_empty());
    assert!(matches!(
        tuning::recovery_refusal(&b, true, "test"),
        TuningFailure::Protected {
            cooling_confirmed: true,
            ..
        }
    ));
    assert_eq!(*b.log.borrow(), [(1873, 0x50)]);
    b.fault.set("lost");
    assert!(matches!(
        tuning::recovery_refusal(&b, true, "test"),
        TuningFailure::Protected {
            cooling_confirmed: false,
            ..
        }
    ));
}

#[test]
fn r33_chain_unowned_power_binds_only_after_factory_then_restores_first_image() {
    let original = [7, 28, 255, 8];
    let (b, mut e, cpu) = q41_fixture(original);
    let plan = GpuPower::Ranged {
        floor: 55,
        maximum: 115,
        allowance: 25,
        base: 95,
        boost: 15,
        super_perf: false,
    };
    let apply = |e, gpu| tuning::apply(&b, e, cpu, None, None, CpuThermal::Keep, None, gpu);
    let mode = || ModeEvidence(ModeEvidence::KEYS.map(|k| b.read(k).unwrap()));
    e.gpu = None;
    e.device = None;
    apply(e, GpuPower::Keep).unwrap();
    e.mode = mode();
    e.limits[..3].copy_from_slice(&[60, 80, 120]);
    assert_eq!(e.mode.startup(true), Some(3));
    apply(e, GpuPower::Keep).unwrap();
    assert!(b.owner.get().is_none());
    e.mode = mode();
    e.gpu = Some(image(&b));
    e.device = Some(42);
    let before = b.log.borrow().len();
    assert!(matches!(
        apply(e, plan),
        Err(crate::driver::TuningFailure::Rejected("显卡功耗归属未确认"))
    ));
    assert_eq!(b.log.borrow().len(), before);
    transition(&b, 2, None).unwrap();
    e.mode = mode();
    e.gpu = Some(image(&b));
    assert!(e.mode.classic_turbo());
    assert_eq!(e.gpu, Some(original));
    apply(e, plan).unwrap();
    assert_eq!(image(&b), [7, 40, 255, 15]);
    transition(&b, 1, None).unwrap();
    assert_eq!(image(&b), original);
}

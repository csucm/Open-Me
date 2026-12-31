//! OS actions are supplied by the resident host. No OS or EC handles cross IPC.
use super::*;
use openme_protocol::{PowerCommand, PowerSnapshot};
pub trait Switches {
    fn state(&self, i: usize) -> Option<bool>;
    fn set(&self, i: usize, on: bool) -> bool;
    fn camera(&self) -> Option<(String, bool)>;
    fn enable_camera(&self, id: &str) -> bool;
    fn power(&self, link: bool) -> Option<PowerSnapshot>;
    fn activate(&self, id: &str, expected: &str) -> bool;
    fn active_is(&self, _id: &str) -> bool {
        false
    }
    fn index(&self, _id: &str, _key: openme_protocol::PolicyKey, _ac: bool) -> Option<u32> {
        None
    }
    fn write_index(
        &self,
        _id: &str,
        _key: openme_protocol::PolicyKey,
        _ac: bool,
        _value: u32,
    ) -> bool {
        false
    }
}

pub(super) fn read_power(os: &dyn Switches, link: bool) -> PowerSnapshot {
    sleep::read(os, link).unwrap_or_else(|| PowerSnapshot::system(vec![], String::new(), link))
}

pub(super) fn plans(os: &dyn Switches, op: &PowerCommand, link: bool) -> Checked<PowerSnapshot> {
    let read = || sleep::read(os, link);
    match op {
        PowerCommand::SelectPowerPlan { scheme, expected } => {
            let before = read()
                .filter(|p| op.allowed(p))
                .ok_or("电源方案已变化，请刷新列表")?;
            if scheme == expected {
                return Ok(before);
            }
            if !os.activate(scheme, expected) {
                return Err("未能确认方案切换，请刷新列表");
            }
            read()
                .filter(|p| op.confirmed(p))
                .ok_or("电源方案回读不符，请刷新列表")
        }
        _ => Err("不支持的电源策略"),
    }
}

pub(super) use super::supply::permits_mode as supply_ok;
pub(super) fn startup_target(n: usize, ac: Option<bool>, allow: bool) -> usize {
    if n != 0 && ac == Some(false) && !allow {
        1
    } else {
        n
    }
}

fn field(i: usize, support: u8) -> Option<(u16, u8)> {
    match i {
        0 => Some((ec::ADDR_BATTERY_PROTECTION_MODE, 8)),
        2 => Some((ec::ADDR_FN_LOCK, 16)),
        3 => Some((ec::ADDR_CAMERA_CUTOFF, ec::CAMERA_CUTOFF_BITMASK)),
        6 if support & 128 != 0 => Some((ec::ADDR_FAN_BOOST_CLAMP, 64)),
        _ => None,
    }
}
const _: () = assert!(
    ec::ADDR_BATTERY_PROTECTION_MODE == 0x07a6
        && ec::ADDR_FN_LOCK == 0x074e
        && ec::ADDR_FAN_BOOST_CLAMP == 0x0751
        && !matches!(
            ec::ADDR_CAMERA_CUTOFF,
            0 | 0x0742 | 0x0770 | 0x07c3 | 0x087f
        )
);
fn bit(raw: u8, mask: u8, on: bool) -> u8 {
    if on {
        raw | mask
    } else {
        raw & !mask
    }
}
fn current(os: &dyn Switches, i: usize, raw: u8, mask: u8) -> Option<bool> {
    match i {
        0 => os.state(0),
        3 => Some(os.camera()?.1 && raw & mask == 0),
        _ => Some(raw & mask != 0),
    }
}
fn change(
    os: &dyn Switches,
    i: usize,
    old: bool,
    raw: u8,
    mask: u8,
    cas: impl Fn(u8, u8) -> bool,
) -> bool {
    let on = !old;
    let camera = if i == 3 {
        let Some((id, enabled)) = os.camera() else {
            return false;
        };
        if (enabled && raw & mask == 0) != old {
            return false;
        }
        Some(id)
    } else {
        if current(os, i, raw, mask) != Some(old) {
            return false;
        }
        None
    };
    if i == 0 && !os.set(0, on) {
        return false;
    }
    let new = bit(raw, mask, if i == 3 { !on } else { on });
    if !cas(raw, new) {
        if i == 0 && os.state(0) == Some(on) {
            os.set(0, old);
        }
        return false;
    }
    if let Some(id) = camera {
        if on && !os.enable_camera(&id) {
            if raw != new {
                cas(new, raw);
            }
            return false;
        }
    }
    i != 0 || os.state(0) == Some(on)
}

pub(super) fn observed_gpu_image() -> Option<[u8; 4]> {
    observed([
        ec::ADDR_DB_CTRL1,
        ec::ADDR_TGP_OFFSET,
        ec::ADDR_DB_FLAG1,
        ec::ADDR_DB_WATTS1,
    ])
}

impl Physical {
    pub(super) fn native_switch(&self) -> bool {
        self.same() && (self.platform.native_identity)(&self.platform.identity)
    }
    pub(super) fn read_switch(&self, i: usize) -> Option<bool> {
        let os = &*self.platform.switches;
        match i {
            0 | 2 | 3 | 6 => {
                let (k, mask) = field(i, self.platform.control[2])?;
                if !self.native_switch() {
                    return None;
                }
                current(os, i, self.read(k)?, mask)
            }
            8 => Some(false),
            _ => os.state(i),
        }
    }
    pub(super) fn change_switch(&self, i: usize, old: bool) -> Checked<()> {
        let os = &*self.platform.switches;
        let confirmed = match i {
            0 | 2 | 3 | 6 => {
                let (k, mask) = field(i, self.platform.control[2]).ok_or("设备不支持该功能")?;
                if matches!(k, 0x07c3 | 0x087f) {
                    return Err("禁止写入此地址");
                }
                if !self.native_switch() {
                    return Err("控制器身份已变化");
                }
                let raw = self.read(k).ok_or("开关状态读取失败")?;
                change(os, i, old, raw, mask, |expected, new| {
                    if !self.native_switch() {
                        return false;
                    }
                    let mut matched = false;
                    let applied = ec::wmi_modify_ec_checked(k, |cur| {
                        matched = cur == expected;
                        if matched {
                            new
                        } else {
                            cur
                        }
                    }) == Some(new)
                        && matched;
                    if applied && self.read(k) == Some(new) && self.same() {
                        return true;
                    }
                    // Never undo an external transition that failed our initial CAS.
                    if i == 3
                        && matched
                        && new & mask == 0
                        && expected != new
                        && self.native_switch()
                    {
                        let _ =
                            ec::wmi_modify_ec_checked(k, |v| if v == new { expected } else { v });
                    }
                    false
                })
            }
            1 | 4 | 7 => os.state(i) == Some(old) && os.set(i, !old) && os.state(i) == Some(!old),
            8 => !old && os.set(8, true),
            _ => false,
        };
        confirmed
            .then_some(())
            .ok_or("开关状态变化或回读未确认，请检查设备")
    }
    pub(super) fn restore_supply(&self, n: usize) -> bool {
        supply_ok(
            n,
            self.battery_performance,
            (self.platform.ac_online)(),
            self.read(0x07cc),
        )
    }
    pub(super) fn temporary_office(
        &mut self,
        s: &Snapshot,
        row: Option<&crate::storage::CustomRestore>,
    ) -> Checked<()> {
        if !self.automatic_factory()
            || !self.platform.native_modes
            || !self.native_switch()
            || self.owns_clocks()
        {
            return Err("sleep transition unavailable");
        }
        let current = (self.platform.current_mode)().ok_or("sleep mode unavailable")?;
        if current.startup(true) != Some(s.mode)
            || (s.mode == 3 && !self.live_targets(s, row, Some(current)).1)
            || (self.platform.current_mode)().map(ModeEvidence::masks) != Some(current.masks())
        {
            return Err("sleep target changed");
        }
        // Leave the Windows power overlay and saved mode alone. No wake-only
        // relaxation of device ownership applies before the system suspends.
        self.restoring = Some(0);
        let result = crate::boundary(std::panic::AssertUnwindSafe(|| self.control(0, false)));
        self.restoring = None;
        result?;
        if !self.native_switch()
            || !(self.platform.current_mode)()
                .is_some_and(|m| m.classify(true) == super::mode::Mode::Factory(0))
        {
            return Err("sleep office unconfirmed");
        }
        Ok(())
    }
    pub(super) fn check_wake(
        &mut self,
        s: &Snapshot,
        row: Option<&crate::storage::CustomRestore>,
    ) -> Checked<crate::driver::WakeCheck> {
        use super::mode::Mode;
        use crate::driver::WakeCheck;
        if !self.automatic_factory() {
            // An observed variant can invalidate automatic table restoration
            // without invalidating a main mode the firmware already retained.
            // This branch is read-only and never seeds or replays a mode.
            if s.turbo_submode.supported
                && !s.turbo_submode.pending
                && !s.mode_pending
                && s.mode <= 2
                && !self.platform.turbo.selection_blocked()
                && !self.owns_clocks()
                && self.native_switch()
                && self.restore_supply(s.mode)
                && (self.platform.capture)(&self.platform, None)
                    .is_some_and(|image| image.mode.classify(true) == Mode::Factory(s.mode))
                && self.native_switch()
            {
                return Ok(WakeCheck::Standard(s.mode));
            }
            return Err("wake target needs complete factory history");
        }
        let ac = (self.platform.ac_online)().ok_or("wake supply unknown")?;
        let n = startup_target(s.mode, Some(ac), self.battery_performance);
        let current = (self.platform.current_mode)().ok_or("wake mode unavailable")?;
        if !self.platform.native_modes
            || !self.native_switch()
            || !self.restore_supply(n)
            || (self.platform.ac_online)() != Some(ac)
            || (self.platform.current_mode)().map(ModeEvidence::masks) != Some(current.masks())
            || current.startup(true).is_none()
        {
            return Err("wake device or mode unconfirmed");
        }
        // Firmware may have discarded our DB handshake. Retire only a
        // verified reset on the same GPU, never adopt a third-party target.
        if let Some(owner) = self.owned_gpu.get() {
            if let (Some((id, _)), Some(image)) =
                ((self.platform.device_state)(), observed_gpu_image())
            {
                if owner.reset_on_wake(id, image)
                    && self.gpu_device(id, true)
                    && observed_gpu_image() == Some(image)
                {
                    self.owned_gpu.set(None);
                }
            }
        }
        if n == 3 {
            let row = row.ok_or("no confirmed custom transaction")?;
            let matched = current.startup(true) == Some(3)
                && self.live_targets(s, Some(row), Some(current)).1;
            return Ok(WakeCheck::Custom { matched });
        }
        if current.classify(true) != Mode::Factory(n) || self.owned_gpu.get().is_some() {
            let link = s.power.supply[2].enabled == Some(true);
            self.restoring = Some(n);
            let write = crate::boundary(std::panic::AssertUnwindSafe(|| self.control(n, link)));
            self.restoring = None;
            write?;
            if !self.native_switch()
                || !self.restore_supply(n)
                || !(self.platform.current_mode)()
                    .is_some_and(|m| m.classify(true) == Mode::Factory(n))
            {
                return Err("wake readback mismatch");
            }
        }
        if self.owns_clocks() {
            self.release_clocks(false)?;
        }
        Ok(WakeCheck::Standard(n))
    }
    pub(super) fn initial_custom_live(&self) -> bool {
        let p = &self.platform;
        p.native_modes
            && p.initial_mode.and_then(|mode| mode.startup(true)) == Some(3)
            && self.native_switch()
            && (p.current_mode)() == p.initial_mode
    }
    pub(super) fn initialize(
        &mut self,
        s: &mut Snapshot,
    ) -> (
        Option<crate::storage::CustomRestore>,
        bool,
        Option<crate::storage::CustomRestore>,
    ) {
        let local = self.store.committed();
        let link = local.as_ref().is_some_and(|v| v.performance_link);
        s.power = read_power(&*self.platform.switches, link);
        let live_custom = self
            .platform
            .initial_mode
            .and_then(|mode| mode.startup(true))
            == Some(3);
        if self.initial_custom_live() {
            self.observe_owners(s, false);
        }
        let restored = if self.platform.native_modes && (self.automatic_factory() || live_custom) {
            self.restore_at_startup(s, link)
        } else {
            (None, false, None)
        };
        if !s.declarative {
            supply::refresh(self, &mut s.power);
        }
        if s.mode_unknown() {
            self.platform.native_modes = false;
        }
        // Local resident policy, independent of the current Windows scheme.
        if self.automatic_factory() && self.platform.native_modes && self.native_switch() {
            s.power.supply[3].supported = true;
            s.power.supply[3].enabled = Some(local.is_some_and(|v| v.sleep_office));
        }
        for i in 0..9 {
            if i == 5 {
                s.toggle_caps[i] = true;
                continue;
            }
            // Fan boost shares the EC mode clamp. Keep the live value read-only.
            let value = self.read_switch(i);
            s.toggle_caps[i] = value.is_some() && !(i == 6 && s.mode_unknown());
            s.toggles[i] = value.unwrap_or(false);
        }
        self.read_turbo(s);
        if restored.1
            && s.mode == 2
            && s.options.restore_mode
            && self.automatic_factory()
            && self.platform.native_modes
            && s.turbo_submode.saved.is_some()
        {
            let saved = s.turbo_submode.saved;
            self.settle_turbo(s, saved, false);
        }
        restored
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openme_protocol::Scheme;
    use std::cell::Cell;
    #[derive(Default)]
    struct Fake {
        touch: Cell<bool>,
        camera: Option<(String, bool)>,
        plan: Cell<bool>,
        writes: Cell<usize>,
        drift: bool,
        unreadable: bool,
    }
    impl Switches for Fake {
        fn state(&self, i: usize) -> Option<bool> {
            (i == 0).then_some(self.touch.get())
        }
        fn set(&self, i: usize, on: bool) -> bool {
            assert_eq!(i, 0);
            self.touch.set(on);
            true
        }
        fn camera(&self) -> Option<(String, bool)> {
            self.camera.clone()
        }
        fn enable_camera(&self, id: &str) -> bool {
            assert_eq!(id, "unique");
            false
        }
        fn active_is(&self, id: &str) -> bool {
            id == if self.plan.get() {
                "performance"
            } else {
                "balanced"
            }
        }
        fn power(&self, link: bool) -> Option<PowerSnapshot> {
            if self.unreadable {
                return None;
            }
            let id = if self.plan.get() {
                Scheme::Performance
            } else {
                Scheme::Balanced
            };
            Some(PowerSnapshot::system(
                Scheme::ALL.map(Scheme::plan).into(),
                id.id().into(),
                link,
            ))
        }
        fn activate(&self, id: &str, expected: &str) -> bool {
            self.writes.set(self.writes.get() + 1);
            assert_eq!(expected, "balanced");
            assert_eq!(id, "performance");
            self.plan.set(!self.drift);
            true
        }
    }
    #[test]
    fn q68_missing_windows_scheme_never_fabricates_an_active_plan() {
        let os = Fake {
            unreadable: true,
            ..Default::default()
        };
        let power = read_power(&os, true);
        assert!(power.valid_system() && power.plans.is_empty() && power.active_plan.is_empty());
        assert_eq!(power.supply[2].enabled, Some(true));
        assert!(power.sleep.iter().all(|row| !row.supported));
        assert_eq!(os.writes.get(), 0);
    }

    #[test]
    fn scheme_selection_requires_fresh_evidence_and_readback() {
        let op = PowerCommand::SelectPowerPlan {
            scheme: "performance".into(),
            expected: "balanced".into(),
        };
        let os = Fake::default();
        os.plan.set(true);
        assert!(plans(&os, &op, false).is_err());
        assert_eq!(os.writes.get(), 0);
        os.plan.set(false);
        assert!(plans(&os, &op, true).unwrap().supply[2].enabled.unwrap());
        assert_eq!(os.writes.get(), 1);
        let bad = Fake {
            drift: true,
            ..Default::default()
        };
        assert!(plans(&bad, &op, false).is_err());
        assert_eq!(bad.writes.get(), 1);
    }
    #[test]
    fn q48_power_matrix() {
        for n in 0..=3 {
            assert_eq!(
                startup_target(n, Some(false), false),
                if n == 0 { 0 } else { 1 }
            );
            assert_eq!(startup_target(n, Some(true), false), n);
            assert_eq!(startup_target(n, Some(false), true), n);
            assert_eq!(supply_ok(n, false, Some(false), Some(0)), n < 2);
            assert!(supply_ok(n, true, Some(false), Some(0)));
            for (ac, p) in [
                (None, Some(0)),
                (Some(false), None),
                (Some(false), Some(255)),
                (Some(true), Some(6)),
            ] {
                assert_eq!(supply_ok(n, true, ac, p), n < 2 && p == Some(6));
            }
        }
    }
    #[test]
    fn restore_policy_only_permits_proven_targets() {
        for n in 0..=2 {
            let ok = |enabled, standard, current, saved, allow, ac, p| {
                super::super::mode::decide(
                    enabled,
                    standard,
                    saved,
                    super::super::mode::Mode::Factory(current),
                    supply_ok(n, allow, ac, p),
                    true,
                )
                .is_ok()
            };
            assert!(!ok(false, true, 3, Some(n), true, Some(true), Some(0)));
            assert!(!ok(true, false, 3, Some(n), true, Some(true), Some(0)));
            assert!(!ok(true, true, n, Some(n), true, Some(true), Some(0)));
            assert_eq!(
                ok(true, true, 3, Some(n), false, Some(false), Some(0)),
                n < 2
            );
            assert_eq!(
                ok(true, true, 3, Some(n), false, Some(true), Some(6)),
                n < 2
            );
            assert!(!ok(true, true, 3, Some(n), true, None, None));
            for p in [0, 1, 63] {
                assert!(ok(true, true, 3, Some(n), false, Some(true), Some(p)))
            }
        }
        for x in [None, Some(3)] {
            assert!(super::super::mode::decide(
                true,
                true,
                x,
                super::super::mode::Mode::Factory(0),
                true,
                true
            )
            .is_err())
        }
    }
    #[test]
    fn quick_bits_preserve_unrelated_fields_and_reject_drift() {
        let os = Fake::default();
        assert!(field(6, 0x7f).is_none());
        for (i, k, m) in [(0, 0x07a6, 8), (2, 0x074e, 16), (6, 0x0751, 64)] {
            assert_eq!(field(i, 128), Some((k, m)));
            for raw in 0..=255 {
                let old = raw & m != 0;
                os.touch.set(old);
                assert!(!change(&os, i, !old, raw, m, |_, _| panic!()));
                assert!(!change(&os, i, old, raw, m, |_, _| false));
                if i == 0 {
                    assert_eq!(os.touch.get(), old)
                }
                assert!(change(&os, i, old, raw, m, |prior, new| prior == raw
                    && new == raw ^ m));
            }
        }
    }
    #[test]
    fn camera_requires_single_identity_and_restores_cutoff_on_failure() {
        let os = Fake::default();
        assert!(!change(&os, 3, false, 8, 8, |_, _| panic!()));
        let os = Fake {
            camera: Some(("unique".into(), false)),
            ..os
        };
        let cell = Cell::new(0x58);
        assert!(!change(&os, 3, false, 0x58, 8, |prior, new| {
            assert_eq!(cell.replace(new), prior);
            true
        }));
        assert_eq!(cell.get(), 0x58);
        let os = Fake {
            camera: Some(("unique".into(), true)),
            ..os
        };
        assert!(change(&os, 3, true, 0x50, 8, |a, b| a == 0x50 && b == 0x58));
    }
}

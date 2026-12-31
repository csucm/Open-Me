//! Native supply switches share bytes with unrelated mode and lighting controls.
use super::{control, ec, Bank, Physical};
use control::tuning::Indicator;
use openme_protocol::{PolicyKey, PowerSnapshot};

/// Windows provides the line state. A zero EC report carries no contradictory
/// information. A USB-C source alone is not a high-power adapter grant.
pub fn consistent(ac: bool, power: u8) -> bool {
    power != 255 && (power & 0x3f == 0 || ac)
}
pub fn permits_mode(n: usize, battery: bool, ac: Option<bool>, power: Option<u8>) -> bool {
    let (Some(ac), Some(power)) = (ac, power) else {
        return false;
    };
    n <= 3
        && consistent(ac, power)
        && (n < 2
            || if ac {
                power & 0x3e == 0 || power & 1 != 0
            } else {
                battery
            })
}

#[test]
fn v71_line_state_is_not_a_performance_grant() {
    for p in 0..=255 {
        for ac in [true, false] {
            let compatible = p != 255 && (p & 0x3f == 0 || ac);
            assert_eq!(consistent(ac, p), compatible);
            for n in 0..=3 {
                for allow in [true, false] {
                    assert_eq!(
                        permits_mode(n, allow, Some(ac), Some(p)),
                        compatible && (n < 2 || if ac { p & 62 == 0 || p & 1 != 0 } else { allow })
                    );
                    assert!(!permits_mode(n, allow, None, Some(p)));
                    assert!(!permits_mode(n, allow, Some(ac), None));
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Field {
    Usb,
    Recovery,
    ModeWhite(Indicator),
}
impl Field {
    fn address(self) -> u16 {
        match self {
            Self::Usb => ec::ADDR_TRIGGER_BYTE,
            Self::Recovery => ec::ADDR_AC_RECOVERY,
            Self::ModeWhite(field) => field.address(),
        }
    }
    fn mask(self) -> u8 {
        match self {
            Self::Usb => 0x10,
            Self::Recovery => 0x08,
            Self::ModeWhite(field) => field.mask(),
        }
    }
}
const _: () = assert!(ec::ADDR_TRIGGER_BYTE == 0x0767 && ec::ADDR_AC_RECOVERY == 0x0726);

trait Supply {
    fn native(&self) -> bool;
    fn sample(&self, field: Field) -> Option<u8>;
    fn modify(&self, field: Field, edit: impl FnOnce(u8) -> u8) -> Option<u8>;
}
impl Supply for Physical {
    fn native(&self) -> bool {
        self.native_switch()
    }
    fn sample(&self, field: Field) -> Option<u8> {
        self.read(field.address())
    }
    fn modify(&self, field: Field, edit: impl FnOnce(u8) -> u8) -> Option<u8> {
        ec::wmi_modify_ec_checked(field.address(), edit)
    }
}

// A missing register affects one row. An identity failure invalidates both.
fn read(io: &impl Supply, field: Field) -> Result<Option<u8>, ()> {
    if !io.native() {
        return Err(());
    }
    let value = io.sample(field);
    io.native().then_some(value).ok_or(())
}

pub(super) fn refresh(io: &Physical, power: &mut PowerSnapshot) {
    project(io, power);
}

fn project(io: &impl Supply, power: &mut PowerSnapshot) {
    let fields = [Field::Usb, Field::Recovery];
    let values = read(io, fields[0])
        .and_then(|usb| read(io, fields[1]).map(|recovery| [usb, recovery]))
        .unwrap_or([None; 2]);
    for ((row, field), value) in power.supply.iter_mut().zip(fields).zip(values) {
        row.enabled = value.map(|raw| raw & field.mask() != 0);
        row.supported = row.enabled.is_some();
    }
}

pub(super) fn set(io: &Physical, key: PolicyKey, enabled: bool) -> Option<bool> {
    write(io, key, enabled)
}

fn write(io: &impl Supply, key: PolicyKey, enabled: bool) -> Option<bool> {
    let field = match key {
        PolicyKey::Usb => Field::Usb,
        PolicyKey::Recovery => Field::Recovery,
        _ => return None,
    };
    let old = read(io, field).ok()??;
    if (old & field.mask() != 0) == enabled {
        return None;
    }
    toggle(io, field, old)
}

pub(super) fn toggle_indicator(io: &Physical, field: Indicator, old: u8) -> bool {
    toggle(io, Field::ModeWhite(field), old).is_some()
}

fn toggle(io: &impl Supply, field: Field, old: u8) -> Option<bool> {
    if !io.native() {
        return None;
    }
    let target = old ^ field.mask();
    // The checked driver skips a write when the closure returns its input.
    // Compare all eight bits here, including a pending mode pulse.
    let mut matched = false;
    let written = io.modify(field, |current| {
        matched = current == old;
        if matched {
            target
        } else {
            current
        }
    });
    if !io.native() || !matched || written != Some(target) {
        return None;
    }
    let actual = read(io, field).ok()??;
    control::observed(field.address(), target, actual).then_some(actual & field.mask() != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[derive(Default)]
    struct Fake {
        bytes: Cell<[u8; 2]>,
        checks: Cell<usize>,
        fail_at: usize,
        missing: Option<usize>,
        cas_drift: u8,
        after_drift: u8,
        fail_write: bool,
        fail_readback: bool,
        calls: Cell<usize>,
        writes: Cell<usize>,
    }
    fn slot(field: Field) -> usize {
        match field.address() {
            ec::ADDR_TRIGGER_BYTE | ec::ADDR_CAMERA_CUTOFF => 0,
            ec::ADDR_AC_RECOVERY => 1,
            _ => panic!("unexpected shared register"),
        }
    }
    impl Supply for Fake {
        fn native(&self) -> bool {
            self.checks.set(self.checks.get() + 1);
            self.checks.get() != self.fail_at
        }
        fn sample(&self, field: Field) -> Option<u8> {
            let i = slot(field);
            if self.missing == Some(i) || (self.fail_readback && self.calls.get() > 0) {
                return None;
            }
            Some(self.bytes.get()[i])
        }
        fn modify(&self, field: Field, edit: impl FnOnce(u8) -> u8) -> Option<u8> {
            self.calls.set(self.calls.get() + 1);
            let mut bytes = self.bytes.get();
            let i = slot(field);
            let current = bytes[i] ^ self.cas_drift;
            let target = edit(current);
            if target != current {
                self.writes.set(self.writes.get() + 1);
                if self.fail_write {
                    return None;
                }
                bytes[i] = target ^ self.after_drift;
                self.bytes.set(bytes);
            }
            Some(target)
        }
    }

    #[test]
    fn q68_native_read_is_independent_per_row_and_fails_closed_on_identity_loss() {
        for missing in [None, Some(0), Some(1)] {
            let io = Fake {
                missing,
                ..Default::default()
            };
            io.bytes.set([0x10, 0xf7]);
            let mut power = PowerSnapshot::default();
            project(&io, &mut power);
            assert_eq!(
                power.supply[0].enabled,
                (missing != Some(0)).then_some(true)
            );
            assert_eq!(
                power.supply[1].enabled,
                (missing != Some(1)).then_some(false)
            );
            assert!(power.valid_system());
            assert_eq!(io.checks.get(), 4);
        }
        for fail_at in 1..=4 {
            let io = Fake {
                fail_at,
                ..Default::default()
            };
            let mut power = PowerSnapshot::default();
            project(&io, &mut power);
            assert!(power.supply[..2]
                .iter()
                .all(|p| !p.supported && p.enabled.is_none()));
        }
    }

    #[test]
    fn mode_white_only_toggles_one_bit_with_exact_cas_and_readback() {
        for (field, address, mask) in [
            (Indicator::Recovery, 1830, 0x80),
            (Indicator::Camera, 1831, 0x40),
        ] {
            let field = Field::ModeWhite(field);
            assert_eq!(field.address(), address);
            let i = usize::from(address == 1830);
            for old in 0..=u8::MAX {
                let io = Fake::default();
                io.bytes.set([old; 2]);
                assert_eq!(toggle(&io, field, old), Some(old & mask == 0));
                assert_eq!(io.bytes.get()[i], old ^ mask);
                assert_eq!(io.bytes.get()[1 - i], old);
                assert_eq!(io.writes.get(), 1);
            }
            for bit in 0..8 {
                let io = Fake {
                    cas_drift: 1 << bit,
                    ..Default::default()
                };
                assert_eq!(toggle(&io, field, 0), None);
                assert_eq!(io.writes.get(), 0);
                let io = Fake {
                    after_drift: 1 << bit,
                    ..Default::default()
                };
                assert_eq!(toggle(&io, field, 0), None);
                assert_eq!(io.writes.get(), 1);
            }
            let io = Fake {
                fail_at: 1,
                ..Default::default()
            };
            assert_eq!(toggle(&io, field, 0), None);
            assert_eq!(io.calls.get(), 0);
        }
    }

    #[test]
    fn q68_supply_preserves_mode_rgb_and_all_recovery_neighbors() {
        for (i, key, mask) in [(0, PolicyKey::Usb, 0x10), (1, PolicyKey::Recovery, 0x08)] {
            for old in 0..=u8::MAX {
                let io = Fake::default();
                io.bytes.set([old; 2]);
                let enabled = old & mask == 0;
                assert_eq!(write(&io, key, enabled), Some(enabled));
                let new = io.bytes.get()[i];
                assert_eq!(new, old ^ mask);
                assert_eq!(io.bytes.get()[1 - i], old);
                if i == 0 {
                    assert_eq!((new & 0x6f, new & 0x80), (old & 0x6f, old & 0x80));
                }
                assert_eq!(io.writes.get(), 1);
            }
        }
    }

    #[test]
    fn q68_supply_cas_is_exact_and_only_usb_pulse_can_clear_after_write() {
        for key in [PolicyKey::Usb, PolicyKey::Recovery] {
            for bit in 0..8 {
                let io = Fake {
                    cas_drift: 1 << bit,
                    ..Default::default()
                };
                assert_eq!(write(&io, key, true), None);
                assert_eq!((io.calls.get(), io.writes.get()), (1, 0));
                for old in [0, 0x20] {
                    let io = Fake {
                        after_drift: 1 << bit,
                        ..Default::default()
                    };
                    io.bytes.set([old; 2]);
                    let accepted = key == PolicyKey::Usb && old == 0x20 && bit == 5;
                    assert_eq!(write(&io, key, true), accepted.then_some(true));
                    assert_eq!(io.calls.get(), 1);
                }
            }
        }
    }

    #[test]
    fn q68_supply_never_retries_or_confirms_missing_evidence() {
        for fail_at in 1..=6 {
            let io = Fake {
                fail_at,
                ..Default::default()
            };
            assert_eq!(write(&io, PolicyKey::Usb, true), None);
            assert_eq!(io.calls.get(), usize::from(fail_at > 3));
        }
        for io in [
            Fake {
                fail_write: true,
                ..Default::default()
            },
            Fake {
                fail_readback: true,
                ..Default::default()
            },
            Fake {
                missing: Some(1),
                ..Default::default()
            },
        ] {
            assert_eq!(write(&io, PolicyKey::Recovery, true), None);
            assert_eq!(io.calls.get(), usize::from(io.missing.is_none()));
        }
        let io = Fake::default();
        assert_eq!(write(&io, PolicyKey::Usb, false), None);
        assert_eq!(write(&io, PolicyKey::Link, true), None);
        assert_eq!(io.calls.get(), 0);
    }
}

//! Foreground native operations with independent write scopes. Never grants
//! automatic restore, clock ownership or GPU power.
use super::*;

pub(super) struct Family<'a> {
    board: &'a Physical,
    target: usize,
    table: bool,
}
impl<'a> Family<'a> {
    pub(super) fn custom(board: &'a Physical, table: bool) -> Self {
        Self {
            board,
            target: 3,
            table,
        }
    }
}
fn permitted_register(key: u16, custom: bool, table: bool) -> bool {
    use ec::*;
    ModeEvidence::KEYS[..8].contains(&key)
        || custom
            && matches!(
                key,
                ADDR_CUSTOM_PL1 | ADDR_CUSTOM_PL2 | ADDR_CUSTOM_PL4 | ADDR_CUSTOM_TCC
            )
        || table && matches!(key, ADDR_FAN_TABLE_LATCH | 3840..=3935)
}
impl Bank for Family<'_> {
    fn authorized(&self) -> bool {
        self.board.platform.family_presets
            && self.board.native_switch()
            && self.board.restore_supply(self.target)
    }
    fn emergency_authorized(&self) -> bool {
        self.board.platform.control[2] & 128 != 0
            && self.board.platform.family_presets
            && self.board.native_switch()
    }
    fn read(&self, key: u16) -> Option<u8> {
        self.board.read(key)
    }
    fn exchange(&self, key: u16, old: u8, new: u8) -> bool {
        permitted_register(key, self.target == 3, self.table) && self.board.exchange(key, old, new)
    }
    fn toggle_indicator(&self, field: control::tuning::Indicator, old: u8) -> bool {
        supply::toggle_indicator(self.board, field, old)
    }
}
impl Physical {
    pub(super) fn factory_control(
        &self,
        index: usize,
        link: bool,
    ) -> Checked<Option<&'static str>> {
        let p = &self.platform;
        let denied = "未确证的机型，已禁止写入";
        if !p.family_presets || !self.native_switch() {
            return Err(denied);
        }
        let current = (p.current_mode)().ok_or(denied)?;
        if index > 2 || self.reset.is_some() || self.owned_gpu.get().is_some() || self.owns_clocks()
        {
            return Err(denied);
        }
        let restore = p
            .factory_modes
            .as_ref()
            .filter(|_| current.0[7] & 128 != 0)
            .map(|t| flatten(&t[index]));
        let bank = Family {
            board: self,
            target: index,
            table: restore.is_some(),
        };
        // Preserve Q64's extra checks where both reference and live factory evidence exist.
        if let (Some(expected), Some(tables), Some(_)) = (
            p.factory_probe,
            p.factory_modes.as_ref(),
            current.factory_index(),
        ) {
            control::tuning::factory_only(&bank, index, current, |n| {
                observed([ec::ADDR_TURBO_PL1, ec::ADDR_TURBO_PL2, ec::ADDR_TURBO_PL4])
                    == Some(expected)
                    && observed(std::array::from_fn(|i| 3840 + i as u16))
                        == Some(flatten(&tables[n]))
                    && (p.current_mode)().and_then(ModeEvidence::factory_index) == Some(n)
            })?;
        } else {
            control::tuning::family_preset(&bank, index, current, restore.as_ref())?;
        }
        let note = link.then(|| control::overlay(&bank, p.overlay, index));
        if note == Some(control::MANUAL) {
            return Err(control::MANUAL);
        }
        Ok(note)
    }
}

pub(super) struct White<'a>(pub(super) &'a Physical);
impl Bank for White<'_> {
    fn authorized(&self) -> bool {
        let p = &self.0.platform;
        !p.single_zone
            && p.control[3] & 4 == 0
            && (p.no_ite)()
            && family::accepts_presets(&p.identity, p.control, p.charge_nvram)
            && self.0.native_switch()
    }
    fn read(&self, key: u16) -> Option<u8> {
        self.0.read(key)
    }
    fn exchange(&self, key: u16, old: u8, new: u8) -> bool {
        matches!(key, ec::ADDR_BACKLIGHT_WHITE | ec::ADDR_TRIGGER_BYTE)
            && self.0.exchange(key, old, new)
    }
}

#[test]
fn q74c_family_register_scope_is_separate() {
    for k in 0..=u16::MAX {
        assert_eq!(
            permitted_register(k, false, false),
            ModeEvidence::KEYS[..8].contains(&k)
        );
        if matches!(
            k,
            0x07c3
                | 0x087f
                | ec::ADDR_DB_CTRL1
                | ec::ADDR_TGP_OFFSET
                | ec::ADDR_DB_WATTS1
                | ec::ADDR_DB_FLAG1
        ) {
            assert!(!permitted_register(k, true, true));
        }
        if matches!(k, 1990 | 3840..=3935) {
            assert!(!permitted_register(k, true, false));
        }
    }
}

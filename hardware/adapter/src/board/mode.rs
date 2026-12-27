//! One complete EC observation. An indicated mode alone never authorizes restore.
use super::ec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModeEvidence(pub [u8; 11]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Latched(usize),
    UnlatchedDefault,
    Custom,
    Ambiguous,
}

impl ModeEvidence {
    pub const KEYS: [u16; 11] = [
        ec::ADDR_AP_OEM_BYTE,
        ec::ADDR_FAN_BOOST_CLAMP,
        ec::ADDR_MODE_INDEX,
        ec::ADDR_FAN_RAMP_RATE,
        ec::ADDR_TRIGGER_BYTE,
        ec::ADDR_TURBO_TRIGGER_1115,
        ec::ADDR_CUSTOM_MODE,
        ec::ADDR_FAN_ISOLATED,
        ec::ADDR_FAN_TABLE_LATCH,
        ec::ADDR_AC_RECOVERY,
        ec::ADDR_CAMERA_CUTOFF,
    ];
    pub(super) fn masks(self) -> [u8; 11] {
        let [a, c, i, r, t, s, u, f, l, x, y] = self.0;
        [
            a & 0x81,
            c & 0xf0,
            i & 0x1e,
            r,
            t & 0x6f,
            s,
            u,
            f,
            l,
            x & 0x80,
            y & 0x40,
        ]
    }
    pub(crate) fn classify(self, standard: bool) -> Mode {
        let [a, c, i, r, t, s, u, f, l, x, y] = self.masks();
        if u & 1 != 0 || x | y != 0 {
            return Mode::Custom;
        }
        if f & !8 != 0 || !matches!(l, 0 | 4) || u != 64 {
            return Mode::Ambiguous;
        }
        if standard
            && f == 0
            && l == 0
            && a == 0
            && c == 0
            && r == 0
            && t == 0
            && u == 0x40
            && s == 0
            && matches!(i, 0 | 16)
        {
            return Mode::UnlatchedDefault;
        }
        match (a & 1, c & 0xb0, i, r, s, t) {
            (1, 0xa0, 0, 0x83, 0 | 1, 0 | 8 | 0x20 | 0x28) => Mode::Latched(0),
            (1, 0, 0, 0x83, 0, 0 | 0x20) => Mode::Latched(1),
            (1, 0x10, 0x10, 0x81, 0, 0 | 0x20) | (1, 0x10, 0x10, 0x83, 0, 0 | 0x20) => {
                Mode::Latched(2)
            }
            _ => Mode::Ambiguous,
        }
    }
    // Startup can present an unlatched device without granting restore or seed.
    // A live custom flag identifies the hardware mode, never a saved preset.
    pub fn startup(self, standard: bool) -> Option<usize> {
        let [a, c, i, r, t, s, u, f, l, _, _] = self.masks();
        if standard
            && u == 65
            && a == 129
            && i == 16
            && s == 0
            && r & 128 != 0
            && matches!(l, 0 | 4)
            && (f & 128 == 0 || l == 4)
        {
            return Some(3);
        }
        if standard
            && matches!(a, 0 | 128)
            && c == 0
            && matches!(i, 0 | 16)
            && r == 0
            && t == 0
            && s == 0
            && u == 64
            && f & !8 == 0
            && l == 0
        {
            return Some(1);
        }
        // An indicator can lag a successful exit. Never use this projection to seed.
        let mut primary = self;
        primary.0[9] &= !128;
        primary.0[10] &= !64;
        primary.projected(standard)
    }
    // A repeated GM6 image with custom indicators but no active OEM latch
    // or ramp is display-only. Keep startup(), classify() and seed gates strict.
    pub fn mixed_custom(self) -> bool {
        self.masks() == [0, 0xa0, 16, 0, 0, 0, 65, 0, 0, 128, 64]
    }
    pub fn factory_index(self) -> Option<usize> {
        match self.classify(true) {
            Mode::Latched(n) if self.0[7] == 0 && self.0[8] == 0 => Some(n),
            _ => None,
        }
    }
    pub fn classic_turbo(self) -> bool {
        self.classify(true) == Mode::Latched(2)
    }
    // A consistent factory clamp/index with the OEM latch and ramp clear.
    // Do not mask away boost, isolation, table or custom ownership flags.
    pub(crate) fn reset_image(self) -> bool {
        matches!(
            self.0,
            [0 | 128, 0x10, 16, 0, 0, 0, 64, 0, 0, 0, 0]
                | [0 | 128, 0xa0, 0, 0, 0, 0, 64, 0, 0, 0, 0]
        )
    }
    pub fn projected(self, standard: bool) -> Option<usize> {
        match self.classify(standard) {
            Mode::Latched(n) => Some(n),
            Mode::UnlatchedDefault => Some(1),
            Mode::Custom | Mode::Ambiguous => None,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RestoreResult {
    Disabled,
    Unsupported,
    NoValidRecord,
    Custom,
    Ambiguous,
    Drift,
    AlreadyMatched,
    DcSkip,
    CustomPending,
    Confirmed,
    Unconfirmed,
}
impl RestoreResult {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Unsupported => "unsupported",
            Self::NoValidRecord => "no_valid_record",
            Self::Custom => "custom",
            Self::Ambiguous => "ambiguous",
            Self::Drift => "drift",
            Self::AlreadyMatched => "already_matched",
            Self::DcSkip => "dc_skip",
            Self::CustomPending => "custom_pending",
            Self::Confirmed => "confirmed",
            Self::Unconfirmed => "unconfirmed",
        }
    }
    pub(super) fn verified(self) -> bool {
        matches!(self, Self::AlreadyMatched | Self::Confirmed)
    }
}
pub(super) fn decide(
    enabled: bool,
    standard: bool,
    saved: Option<usize>,
    observed: Mode,
    supply: bool,
    stable: bool,
) -> Result<usize, RestoreResult> {
    if !enabled {
        return Err(RestoreResult::Disabled);
    }
    if !standard {
        return Err(RestoreResult::Unsupported);
    }
    let n = saved
        .filter(|&v| v <= 2)
        .ok_or(RestoreResult::NoValidRecord)?;
    match observed {
        Mode::Custom => Err(RestoreResult::Custom),
        Mode::Ambiguous => Err(RestoreResult::Ambiguous),
        _ if !stable => Err(RestoreResult::Drift),
        Mode::Latched(m) if n == m => Err(RestoreResult::AlreadyMatched),
        _ if !supply => Err(RestoreResult::DcSkip),
        _ => Ok(n),
    }
}
// Private to the resident. Never infer the target from a reset signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ResetPermit {
    pub image: ModeEvidence,
    pub target: usize,
    pub ac: bool,
    pub power: u8,
}
impl ResetPermit {
    pub(super) fn issue(
        enabled: bool,
        standard: bool,
        target: Option<usize>,
        before: Option<ModeEvidence>,
        second: Option<ModeEvidence>,
        supply: (Option<bool>, Option<u8>),
        battery_performance: bool,
    ) -> Result<Self, RestoreResult> {
        use RestoreResult::*;
        if !enabled {
            return Err(Disabled);
        }
        if !standard {
            return Err(Unsupported);
        }
        let target = target.filter(|n| *n <= 3).ok_or(NoValidRecord)?;
        let image = before.filter(|e| e.reset_image()).ok_or(Ambiguous)?;
        if second != before {
            return Err(Drift);
        }
        let (Some(ac), Some(power @ 0..=254)) = supply else {
            return Err(DcSkip);
        };
        if (ac && power & 62 != 0 && power & 1 == 0) || (!ac && target >= 2 && !battery_performance)
        {
            return Err(DcSkip);
        }
        Ok(Self {
            image,
            target,
            ac,
            power,
        })
    }
}
pub(super) fn settled(ok: bool, after: Mode, n: usize) -> RestoreResult {
    if ok && after == Mode::Latched(n) {
        RestoreResult::Confirmed
    } else {
        RestoreResult::Unconfirmed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const BOOT: ModeEvidence = ModeEvidence([0, 0, 16, 0, 0, 0, 64, 0, 0, 0, 32]);
    const RESET: ModeEvidence = ModeEvidence([0, 16, 16, 0, 0, 0, 64, 0, 0, 0, 0]);
    #[test]
    fn q61_unknown_name_does_not_discard_a_safe_saved_target() {
        assert_eq!(RESET.startup(true), None);
        let permit = |enabled, standard, target, before, second, supply| {
            ResetPermit::issue(enabled, standard, target, before, second, supply, false)
        };
        let raw = Some(RESET);
        let ac = (Some(true), Some(1));
        for raw in [
            [0, 0xa0, 0, 0, 0, 0, 64, 0, 0, 0, 0],
            [128, 0x10, 16, 0, 0, 0, 64, 0, 0, 0, 0],
        ] {
            let image = Some(ModeEvidence(raw));
            assert!(permit(true, true, Some(1), image, image, ac).is_ok());
        }
        for (index, value) in [
            (1, 0xa0),
            (1, 0x50),
            (3, 0x81),
            (7, 128),
            (8, 4),
            (9, 128),
            (10, 64),
        ] {
            let mut conflict = RESET;
            conflict.0[index] = value;
            assert!(!conflict.reset_image());
        }
        assert!(
            ResetPermit::issue(true, true, Some(3), raw, raw, (Some(false), Some(0)), true).is_ok()
        );
        for n in 0..=3 {
            assert_eq!(
                permit(true, true, Some(n), raw, raw, ac).map(|p| p.target),
                Ok(n)
            );
        }
        assert!(permit(false, true, Some(2), raw, raw, ac).is_err());
        assert!(permit(true, false, Some(2), raw, raw, ac).is_err());
        assert!(permit(true, true, None, raw, raw, ac).is_err());
        assert!(permit(true, true, Some(2), None, None, ac).is_err());
        for supply in [
            (None, Some(1)),
            (Some(true), None),
            (Some(true), Some(255)),
            (Some(true), Some(2)),
            (Some(false), Some(0)),
        ] {
            assert!(permit(true, true, Some(2), raw, raw, supply).is_err());
        }
        for k in 0..11 {
            let mut bad = RESET;
            bad.0[k] ^= 1;
            assert!(permit(true, true, Some(2), raw, Some(bad), ac).is_err());
            assert!(permit(true, true, Some(2), Some(bad), Some(bad), ac).is_err());
        }
    }
    #[test]
    fn stable_samples_and_reset_guards() {
        assert_eq!(BOOT.classify(true), Mode::UnlatchedDefault);
        assert_eq!(BOOT.projected(true), Some(1));
        assert_eq!(BOOT.classify(false), Mode::Ambiguous);
        for (k, v) in [
            (0, 128),
            (1, 64),
            (2, 2),
            (3, 1),
            (4, 32),
            (5, 1),
            (6, 0),
            (6, 65),
            (7, 1),
            (8, 1),
            (9, 128),
            (10, 64),
        ] {
            let mut b = BOOT;
            b.0[k] = v;
            assert!(matches!(b.classify(true), Mode::Ambiguous | Mode::Custom));
        }
        for (n, c, i, r) in [(0, 160, 0, 131), (1, 0, 0, 131), (2, 16, 16, 129)] {
            for t in [0, 8, 32, 40] {
                for s in [0, 1] {
                    let mut b = ModeEvidence([1, c, i, r, t, s, 64, 0, 0, 0, 32]);
                    for boost in [0, 64] {
                        b.0[1] = c | boost;
                        if n == 0 || (s == 0 && t & 8 == 0) {
                            assert_eq!(b.classify(true), Mode::Latched(n));
                            assert_eq!(b.projected(true), Some(n));
                        } else {
                            assert_eq!(b.classify(true), Mode::Ambiguous)
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn reasons_do_not_infer_success_from_projection() {
        assert!(RestoreResult::AlreadyMatched.verified());
        assert!(RestoreResult::Confirmed.verified());
        assert!(!RestoreResult::CustomPending.verified());
        assert!(!RestoreResult::Unconfirmed.verified());
        use Mode::*;
        let b = UnlatchedDefault;
        assert_eq!(
            decide(false, true, Some(2), b, true, true),
            Err(RestoreResult::Disabled)
        );
        assert_eq!(
            decide(true, false, Some(2), b, true, true),
            Err(RestoreResult::Unsupported)
        );
        assert_eq!(
            decide(true, true, None, b, true, true),
            Err(RestoreResult::NoValidRecord)
        );
        for (m, p, stable, reason) in [
            (Custom, true, true, RestoreResult::Custom),
            (Ambiguous, true, true, RestoreResult::Ambiguous),
            (Latched(2), true, true, RestoreResult::AlreadyMatched),
            (b, false, true, RestoreResult::DcSkip),
            (b, true, false, RestoreResult::Drift),
        ] {
            assert_eq!(decide(true, true, Some(2), m, p, stable), Err(reason));
        }
        for n in 0..3 {
            assert_eq!(decide(true, true, Some(n), b, true, true), Ok(n));
            assert_eq!(settled(true, Latched(n), n), RestoreResult::Confirmed);
            assert_eq!(settled(false, Latched(n), n), RestoreResult::Unconfirmed);
            assert_eq!(settled(true, b, n), RestoreResult::Unconfirmed);
        }
    }
}

#[test]
fn q40_startup_distinguishes_projection_from_seed() {
    let mut e = ModeEvidence([128, 0, 16, 0, 0, 0, 64, 8, 0, 0, 0]);
    assert_eq!(e.startup(true), Some(1));
    assert!(!e.classic_turbo());
    e = ModeEvidence([129, 16, 16, 131, 0, 0, 65, 8, 0, 128, 64]);
    assert_eq!(e.startup(true), Some(3));
    assert!(!e.classic_turbo());
    e.0[6] = 64;
    assert_eq!(e.startup(true), Some(2));
    assert!(!e.classic_turbo());
}

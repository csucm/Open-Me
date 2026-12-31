//! One complete EC observation. An indicated mode alone never authorizes restore.
use super::ec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModeEvidence(pub [u8; 11]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Factory(usize),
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
            t & 0x28,
            s,
            u,
            f,
            l,
            x & 0x80,
            y & 0x40,
        ]
    }
    pub fn custom_slot(self) -> bool {
        self.0[6] != 0xff
    }
    pub(crate) fn classify(self, native: bool) -> Mode {
        let [ap, clamp, index, ramp, trigger, _, slot, flags, latch, white, camera] = self.0;
        if !native || [ap, clamp, index, trigger, flags, latch].contains(&255) {
            return Mode::Ambiguous;
        }
        if slot == 0x41
            && (flags & 128 != 0
                || (ap & ramp & 128 != 0)
                || (white != 255 && white & 128 != 0)
                || (camera != 255 && camera & 64 != 0))
        {
            return Mode::Custom;
        }
        match clamp & 0xb0 {
            0xa0 => Mode::Factory(0),
            0 => Mode::Factory(1),
            0x10 => Mode::Factory(2),
            _ => Mode::Ambiguous,
        }
    }
    pub fn startup(self, native: bool) -> Option<usize> {
        match self.classify(native) {
            Mode::Factory(n) => Some(n),
            Mode::Custom => Some(3),
            Mode::Ambiguous => None,
        }
    }
    pub fn table_index(self) -> Option<usize> {
        self.startup(true)
            .filter(|&n| n < 3 && self.0[7] & 128 == 0)
    }
    /// A preimage is stable only if a pre-existing pulse self-cleared.
    // ownership and all other controls must remain byte-for-byte stable.
    pub fn follows(self, previous: Self) -> bool {
        Self::KEYS
            .into_iter()
            .zip(previous.0)
            .zip(self.0)
            .all(|((key, old), new)| crate::control::observed(key, old, new))
    }
    pub fn classic_turbo(self) -> bool {
        self.table_index() == Some(2)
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
        Mode::Factory(m) if n == m => Err(RestoreResult::AlreadyMatched),
        _ if !supply => Err(RestoreResult::DcSkip),
        _ => Ok(n),
    }
}
pub(super) fn settled(ok: bool, after: Mode, n: usize) -> RestoreResult {
    if ok && after == Mode::Factory(n) {
        RestoreResult::Confirmed
    } else {
        RestoreResult::Unconfirmed
    }
}

#[test]
fn v71_sample_modes_are_independent_of_slot_and_indicator_latches() {
    for (raw, n) in [
        ([4, 0, 0, 0, 0, 0, 64, 0, 0, 8, 128], 1),      // S006
        ([4, 16, 16, 0, 0, 0, 64, 0, 0, 0, 128], 2),    // S007
        ([1, 16, 1, 0, 128, 0, 64, 0, 4, 0, 128], 2),   // S008
        ([1, 16, 0, 0, 0, 0, 255, 32, 4, 0, 136], 2),   // S009
        ([1, 0, 0, 0, 0, 0, 65, 0, 4, 0, 8], 1),        // S010
        ([0, 0, 0, 0, 128, 0, 64, 0, 0, 0, 0], 1),      // S011
        ([0, 16, 0, 0, 0, 0, 64, 0, 0, 8, 128], 2),     // S012
        ([0, 0, 16, 0, 0, 0, 64, 0, 0, 0, 40], 1),      // S013
        ([0, 0, 0, 0, 128, 0, 64, 0, 0, 0, 0], 1),      // S014
        ([129, 16, 16, 131, 0, 0, 64, 0, 0, 0, 40], 2), // S015
        ([0, 0, 0, 0, 128, 0, 64, 0, 0, 0, 0], 1),      // S016
    ] {
        let m = ModeEvidence(raw);
        assert_eq!(m.startup(true), Some(n));
        assert_eq!(m.startup(false), None);
        assert_eq!(m.custom_slot(), raw[6] != 255);
        let mut boosted = m;
        boosted.0[1] |= 64;
        assert_eq!(boosted.startup(true), Some(n));
        for i in [0, 1, 2, 4, 7, 8] {
            let mut bad = m;
            bad.0[i] = 255;
            assert_eq!(bad.startup(true), None);
        }
    }
    for (i, mask) in [(7, 128), (9, 128), (10, 64), (3, 128)] {
        let mut m = ModeEvidence([128, 0xa0, 0, 0, 0, 0, 65, 0, 4, 0, 0]);
        assert_eq!(m.startup(true), Some(0));
        m.0[i] = mask;
        assert_eq!(m.startup(true), Some(3));
    }
}
#[test]
fn v71_restore_requires_known_stable_powered_mode() {
    for n in 0..3 {
        assert_eq!(settled(true, Mode::Factory(n), n), RestoreResult::Confirmed);
        assert_eq!(
            settled(false, Mode::Factory(n), n),
            RestoreResult::Unconfirmed
        );
        for (mode, supply, stable) in [
            (Mode::Custom, true, true),
            (Mode::Ambiguous, true, true),
            (Mode::Factory((n + 1) % 3), false, true),
            (Mode::Factory((n + 1) % 3), true, false),
        ] {
            assert!(decide(true, true, Some(n), mode, supply, stable).is_err());
        }
    }
}

/// APExist belongs to this resident only after our own checked 0 -> 1 write.
fn ap_transition(
    take: bool,
    owned: bool,
    mut read: impl FnMut() -> Option<u8>,
    mut cas: impl FnMut(u8, u8) -> bool,
) -> Option<bool> {
    if !take && !owned {
        return Some(false);
    }
    let old = read().filter(|&v| v != 255)?;
    let new = (old & !1) | u8::from(take);
    if old == new {
        return Some(take && owned);
    }
    if new == 255 || !cas(old, new) || read() != Some(new) {
        return None;
    }
    Some(take)
}
impl super::Physical {
    pub(super) fn record_ap(&self, owned: bool) {
        self.ap_exist_owned.set(owned);
        if let Ok(mut t) = self.platform.trace.try_borrow_mut() {
            t.ap_exist_owned = owned;
        }
    }
    pub(super) fn set_ap(&self, take: bool) {
        use super::Bank;
        let owned = self.ap_exist_owned.get();
        if (!take && !owned) || (take && !self.platform.native_modes) {
            return;
        }
        let key = ec::ADDR_AP_OEM_BYTE;
        let valid = || {
            self.native_switch()
                && self.platform.charge_nvram.is_some_and(|n| {
                    super::family::accepts_presets(
                        &self.platform.identity,
                        self.platform.control,
                        n,
                    )
                })
        };
        let result = ap_transition(
            take,
            owned,
            || valid().then(|| self.read(key)).flatten(),
            |a, b| valid() && self.exchange(key, a, b),
        );
        if result.is_none() {
            eprintln!("实体键接管标记未确认，目标={take}");
        }
        self.record_ap(result.unwrap_or(take && owned));
    }
}
#[test]
fn v71_ap_ownership_is_scoped_and_cas_checked() {
    use std::cell::Cell;
    let v = Cell::new(0x84);
    let change = |take, owned| {
        ap_transition(
            take,
            owned,
            || Some(v.get()),
            |a, b| {
                assert_eq!(a, v.get());
                assert_eq!(a ^ b, 1);
                v.set(b);
                true
            },
        )
    };
    assert_eq!(change(true, false), Some(true));
    assert_eq!(change(true, true), Some(true));
    v.set(0x25);
    assert_eq!(change(false, true), Some(false));
    assert_eq!(v.get(), 0x24);
    v.set(5);
    assert_eq!(change(true, false), Some(false));
    assert_eq!(change(false, false), Some(false));
    assert_eq!(v.get(), 5);
    assert_eq!(ap_transition(false, true, || Some(5), |_, _| false), None);
    assert_eq!(ap_transition(true, false, || Some(0), |_, _| true), None);
    assert_eq!(
        ap_transition(true, false, || Some(255), |_, _| panic!()),
        None
    );
}

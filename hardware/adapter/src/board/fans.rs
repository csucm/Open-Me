//! A compatibility set for the narrow CPU/fan command only. Never use these
//! tables for model detection, power limits, GPU capabilities or full tuning.
use super::{flatten, gm6, ModeEvidence, Physical, SystemInfoSnapshot};
use openrevo_core::system::power_mode::{FAN_TABLE_GAMING, FAN_TABLE_OFFICE, FAN_TABLE_TURBO};

fn supported(i: &SystemInfoSnapshot, control: [u8; 4]) -> bool {
    gm6(i, control)
        && i.bios_version.eq_ignore_ascii_case("N.1.04MRO11")
        && matches!(control, [16, 0, 0xa1, 0x94 | 0xb4])
}

impl Physical {
    pub(super) fn compatible_fans(&self) -> bool {
        let p = &self.platform;
        // standard_modes on this board already requires two observed fans and
        // the native platform. Do not infer either from a fallback table.
        p.standard_modes
            && !p.standard_tuning
            && p.factory_modes.is_none()
            && p.nvram_bytes >= 80
            && supported(&p.identity, p.control)
    }
}

/// RamFan1p5 has 13 regular GPU duties, two maxima and one control byte.
pub(crate) fn encode(mut table: [u8; 96]) -> [u8; 96] {
    let max = table[95];
    table[93..].copy_from_slice(&[max, max, max.max(160)]);
    table
}

pub(crate) fn defaults() -> [[u8; 96]; 3] {
    [FAN_TABLE_OFFICE, FAN_TABLE_GAMING, FAN_TABLE_TURBO].map(|f| encode(flatten(&f)))
}

pub(crate) fn custom(t: &[u8; 96]) -> bool {
    t.chunks_exact(48).all(|row| {
        let d = &row[32..];
        row[0] == 0
            && row[16] == 0
            && d[0] == 0
            && d[15] == 200
            && d.windows(2).all(|p| p[0] <= p[1])
            && (1..16).all(|i| {
                let up = 25 + 5 * i as u8;
                row[i] == up && row[i + 16] == up - if up <= 55 { 8 } else { 5 }
            })
    }) && t[93..] == [200; 3]
}

/// Preparation may request a normal mode transition. A write also requires a
/// fresh classic turbo observation and the adapter's original EC snapshot.
pub(crate) fn ready(m: ModeEvidence, t: &[u8; 96]) -> bool {
    let [ap, _, _, _, _, _, mode, flags, latch, _, _] = m.0;
    if !matches!(mode, 64 | 65) || flags & !0x88 != 0 || m.startup(true).is_none() {
        return false;
    }
    match (latch, flags & 128) {
        (0, 0) => *t == [0; 96] && matches!(ap, 0 | 1 | 128 | 129),
        (4, 0) => ap & 0x81 == 0x81 && defaults().contains(t),
        (4, 128) => ap & 0x81 == 0x81 && mode == 65 && custom(t),
        _ => false,
    }
}

pub(super) fn boost_snapshot(
    mut m: ModeEvidence,
    bytes: [u8; 96],
) -> Option<(bool, ModeEvidence, [u8; 96])> {
    let boost = m.0[1] & 0x40 != 0;
    m.0[1] &= !0x40;
    ready(m, &bytes).then_some((boost, m, bytes))
}

#[test]
fn q40_gm6_boost_release_preserves_verified_image() {
    let mut m = ModeEvidence([128, 64, 16, 0, 128, 0, 64, 0, 0, 0, 0]);
    let (on, normal, table) = boost_snapshot(m, [0; 96]).unwrap();
    assert!(on);
    m.0[1] = 0;
    assert_eq!(boost_snapshot(m, table), Some((false, normal, table)));
    assert!(boost_snapshot(m, defaults()[0]).is_none());
    let mut m = ModeEvidence([129, 80, 16, 131, 0, 0, 64, 0, 4, 0, 0]);
    let mut t = defaults()[2];
    let (on, normal, table) = boost_snapshot(m, t).unwrap();
    assert!(on);
    m.0[1] = 16;
    assert_eq!(boost_snapshot(m, t), Some((false, normal, table)));
    t[94] -= 1;
    assert!(boost_snapshot(m, t).is_none());
}

#[test]
fn q40_compatibility_is_bound_to_known_board_bios_and_control() {
    let mut i = SystemInfoSnapshot {
        board_model: "GM6IQ0C".into(),
        system_product: "JiguangX Series GM6IQ0C".into(),
        bios_version: "N.1.04MRO11".into(),
        cpu_name: "Intel(R) Core(TM) i7-14650HX".into(),
        os_caption: String::new(),
    };
    for support in [0x94, 0xb4] {
        assert!(supported(&i, [16, 0, 161, support]));
    }
    for control in [[16, 7, 161, 148], [16, 0, 161, 0], [23, 0, 161, 148]] {
        assert!(!supported(&i, control));
    }
    i.board_model = "GM6AQ0C".into();
    assert!(!supported(&i, [16, 0, 161, 148]));
    i.board_model = "GM6IQ0C".into();
    i.bios_version.clear();
    assert!(!supported(&i, [16, 0, 161, 148]));
}

//! Firmware-owned fan RAM requires a stable zero observation or a pinned record.
use super::{FactoryImage, ModeEvidence, Physical};
pub fn firmware_zero(i: &FactoryImage) -> bool {
    i.mode.table_index().is_some() && i.mode.0[8] == 0 && i.table == [0; 96]
}
/// A historical zero-bank receipt alone never identifies arbitrary RAM.
/// A retained software image must still have our shape and provenance.
pub fn firmware_image(
    i: &FactoryImage,
    pinned: impl FnOnce() -> bool,
    software: impl FnOnce() -> bool,
) -> bool {
    firmware_zero(i) || (ready(i.mode, &i.table) && pinned() && (i.table == [0; 96] || software()))
}
/// A CPU-only entry may leave an empty RAM bank in custom mode. Keep
/// the factory proof while it can still be captured, never infer it later.
pub(crate) fn pin_on_entry(firmware: bool, needs_table: bool, e: &super::Evidence) -> bool {
    firmware
        && (needs_table
            || (e.mode.table_index().is_some() && e.mode.0[8] == 0 && e.fans == Some([0; 96])))
}
impl Physical {
    pub(super) fn firmware_fans(&self) -> bool {
        self.platform.firmware_fans && self.local_fan_bank()
    }
}
/// RamFan1p5 has 13 regular GPU duties, two maxima and one control byte.
pub(crate) fn encode(mut table: [u8; 96]) -> [u8; 96] {
    let max = table[95];
    table[93..].copy_from_slice(&[max, max, max.max(160)]);
    table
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

/// Require a stable slot, latch and a complete zero or software image.
pub(crate) fn ready(m: ModeEvidence, t: &[u8; 96]) -> bool {
    m.custom_slot()
        && m.startup(true).is_some()
        && match (m.0[8], m.0[7] & 128) {
            (0, 0) => *t == [0; 96],
            (4, 0) => custom(t),
            (4, 128) => m.startup(true) == Some(3) && custom(t),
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
fn firmware_zero_requires_both_latch_and_bytes() {
    let mut i = FactoryImage {
        mode: ModeEvidence([4, 0, 0, 0, 0, 0, 64, 0, 0, 8, 128]),
        limits: [0; 9],
        table: [0; 96],
    };
    assert!(firmware_zero(&i));
    i.table[40] = 1;
    assert!(!firmware_zero(&i));
    i.table[40] = 0;
    i.mode.0[8] = 4;
    assert!(!firmware_zero(&i));
    i.mode.0[8] = 0;
    i.mode.0[7] = 128;
    assert!(!firmware_zero(&i));
}

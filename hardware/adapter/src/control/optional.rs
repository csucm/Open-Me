//! Optional transactions never claim success on the strength of the EC receipt.
use super::{Bank, MANUAL};

pub type Overlay = (fn() -> Option<u128>, fn(u128) -> bool);
const GUIDS: [u128; 3] = [
    0x961cc777_2547_4f9d_8174_7d86181b8a7a,
    0,
    0xded574b5_45a0_4f42_8737_46345c09c238,
];
pub(crate) fn overlay(b: &impl Bank, ops: Overlay, mode: usize) -> &'static str {
    let (get, set) = ops;
    let target = GUIDS[mode.min(2)];
    let Some(old) = get() else {
        return "EC 已确认，Windows 原方案不可读，未联动";
    };
    eprintln!("Windows overlay original={old:032x} target={target:032x}");
    if !b.authorized() || get() != Some(old) {
        return MANUAL;
    }
    if old == target {
        return "EC 和 Windows 电源模式已确认";
    }
    let ok = set(target);
    match get() {
        Some(v) if v == target && ok && b.authorized() => "EC 和 Windows 电源模式已确认",
        Some(v) if v == old => "EC 已确认，Windows 电源模式未变",
        Some(v)
            if v == target
                && b.authorized()
                && get() == Some(target)
                && set(old)
                && get() == Some(old) =>
        {
            "EC 已确认，Windows 联动失败，已恢复原方案"
        }
        _ => MANUAL,
    }
}

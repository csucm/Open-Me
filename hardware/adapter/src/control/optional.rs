//! Optional transactions never claim success on the strength of the EC receipt.
use super::{Bank, MANUAL};
use openrevo_core::driver::nvapi;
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
type Pair = (i32, i32);
pub(super) trait Clocks {
    fn active(&self) -> bool;
    fn state(&self) -> Option<nvapi::NativeClockState>;
    fn set(&self, p: Pair) -> bool;
}
pub(crate) struct Native<'a, B: Bank>(pub &'a B, pub fn() -> bool);
impl<B: Bank> Drop for Native<'_, B> {
    fn drop(&mut self) {
        nvapi::release_session()
    }
}
impl<B: Bank> Clocks for Native<'_, B> {
    fn active(&self) -> bool {
        self.0.authorized() && (self.1)()
    }
    fn state(&self) -> Option<nvapi::NativeClockState> {
        nvapi::get_gpu_clock_state()
    }
    fn set(&self, p: Pair) -> bool {
        nvapi::set_gpu_clock_offsets(p.0, p.1).is_ok()
    }
}
fn pair(s: &nvapi::NativeClockState) -> Pair {
    (s.core_mhz, s.memory_mhz)
}
fn allows(s: &nvapi::NativeClockState, p: Pair) -> bool {
    let ok = |v, min, max, edit| edit && (min..=max).contains(&v);
    ok(p.0, s.core_min_mhz, s.core_max_mhz, s.core_editable)
        && ok(p.1, s.memory_min_mhz, s.memory_max_mhz, s.memory_editable)
}
fn read(c: &impl Clocks) -> Option<nvapi::NativeClockState> {
    c.active().then(|| c.state()).flatten()
}
pub(super) fn adjust(c: &impl Clocks, target: Pair) -> Result<(), &'static str> {
    const LOCKED: &str = "EC 已确认，偏移锁定或不可读，未写偏移";
    let s = read(c).ok_or(LOCKED)?;
    let old = pair(&s);
    if old == target {
        return Ok(());
    }
    if !allows(&s, old) || !allows(&s, target) {
        return Err(LOCKED);
    }
    let mid = (target.0, old.1);
    let mut now = old;
    for next in [mid, target] {
        if now == next {
            continue;
        }
        let Some(state) = read(c) else {
            return Err(MANUAL);
        };
        if pair(&state) != now || !allows(&state, next) || !c.active() {
            return Err(MANUAL);
        }
        let ok = c.set(next);
        let actual = read(c).ok_or(MANUAL)?;
        let value = pair(&actual);
        if ok && value == next {
            now = next;
            continue;
        }
        if value != next && value != now {
            return Err(MANUAL);
        }
        eprintln!("NVAPI compensation old={old:?} expected={next:?} actual={value:?}");
        let mut cur = value;
        for v in [if value == target { mid } else { now }, old] {
            if v == cur {
                continue;
            }
            let s = read(c).ok_or(MANUAL)?;
            if pair(&s) != cur
                || !allows(&s, v)
                || !c.active()
                || !c.set(v)
                || read(c).as_ref().map(pair) != Some(v)
            {
                return Err(MANUAL);
            }
            cur = v;
        }
        return Err("EC 已确认，偏移写入失败，已核对原值");
    }
    Ok(())
}
pub(crate) fn offsets(
    b: &impl Bank,
    awake: fn() -> bool,
    target: Pair,
) -> Result<(), &'static str> {
    if !b.authorized() || !awake() {
        return Err("EC 已确认，独显未就绪，未访问偏移");
    }
    adjust(&Native(b, awake), target)
}

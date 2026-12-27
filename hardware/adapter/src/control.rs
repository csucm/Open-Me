//! No asynchronous queues. This transaction borrows the sole admitted actor
//! for its entire lifetime, including compensation. No calls into power presets.
use crate::driver::{Cpu, Gpu};
use openme_protocol::Checked;
use openrevo_core::driver::wmi_ec::*;
mod optional;
pub mod rgb;
pub(crate) mod tuning;
pub use optional::Overlay;
pub(crate) use optional::{offsets, overlay};
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Thermal {
    Literal,
    Offset(u8),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Graphics {
    pub floor: u16,
    pub base: u16,
    pub db: u16,
}
#[derive(Clone, Copy)]
pub struct Tune<'a> {
    pub cpu: Cpu,
    pub gpu: Option<Gpu>,
    pub fans: &'a [u8; 96],
    pub dual: bool,
}

pub(crate) trait Bank {
    fn expected_reset(&self) -> Option<crate::board::ModeEvidence> {
        None
    }
    fn authorized(&self) -> bool;
    fn gpu_ac(&self) -> bool {
        self.authorized()
    }
    fn ram_fan_compat(&self) -> bool {
        false
    }
    fn gpu_device(&self, _id: u64, _restoring: bool) -> bool {
        false
    }
    fn owned_gpu(&self) -> Option<tuning::OwnedGpu> {
        None
    }
    fn track_gpu(&self, _owner: Option<tuning::OwnedGpu>) {}
    fn emergency_authorized(&self) -> bool {
        self.authorized()
    }
    fn read(&self, key: u16) -> Option<u8>;
    fn exchange(&self, key: u16, expected: u8, target: u8) -> bool;
    fn toggle_indicator(&self, _field: tuning::Indicator, _old: u8) -> bool {
        false
    }
}
#[derive(Clone, Copy, Debug)]
struct Change {
    key: u16,
    old: u8,
    new: u8,
}
#[derive(Default)]
pub(crate) struct Plan(Vec<Change>);
pub(crate) const MANUAL: &str = "状态已变化或无法确认，已停止写入，请人工检查";
const RESTORED: &str = "写入或回读失败，已核对并恢复原值";
// EC may consume the mode and office pulses before the immediate readback.
// A newly asserted bit, a persistent-bit change or a missing read is a mismatch.
pub(super) fn observed(key: u16, expected: u8, actual: u8) -> bool {
    expected == actual || (key == ADDR_TRIGGER_BYTE && actual == expected & !0x20)
}
impl Change {
    // Additional self-clearing bits are valid only in an office write receipt.
    // Never accept them as pre-write CAS evidence or for unrelated consumers.
    fn confirmed(&self, actual: u8) -> bool {
        observed(self.key, self.new, actual)
            || (self.key == ADDR_TRIGGER_BYTE
                && self.new & 0x6f == 0x28
                && actual & !0x28 == self.new & !0x28)
            || (self.key == ADDR_TURBO_TRIGGER_1115 && self.new == 1 && actual == 0)
    }
    fn read(&self, b: &impl Bank, expected: u8) -> Option<u8> {
        b.read(self.key)
            .filter(|&v| observed(self.key, expected, v))
    }
}
impl Plan {
    pub(crate) fn set(&mut self, b: &impl Bank, key: u16, mask: u8, bits: u8) -> Checked<u8> {
        if bits & !mask != 0 || self.0.iter().any(|c| c.key == key) {
            return Err("invalid EC field");
        }
        let old = b.read(key).ok_or("写入前无法读取原值")?;
        self.0.push(Change {
            key,
            old,
            new: (old & !mask) | bits,
        });
        Ok(old)
    }
    pub(crate) fn byte(&mut self, b: &impl Bank, key: u16, x: u8) -> Checked<u8> {
        self.set(b, key, 255, x)
    }
    fn matches(&self, b: &impl Bank, n: usize) -> bool {
        self.0.iter().enumerate().all(|(i, c)| {
            if i < n {
                b.read(c.key).is_some_and(|v| c.confirmed(v))
            } else {
                c.read(b, c.old).is_some()
            }
        })
    }
    pub(crate) fn commit(&self, b: &impl Bank) -> Checked<()> {
        if !b.authorized() || !self.matches(b, 0) {
            return Err("授权、供电、设备或原值已变化");
        }
        for (i, c) in self.0.iter().enumerate() {
            if c.old == c.new && c.key != ADDR_TRIGGER_BYTE {
                continue;
            }
            if !b.authorized() {
                return self.undo(b, i);
            }
            let Some(current) = c.read(b, c.old) else {
                return self.undo(b, i);
            };
            if current == c.new {
                continue;
            }
            // A failed write can still have taken effect. Include the attempted
            // byte in compensation, but only after reading it back.
            if !b.exchange(c.key, current, c.new) || !b.read(c.key).is_some_and(|v| c.confirmed(v))
            {
                let changed = match b.read(c.key) {
                    Some(x) if observed(c.key, c.old, x) => i,
                    Some(x) if c.confirmed(x) => i + 1,
                    _ => {
                        eprintln!("EC unknown byte: index={i}, snapshot={:?}", self.0);
                        return Err(MANUAL);
                    }
                };
                let result = self.undo(b, changed);
                // The latch may already have fired even if the driver lost
                // its acknowledgement. Restored RAM cannot prove PWM output.
                return if c.key == ADDR_TRIGGER_BYTE {
                    Err(MANUAL)
                } else {
                    result
                };
            }
        }
        if !b.authorized() || !self.matches(b, self.0.len()) {
            return self.undo(b, self.0.len());
        }
        Ok(())
    }
    fn undo(&self, b: &impl Bank, n: usize) -> Checked<()> {
        eprintln!("EC settlement: prefix={n}, snapshot={:?}", self.0);
        if !b.authorized() || !self.matches(b, n) {
            return Err(MANUAL);
        }
        for c in self.0[..n].iter().rev().filter(|c| c.old != c.new) {
            if !b.authorized() {
                return Err(MANUAL);
            }
            let Some(current) = c.read(b, c.new) else {
                return Err(MANUAL);
            };
            if !observed(c.key, c.old, current)
                && (!b.exchange(c.key, current, c.old) || c.read(b, c.old).is_none())
            {
                return Err(MANUAL);
            }
        }
        let restored = self.matches(b, 0);
        let latched = self.0[..n].iter().any(|c| c.key == ADDR_TRIGGER_BYTE);
        Err(if restored && !latched {
            RESTORED
        } else {
            MANUAL
        })
    }
    pub(crate) fn mode(&mut self, b: &impl Bank, index: usize, super_perf: bool) -> Checked<()> {
        let (clamp, trig, silent, mode) = match index {
            0 => (0xa0, 0x28, 1, 0),
            1 => (0, 0x20, 0, 0),
            2 => (0x10, 0x20, 0, 0x10),
            3 => (if super_perf { 0x10 } else { 0 }, 0x20, 0, 0x10),
            _ => return Err("invalid mode"),
        };
        self.set(b, ADDR_AP_OEM_BYTE, 1, 1)?;
        // Assert APExist before any custom PL, fan or GPU changes.
        self.0.rotate_right(1);
        let custom = index == 3;
        if custom {
            self.set(b, ADDR_CUSTOM_MODE, 1, 1)?;
        } else {
            self.set(b, ADDR_CUSTOM_MODE, 1, 0)?;
            self.set(b, ADDR_FAN_ISOLATED, 0x80, 0)?;
        }
        let mask = if custom { 0x10 } else { 0xb0 };
        // Standard-mode recovery may change only the mode template bits. The
        // shared bit6 strong-cooling latch is preserved until an explicit
        // safety transaction clears it.
        self.set(b, ADDR_FAN_BOOST_CLAMP, mask, clamp)?;
        self.set(b, ADDR_MODE_INDEX, 0x1e, mode)?;
        self.set(b, ADDR_TRIGGER_BYTE, 0x6f, trig)?;
        self.byte(b, ADDR_TURBO_TRIGGER_1115, silent)?;
        if !custom {
            self.byte(b, ADDR_FAN_RAMP_RATE, 0x83)?;
        }
        Ok(())
    }
    pub(crate) fn graphics(&mut self, b: &impl Bank, p: Graphics, g: Gpu) -> Checked<u16> {
        let base = u16::from(g.base);
        if !(5..=35).contains(&p.db)
            || p.floor == 0
            || p.floor > p.base
            || p.base - p.floor > 100
            || p.base > 255 - p.db
            || !(p.floor..=p.base).contains(&base)
        {
            return Err("显卡功耗范围未经确认");
        }
        if g.turbo && p.floor == p.base && g.boost.map(u16::from) != Some(p.db) {
            return Err("全功耗增强需要明确选择最大动态功耗");
        }
        let db = if g.turbo && p.floor == p.base {
            p.db
        } else {
            u16::from(g.boost.unwrap_or(0))
        };
        if g.boost.is_some() && !(5..=p.db).contains(&db) {
            return Err("Dynamic Boost 超出范围");
        }
        // This address aliases older fan controllers. Never normalize an
        // unrecognized flag to FF, nor write zero to it during rollback.
        if self.byte(b, ADDR_DB_FLAG1, 255)? != 255 {
            return Err("DB 寄存器未确认");
        }
        let old = self.set(b, ADDR_DB_CTRL1, 2, if db > 0 { 2 } else { 0 })?;
        if old & 5 != 5 {
            return Err("DB 控制位未确认");
        }
        let off = self.byte(b, ADDR_TGP_OFFSET, (base - p.floor) as u8)?;
        let watts = self.byte(b, ADDR_DB_WATTS1, db as u8)?;
        if u16::from(off) > p.base - p.floor || u16::from(watts) > p.db {
            return Err("未知显卡原值");
        }
        // Enable only after the new target has been staged.
        if db > 0 && old & 2 == 0 {
            let n = self.0.len();
            self.0[n - 3..].rotate_left(1);
        }
        Ok(base + db)
    }
    pub(crate) fn cpu(
        &mut self,
        b: &impl Bank,
        c: Cpu,
        thermal: Option<Thermal>,
        preserve_temperature: bool,
    ) -> Checked<()> {
        let [x, y, z] = c.pl;
        if x < 15
            || x > y
            || z > 255
            || z < y.saturating_add(20)
            || c.smooth && (!(100..=12700).contains(&c.step_ms) || c.step_ms % 100 != 0)
        {
            return Err("CPU 或风扇档位越界");
        }
        let start = self.0.len();
        let a = self.byte(b, ADDR_CUSTOM_PL1, x as u8)?;
        let mid = self.byte(b, ADDR_CUSTOM_PL2, y as u8)?;
        let peak = self.byte(b, ADDR_CUSTOM_PL4, z as u8)?;
        if [a, mid, peak] == [0, 0, 0] {
            // The only accepted all-zero seed is a freshly observed classic
            // factory turbo state with a verified 1959/1960/1961 triplet.
            let classic = b.read(ADDR_CUSTOM_MODE) == Some(64)
                && b.read(ADDR_FAN_ISOLATED).is_some_and(|v| v & 0x80 == 0);
            let seed = [b.read(1959), b.read(1960), b.read(1961)];
            let [Some(sa), Some(sm), Some(sp)] = seed else {
                return Err("原 CPU 功耗不可恢复，请先读取原厂狂暴档");
            };
            if !classic || sa < 15 || sa > sm || u16::from(sp) < u16::from(sm) + 20 {
                return Err("原 CPU 功耗不可恢复，请先读取原厂狂暴档");
            }
            // The seed is admission evidence only. The transaction must still
            // write the user's requested x/y/z values in its later PL phase.
            let _ = (sa, sm, sp);
        } else if a < 15 || a > mid || u16::from(peak) < u16::from(mid) + 20 {
            return Err("原 CPU 功耗不可恢复");
        }
        if y > u16::from(mid) {
            self.0[start..].reverse()
        }
        let current = b.read(ADDR_CUSTOM_TCC).ok_or("温控原值不可读")?;
        if preserve_temperature {
            self.byte(b, ADDR_CUSTOM_TCC, current)?;
        } else if c.temperature.is_some() || current & 128 != 0 {
            let enc = thermal.ok_or("温控编码或 TjMax 未确认")?;
            let factory = b.read(ADDR_TURBO_TCC).ok_or("出厂温控不可读")?;
            let raw = enc.encode(c.temperature, factory)?;
            if self.byte(b, ADDR_CUSTOM_TCC, raw)? != current || enc.decode(raw)? != c.temperature {
                return Err("温控校验失败");
            }
        } else if self.byte(b, ADDR_CUSTOM_TCC, current)? != current {
            return Err("温控原值已变化");
        }
        self.byte(
            b,
            ADDR_FAN_RAMP_RATE,
            if c.smooth {
                128 | (c.step_ms / 100) as u8
            } else {
                129
            },
        )?;
        Ok(())
    }
    pub(crate) fn fans(&mut self, b: &impl Bank, t: Tune<'_>) -> Checked<()> {
        let f = t.fans;
        if !t.dual || f[32] != 0 || f[80] != 0 || f[47] == 0 || f[95] == 0 {
            return Err("风扇表未经确认");
        }
        for (i, v) in f.iter().enumerate() {
            self.byte(b, 3840 + i as u16, *v)?;
        }
        Ok(())
    }
}
impl Thermal {
    pub(crate) fn decode(self, raw: u8) -> Checked<Option<u8>> {
        if raw & 128 == 0 {
            return Ok(None);
        }
        Ok(Some(match self {
            Self::Literal => raw & 127,
            Self::Offset(max) => max.checked_sub(raw & 127).ok_or("TCC offset")?,
        }))
    }
    fn encode(self, target: Option<u8>, factory: u8) -> Checked<u8> {
        let f = factory & 127;
        match self {
            Self::Literal if (60..=105).contains(&f) => (),
            Self::Offset(max)
                if (85..=115).contains(&max)
                    && if target.is_some() {
                        (0..=30).contains(&f)
                    } else {
                        (1..=30).contains(&f)
                    } => {}
            _ => return Err("无法安全恢复出厂温控"),
        }
        // Factory restoration writes the verified low-7-bit source value and
        // deliberately clears the enable bit. Keep is handled as an explicit
        // no-op by Plan::cpu before reaching this encoder.
        let Some(n) = target else { return Ok(f) };
        if !(80..=100).contains(&n) {
            return Err("目标温度越界");
        }
        let raw = match self {
            Self::Literal => n,
            Self::Offset(max) => max.checked_sub(n).filter(|v| *v <= 30).ok_or("TCC range")?,
        };
        Ok(raw | 128)
    }
}

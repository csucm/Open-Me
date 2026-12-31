//! No asynchronous queues. This transaction borrows the sole admitted actor
//! for its entire lifetime, including compensation. No calls into power presets.
use crate::driver::Cpu;
use openme_protocol::Checked;
use openrevo_core::driver::wmi_ec::*;
mod optional;
pub mod rgb;
pub(crate) mod tuning;
pub(crate) use optional::overlay;
pub use optional::Overlay;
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

pub(crate) trait Bank {
    fn mark_factory_load(&self, _target: &[u8; 96]) -> bool {
        true
    }
    fn authorized(&self) -> bool;
    fn gpu_ac(&self) -> bool {
        self.authorized()
    }
    fn firmware_fans(&self) -> bool {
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
                && self.new & 0x28 == 0x28
                && actual & !0x28 == self.new & !0x28)
            || (self.key == ADDR_TURBO_TRIGGER_1115 && self.new == 1 && actual == 0)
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
        // no-op by the tuning transaction before reaching this encoder.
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

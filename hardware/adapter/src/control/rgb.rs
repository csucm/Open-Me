//! Single-zone EC only. A comparison image contains no USB, fan or other shared bits.
use super::*;
use openme_model::{KeyboardCapability, LightingCapabilities, ZoneSupport, SWATCHES};
use openme_protocol::Snapshot;

pub const KEYS: [u16; 6] = [
    ADDR_BACKLIGHT_WHITE,
    ADDR_RGB_CONTROL,
    ADDR_RGB_RED,
    ADDR_RGB_GREEN,
    ADDR_RGB_BLUE,
    ADDR_TRIGGER_BYTE,
];
const MASKS: [u8; 6] = [0xf2, 0, 255, 255, 255, 0x80];

#[derive(Clone, Copy, Debug)]
pub struct Image([u8; 6]);

impl PartialEq for Image {
    fn eq(&self, other: &Self) -> bool {
        KEYS.into_iter()
            .enumerate()
            .all(|(i, k)| equal(k, self.0[i], other.0[i]))
    }
}
impl Eq for Image {}
fn channels(rgb: u32) -> [u8; 3] {
    if rgb == 0xffffff || rgb == SWATCHES[7].1 {
        return [50, 40, 40];
    }
    let [_, r, g, b] = rgb.to_be_bytes();
    [r, g, b].map(|v| {
        if v == 0 {
            0
        } else {
            (u16::from(v) * 50 / 255).clamp(1, 50) as u8
        }
    })
}
impl Image {
    pub fn decode(raw: [u8; 6]) -> Option<Self> {
        if raw[2..5].iter().any(|v| *v > 50) || raw[0] == 255 || raw[5] == 255 || raw[1] & 7 != 0 {
            return None;
        }
        Some(Self(std::array::from_fn(|i| raw[i] & MASKS[i])))
    }
    pub fn project(self, s: &mut Snapshot) {
        let [white, _, r, g, b, trigger] = self.0;
        s.lighting = LightingCapabilities {
            keyboard: KeyboardCapability::SingleZone,
            monochrome: None,
            front: ZoneSupport::Absent,
            hinge: ZoneSupport::Absent,
            logo: ZoneSupport::Absent,
        };
        s.rainbow = white & 2 == 0 && trigger & 0x80 != 0;
        s.prefs.can_undo = false;
        s.light = if white & 2 != 0 || (!s.rainbow && [r, g, b] == [0; 3]) {
            0
        } else {
            // Boot firmware may illuminate a key without programming a level.
            match white >> 5 {
                2 => 2,
                3 => 3,
                4 => 4,
                _ => 1,
            }
        };
        if !s.rainbow && [r, g, b] != [0; 3] {
            s.prefs.custom_rgb = None;
            if let Some(i) = SWATCHES
                .iter()
                .position(|(_, rgb)| channels(*rgb) == [r, g, b])
            {
                s.color = i;
            } else {
                let [r, g, b] =
                    [r, g, b].map(|c| (f64::from(c) * 255.0 / 50.0).round_ties_even() as u8);
                s.prefs.custom_rgb = Some(u32::from_be_bytes([0, r, g, b]));
            }
        }
    }
    pub(crate) fn target(s: &Snapshot) -> Checked<Self> {
        if s.lighting.keyboard != KeyboardCapability::SingleZone {
            return Err("not a single-zone keyboard");
        }
        if s.light == 0 {
            return Ok(Self([0x12, 0, 0, 0, 0, 0]));
        }
        let white = match s.light {
            1 => 0x30,
            2 => 0x50,
            3 => 0x70,
            4 => 0x90,
            _ => return Err("invalid level"),
        };
        if s.rainbow {
            return Ok(Self([white, 0, 0, 0, 0, 0x80]));
        }
        let rgb = s
            .prefs
            .custom_rgb
            .unwrap_or(SWATCHES.get(s.color).ok_or("invalid swatch")?.1);
        if !(1..=0xffffff).contains(&rgb) {
            return Err("invalid active color");
        }
        let [r, g, b] = channels(rgb);
        Ok(Self([white, 0, r, g, b, 0]))
    }
    // Only the EC read taken inside this transaction has the unquantized channels.
    pub(crate) fn resolved(mut self, old: Self, level_only: bool) -> Checked<Self> {
        if level_only {
            if old.0[0] & 2 != 0
                || old.0[5] != self.0[5]
                || (old.0[5] == 0 && old.0[2..5] == [0; 3])
            {
                return Err("背光状态已变化");
            }
            if self.0[5] == 0 {
                self.0[2..5].copy_from_slice(&old.0[2..5]);
            }
        }
        Ok(self)
    }
    #[cfg(test)]
    pub(crate) fn commit(self, b: &impl Bank, expected: Option<Self>) -> Checked<Self> {
        self.write(b, expected, false)
    }
    pub(crate) fn write(
        self,
        b: &impl Bank,
        expected: Option<Self>,
        level_only: bool,
    ) -> Checked<Self> {
        if !b.authorized() {
            return Err("键盘身份未确认");
        }
        let mut raw = [0; 6];
        for (v, k) in raw.iter_mut().zip(KEYS) {
            *v = b.read(k).ok_or("背光原值未知")?;
        }
        if raw[1] & 7 != 0 {
            return Err("风扇隔离冲突，已拒绝背光写入");
        }
        let old = Self::decode(raw).ok_or("背光原值未知")?;
        if expected.is_some_and(|v| v != old) {
            return Err("背光已变化，已取消取色");
        }
        let target = self.resolved(old, level_only)?;
        let changes = [2, 3, 4, 0, 5].map(|i| Change {
            key: KEYS[i],
            old: raw[i],
            new: (raw[i] & !MASKS[i]) | target.0[i] | if i == 5 { 0x20 } else { 0 },
        });
        let ready = || b.authorized() && b.read(ADDR_RGB_CONTROL) == Some(raw[1]);
        let matches = |n: usize| {
            ready()
                && changes.iter().enumerate().all(|(j, c)| {
                    b.read(c.key)
                        .is_some_and(|v| equal(c.key, if j < n { c.new } else { c.old }, v))
                })
        };
        let restore = |n: usize| {
            if !matches(n) {
                return Err(MANUAL);
            }
            for c in changes[..n].iter().rev() {
                if equal(c.key, c.old, c.new) {
                    continue;
                }
                let Some(current) = b.read(c.key).filter(|&v| equal(c.key, c.new, v)) else {
                    return Err(MANUAL);
                };
                if !ready() || !b.exchange(c.key, current, c.old) || !verify(b, c.key, c.old) {
                    return Err(MANUAL);
                }
            }
            Err(if matches(0) && n < changes.len() {
                RESTORED
            } else {
                MANUAL
            })
        };
        if !matches(0) {
            return Err("背光设备或原值已变化");
        }
        for (i, c) in changes.iter().enumerate() {
            if !ready() {
                return Err(MANUAL);
            }
            let Some(now) = b.read(c.key).filter(|&v| equal(c.key, c.old, v)) else {
                return Err(MANUAL);
            };
            if !b.exchange(c.key, now, c.new) || !verify(b, c.key, c.new) {
                let n = match b.read(c.key) {
                    Some(v) if equal(c.key, c.old, v) => i,
                    Some(v) if equal(c.key, c.new, v) => i + 1,
                    _ => return Err(MANUAL),
                };
                let result = restore(n);
                return if c.key == ADDR_TRIGGER_BYTE {
                    Err(MANUAL)
                } else {
                    result
                };
            }
        }
        if !matches(changes.len()) {
            return restore(changes.len());
        }
        Ok(old)
    }
}
pub(crate) fn equal(k: u16, a: u8, b: u8) -> bool {
    let transient = match k {
        ADDR_BACKLIGHT_WHITE => 0x10,
        ADDR_TRIGGER_BYTE => 0x20,
        _ => 0,
    };
    (a ^ b) & !transient == 0
}
fn verify(b: &impl Bank, k: u16, value: u8) -> bool {
    for attempt in 0..6 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if b.read(k).is_some_and(|v| equal(k, value, v)) {
            return true;
        }
    }
    false
}

// Single-color EC backlight. Unlike single-zone RGB the two brightness steps
// live in the white register itself. Never infer support from a missing read.
pub fn white_level(raw: u8) -> Option<u8> {
    if raw & 1 == 0 || raw == 255 {
        return None;
    }
    if raw & 2 != 0 {
        return Some(0);
    }
    match raw & 0xf0 {
        0x20 => Some(1),
        0x40 => Some(2),
        _ => None,
    }
}
pub fn project_white(s: &mut Snapshot, raw: u8) -> Option<()> {
    let v = white_level(raw)?;
    s.lighting = LightingCapabilities {
        keyboard: KeyboardCapability::White,
        monochrome: Some(openme_model::MonochromeLevels { maximum: 2 }),
        ..Default::default()
    };
    s.light = v.into();
    s.prefs.last_white_level = if v == 0 { 2 } else { v.into() };
    Some(())
}
pub(crate) fn white(b: &impl Bank, expected: u8, target: u8) -> Checked<()> {
    let bad = "白光背光或设备身份未确认，请重新读取";
    let old = b.read(ADDR_BACKLIGHT_WHITE).ok_or(bad)?;
    let trigger = b.read(ADDR_TRIGGER_BYTE).filter(|v| *v != 255).ok_or(bad)?;
    if target > 2 || white_level(old) != Some(expected) || !b.authorized() {
        return Err(bad);
    }
    if expected == target {
        return Ok(());
    }
    let new = if target == 0 {
        old | 2
    } else {
        (old & 0x0d) | (target << 5)
    };
    if b.exchange(ADDR_BACKLIGHT_WHITE, old, new)
        && b.read(ADDR_BACKLIGHT_WHITE) == Some(new)
        && b.authorized()
        && b.exchange(ADDR_TRIGGER_BYTE, trigger, trigger | 32)
        && b.read(ADDR_TRIGGER_BYTE)
            .is_some_and(|v| observed(ADDR_TRIGGER_BYTE, trigger | 32, v))
        && b.read(ADDR_BACKLIGHT_WHITE) == Some(new)
        && b.authorized()
    {
        Ok(())
    } else {
        Err(MANUAL)
    }
}

//! The isolated fixture declares each controller separately. No lookup by GPU state.
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyboardCapability {
    PerKey,
    FourZone,
    SingleZone,
    White,
    None,
    #[default]
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonochromeLevels {
    pub maximum: i32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ZoneSupport {
    Supported(Zone),
    Absent,
    #[default]
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ZoneId {
    Front,
    Hinge,
    Logo,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ZoneEdit {
    Level(u8),
    Power(bool),
    Effect(bool), // true = cycle
    Preset(u8),
    CustomRgb(u32),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Zone {
    pub maximum: u8,
    pub level: u8,
    pub last_nonzero: u8,
    pub supports_custom_rgb: bool,
    pub custom_rgb: Option<u32>,
    pub allow_cycle: bool,
    pub cycling: bool,
    // Bit i permits palette entry i. A zero mask denotes fixed white.
    pub colors: u8,
    pub color: u8,
}
impl Zone {
    fn valid(self) -> bool {
        (1..=8).contains(&self.maximum)
            && (1..=self.maximum).contains(&self.last_nonzero)
            && (self.level == 0 || self.level == self.last_nonzero)
            && (self.colors != 0 || (!self.supports_custom_rgb && !self.allow_cycle))
            && self
                .custom_rgb
                .is_none_or(|v| self.supports_custom_rgb && v <= 0xffffff)
            && (!self.cycling || self.allow_cycle)
            && if self.colors == 0 {
                self.color == 0
            } else {
                self.color < 8 && self.colors & (1 << self.color) != 0
            }
    }
    pub fn change(&mut self, edit: ZoneEdit) -> bool {
        if !self.valid() {
            return false;
        }
        match edit {
            ZoneEdit::Level(n) if n <= self.maximum => {
                self.level = n;
                if n != 0 {
                    self.last_nonzero = n;
                }
            }
            ZoneEdit::Power(on) => self.level = if on { self.last_nonzero } else { 0 },
            ZoneEdit::Effect(cycle) if self.allow_cycle => {
                self.cycling = cycle;
                self.level = self.last_nonzero;
            }
            ZoneEdit::Preset(i) if i < 8 && self.colors & (1 << i) != 0 => {
                self.color = i;
                self.custom_rgb = None;
                self.cycling = false;
                self.level = self.last_nonzero;
            }
            ZoneEdit::CustomRgb(rgb) if self.supports_custom_rgb && rgb <= 0xffffff => {
                self.custom_rgb = Some(rgb);
                self.cycling = false;
                self.level = self.last_nonzero;
            }
            _ => return false,
        }
        true
    }
}
impl ZoneId {
    pub const ALL: [Self; 3] = [Self::Front, Self::Hinge, Self::Logo];
    pub fn name(self) -> &'static str {
        match self {
            Self::Front => "前置灯条",
            Self::Hinge => "转轴氛围灯",
            Self::Logo => "Logo 灯光",
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LightingCapabilities {
    pub keyboard: KeyboardCapability,
    pub monochrome: Option<MonochromeLevels>,
    pub front: ZoneSupport,
    pub hinge: ZoneSupport,
    pub logo: ZoneSupport,
}
// A fixture specifies a complete combination, never a keyboard-to-zone rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LightingSample {
    FourOnly,
    PerKeyThreeZones,
    SingleWithHinge,
    WhiteWithFrontLogo,
    LogoOnly,
    Unidentified,
}
impl LightingSample {
    pub const ALL: [Self; 6] = [
        Self::FourOnly,
        Self::PerKeyThreeZones,
        Self::SingleWithHinge,
        Self::WhiteWithFrontLogo,
        Self::LogoOnly,
        Self::Unidentified,
    ];
}
impl LightingCapabilities {
    pub fn simulated(profile: usize) -> Self {
        use KeyboardCapability::*;
        match profile {
            0 => Self::example(LightingSample::FourOnly),
            1 | 2 => Self {
                keyboard: White,
                monochrome: Some(MonochromeLevels { maximum: 3 }),
                front: ZoneSupport::Absent,
                hinge: ZoneSupport::Absent,
                logo: ZoneSupport::Absent,
            },
            _ => Self::default(),
        }
    }
    pub fn example(sample: LightingSample) -> Self {
        use ZoneSupport::*;
        let rgb = Supported(Zone {
            maximum: 4,
            level: 2,
            last_nonzero: 2,
            supports_custom_rgb: true,
            custom_rgb: None,
            allow_cycle: true,
            cycling: false,
            colors: 0xff,
            color: 0,
        });
        let fixed = Supported(Zone {
            maximum: 2,
            level: 1,
            last_nonzero: 1,
            supports_custom_rgb: false,
            custom_rgb: None,
            allow_cycle: false,
            cycling: false,
            colors: 0,
            color: 0,
        });
        let static_rgb = Supported(Zone {
            maximum: 3,
            level: 2,
            last_nonzero: 2,
            supports_custom_rgb: false,
            custom_rgb: None,
            allow_cycle: false,
            cycling: false,
            colors: 0b01010101,
            color: 2,
        });
        use KeyboardCapability as K;
        use LightingSample::*;
        let (keyboard, front, hinge, logo, monochrome) = match sample {
            FourOnly => (K::FourZone, Absent, Absent, Absent, None),
            PerKeyThreeZones => (K::PerKey, rgb, fixed, static_rgb, None),
            SingleWithHinge => (K::SingleZone, Unknown, static_rgb, Absent, None),
            WhiteWithFrontLogo => (
                K::White,
                rgb,
                Unknown,
                fixed,
                Some(MonochromeLevels { maximum: 2 }),
            ),
            LogoOnly => (K::None, Absent, Absent, fixed, None),
            Unidentified => (K::Unknown, Unknown, Unknown, Unknown, None),
        };
        Self {
            keyboard,
            monochrome,
            front,
            hinge,
            logo,
        }
    }
    pub fn zone(self, id: ZoneId) -> ZoneSupport {
        match id {
            ZoneId::Front => self.front,
            ZoneId::Hinge => self.hinge,
            ZoneId::Logo => self.logo,
        }
    }
    pub fn edit(&mut self, id: ZoneId, edit: ZoneEdit) -> bool {
        let support = match id {
            ZoneId::Front => &mut self.front,
            ZoneId::Hinge => &mut self.hinge,
            ZoneId::Logo => &mut self.logo,
        };
        if let ZoneSupport::Supported(z) = support {
            z.change(edit)
        } else {
            false
        }
    }
    pub fn valid(self) -> bool {
        self.white() == self.monochrome.is_some()
            && self.monochrome.is_none_or(|m| (1..=8).contains(&m.maximum))
            && ZoneId::ALL
                .iter()
                .all(|id| !matches!(self.zone(*id),ZoneSupport::Supported(z) if !z.valid()))
    }
    pub fn name(self) -> &'static str {
        match self.keyboard {
            KeyboardCapability::White => "白光",
            KeyboardCapability::FourZone => "四区 RGB",
            KeyboardCapability::SingleZone => "单区 RGB",
            KeyboardCapability::PerKey => "逐键 RGB",
            KeyboardCapability::None => "无背光",
            KeyboardCapability::Unknown => "未识别",
        }
    }
    pub fn white(self) -> bool {
        self.keyboard == KeyboardCapability::White
    }
    pub fn rgb(self) -> bool {
        self.rainbow() || self.keyboard == KeyboardCapability::SingleZone
    }
    pub fn rainbow(self) -> bool {
        (self.keyboard == KeyboardCapability::SingleZone
            && [self.front, self.hinge, self.logo] == [ZoneSupport::Absent; 3])
            || matches!(
                self.keyboard,
                KeyboardCapability::FourZone | KeyboardCapability::PerKey
            )
    }
    pub fn max_level(self) -> Option<i32> {
        if self.rgb() {
            Some(4)
        } else {
            self.monochrome.map(|m| m.maximum)
        }
    }
}

pub const SWATCHES: [(&str, u32); 8] = [
    ("冰晶蓝", 0x29b6f2),
    ("机械青", 0x12c7bf),
    ("电竞紫", 0x9662ed),
    ("极光绿", 0x13af7d),
    ("烈焰红", 0xf5436a),
    ("暖阳金", 0xffc83d),
    ("幻影粉", 0xed4ba0),
    ("纯净白", 0xe7ecf2),
];

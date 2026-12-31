//! v1 display preferences and visible readout groups for the isolated pair.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MiniCard {
    Performance,
    Gpu,
    Refresh,
    Brightness,
    Keyboard,
    Battery,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QuickAction {
    Touchpad,
    Win,
    Fn,
    Camera,
    Mic,
    Osd,
    Boost,
    Awake,
    Screen,
}
impl QuickAction {
    pub fn index(self) -> usize {
        match self {
            Self::Touchpad => 0,
            Self::Win => 1,
            Self::Fn => 2,
            Self::Camera => 3,
            Self::Mic => 4,
            Self::Osd => 5,
            Self::Boost => 6,
            Self::Awake => 7,
            Self::Screen => 8,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct MiniLayoutV1 {
    pub version: u64,
    pub top: Vec<MiniCard>,
    pub quick: [Option<QuickAction>; 6],
}
impl Default for MiniLayoutV1 {
    fn default() -> Self {
        use MiniCard::*;
        use QuickAction::*;
        Self {
            version: 1,
            top: vec![Performance, Gpu, Refresh, Brightness, Keyboard, Battery],
            quick: [Boost, Camera, Mic, Win, Awake, Screen].map(Some),
        }
    }
}
impl MiniLayoutV1 {
    pub fn valid(&self) -> bool {
        self.version == 1
            && self.top.len() <= 6
            && self
                .top
                .iter()
                .enumerate()
                .all(|(i, id)| !self.top[..i].contains(id))
            && self
                .quick
                .iter()
                .enumerate()
                .all(|(i, id)| id.is_none() || !self.quick[..i].contains(id))
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum LayoutIssue {
    UnsupportedVersion,
    TooLarge,
    Malformed,
    InvalidItems,
}
#[derive(Default, Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum MiniSource {
    #[default]
    Default,
    Saved,
    Fallback {
        reason: LayoutIssue,
        source_version: Option<u64>,
    },
}
#[derive(Default, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct MiniProjection {
    pub effective: MiniLayoutV1,
    pub source: MiniSource,
}
impl MiniProjection {
    pub fn valid(&self) -> bool {
        self.effective.valid()
            && match self.source {
                MiniSource::Saved => true,
                MiniSource::Default => self.effective == MiniLayoutV1::default(),
                MiniSource::Fallback {
                    reason,
                    source_version,
                } => {
                    self.effective == MiniLayoutV1::default()
                        && match reason {
                            LayoutIssue::UnsupportedVersion => {
                                source_version.is_some_and(|v| v != 1)
                            }
                            LayoutIssue::TooLarge => source_version.is_none(),
                            LayoutIssue::Malformed => matches!(source_version, None | Some(1)),
                            LayoutIssue::InvalidItems => source_version == Some(1),
                        }
                }
            }
    }
}

// These are isolated UI field groups, not production sensor bit positions.
#[derive(Clone, Copy, Default, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Demand(pub u16);
impl Demand {
    pub const CPU_TEMP: u16 = 1;
    pub const CPU_METRICS: u16 = 2;
    pub const GPU_TEMP: u16 = 4;
    pub const GPU_METRICS: u16 = 8;
    pub const VRAM: u16 = 16;
    pub const CPU_FAN: u16 = 32;
    // EC channel 2 is independent of discrete GPU sampling.
    pub const SECOND_FAN: u16 = 64;
    pub const BATTERY: u16 = 128;
    // Full only. A factory target can still yield PL1 when the dGPU sleeps.
    pub const FACTORY: u16 = 256;
    // EC-only PL1. This field must never start an adapter capability probe.
    pub const CPU_PL1: u16 = 512;
    pub const CPU_MINI: u16 = Self::CPU_TEMP | Self::CPU_FAN;
    pub const GPU_FIELDS: u16 = Self::GPU_TEMP | Self::GPU_METRICS | Self::VRAM;
    pub fn for_fans(self, fans: crate::FanTopology) -> Self {
        Self(match fans {
            crate::FanTopology::Unknown => self.0 & !(Self::CPU_FAN | Self::SECOND_FAN),
            crate::FanTopology::Single => self.0 & !Self::SECOND_FAN,
            crate::FanTopology::Dual => self.0,
        })
    }
    pub fn mini_gpu(fans: crate::FanTopology) -> u16 {
        Self::GPU_TEMP
            | if fans == crate::FanTopology::Dual {
                Self::SECOND_FAN
            } else {
                0
            }
    }
    pub const ALL: u16 = Self::CPU_MINI
        | Self::CPU_METRICS
        | Self::GPU_FIELDS
        | Self::SECOND_FAN
        | Self::BATTERY
        | Self::FACTORY
        | Self::CPU_PL1;
    pub fn has(self, field: u16) -> bool {
        self.0 & field != 0
    }
}

impl MiniProjection {
    pub fn replacement_version(&self) -> Option<u64> {
        match self.source {
            MiniSource::Fallback {
                reason: LayoutIssue::UnsupportedVersion,
                source_version,
            } => source_version,
            _ => None,
        }
    }
}

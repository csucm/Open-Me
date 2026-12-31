//! Shared value types and limits for the isolated simulator only.
#![forbid(unsafe_code)]
pub mod charge;
pub mod mini;
pub mod plugin_package;
pub mod plugins;
pub mod power;
pub mod service;
pub mod tiles;
pub use plugin_package::{
    ActiveStaticTheme, NativePluginInfo, PluginPackageClass, ThemeColor, ThemePalette,
};
use serde::{Deserialize, Serialize};

/// Session-only absence of a trustworthy EC mode. Never an index, target or saved mode.
pub const MODE_UNKNOWN: usize = 4;

/// Tongfang factory sub-mode within the shared turbo performance mode.
/// This is a confirmed firmware state, never a guessed preference.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TurboSubmode {
    High,
    Silent,
}

impl TurboSubmode {
    pub fn label(self) -> &'static str {
        match self {
            Self::High => "高能狂暴",
            Self::Silent => "静音狂暴",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TurboSubmodeState {
    pub supported: bool,
    pub variant_changed: bool,
    pub pending: bool,
    #[serde(deserialize_with = "serde::Deserialize::deserialize")]
    pub active: Option<TurboSubmode>,
    #[serde(deserialize_with = "serde::Deserialize::deserialize")]
    pub saved: Option<TurboSubmode>,
}

#[derive(Clone, Copy)]
pub struct Range(pub i32, pub i32, pub i32);
impl Range {
    pub fn valid(self, v: i32) -> bool {
        (self.0..=self.1).contains(&v) && (v - self.0) % self.2 == 0
    }
    pub fn ratio(self, v: i32) -> f32 {
        if self.1 <= self.0 {
            return 0.;
        }
        (v.clamp(self.0, self.1) - self.0) as f32 / (self.1 - self.0) as f32
    }
    pub fn at(self, ratio: f32) -> i32 {
        self.0 + (ratio.clamp(0., 1.) * ((self.1 - self.0) / self.2) as f32).round() as i32 * self.2
    }
}
pub mod baseline;
mod custom;
mod display_color;
mod tuning;
pub use custom::*;
pub use display_color::*;
pub use tuning::*;
// PL1, PL2, PL4, temperature, TGP, dynamic boost, core and memory offsets, fan response.
pub const LIMITS: [Range; 9] = [
    Range(15, 235, 1),
    Range(15, 235, 1),
    Range(35, 255, 1),
    Range(80, 100, 1),
    Range(35, 175, 1),
    Range(0, 35, 1),
    Range(0, 200, 1),
    Range(0, 1000, 5),
    Range(100, 12700, 100),
];
pub const TEMPS: [i32; 8] = [40, 50, 60, 68, 75, 82, 88, 95];
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Tuning {
    pub values: [i32; 9],
    pub temp_limit: bool,
    pub turbo: bool,
    pub boost: bool,
    pub custom_fans: bool,
    pub smooth: bool,
    pub fans: [[u8; 8]; 2],
}
impl Tuning {
    /// Nonzero overclock intent, for consent and availability checks only.
    /// GpuPower::clock_target binds the actual pair, including explicit zero.
    pub fn offsets(&self) -> Option<[i32; 2]> {
        let pair = [self.values[6], self.values[7]];
        (self.turbo && pair != [0, 0]).then_some(pair)
    }

    /// The caller checks the edited value against its effective ceiling. Only move
    /// neighbours required by the ordering, preserving unrelated over-limit drafts.
    pub fn set_power(&mut self, index: usize, value: i32) {
        if index > 2 || !LIMITS[index].valid(value) {
            return;
        }
        let [p1, p2, p4, ..] = &mut self.values;
        match index {
            0 => {
                *p1 = value;
                *p2 = (*p2).max(value);
                *p4 = (*p4).max(*p2 + 20);
            }
            1 => {
                *p2 = value;
                *p1 = (*p1).min(value);
                *p4 = (*p4).max(value + 20);
            }
            2 => {
                *p4 = value;
                *p2 = (*p2).min(value - 20);
                *p1 = (*p1).min(*p2);
            }
            _ => return,
        }
    }
    // A node moves freely. Push or pull its neighbours, never the locked endpoint.
    pub fn set_duty(&mut self, fan: usize, index: usize, value: u8) {
        if index >= 7 || value > 100 {
            return;
        }
        let Some(curve) = self.fans.get_mut(fan) else {
            return;
        };
        for p in &mut curve[..index] {
            *p = (*p).min(value);
        }
        curve[index] = value;
        for p in &mut curve[index + 1..7] {
            *p = (*p).max(value);
        }
        curve[7] = 100;
    }
    pub fn preset(index: usize) -> Self {
        let values = match index {
            0 => [25, 40, 75, 85, 55, 5, 0, 0, 2000],
            2 => [70, 95, 135, 95, 115, 25, 0, 0, 500],
            3 => [55, 80, 120, 95, 100, 20, 0, 0, 500],
            _ => [45, 65, 100, 90, 90, 15, 0, 0, 1000],
        };
        Self {
            values,
            temp_limit: index == 3,
            turbo: index == 2,
            boost: true,
            custom_fans: index == 3,
            smooth: true,
            fans: [
                [15, 24, 32, 42, 54, 66, 84, 100],
                [10, 20, 30, 40, 50, 64, 80, 100],
            ],
        }
    }
    pub fn valid(&self) -> bool {
        self.values.iter().zip(LIMITS).all(|(&v, r)| r.valid(v))
            && self.values[0] <= self.values[1]
            && self.values[2] >= self.values[1] + 20
            && self
                .fans
                .iter()
                .all(|curve| curve[7] == 100 && curve.windows(2).all(|p| p[0] <= p[1]))
    }
}
impl Default for Tuning {
    fn default() -> Self {
        Self::preset(1)
    }
}
pub mod icc;
/// Simulated internal-panel profiles. Never accept an OS profile path.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum IccProfile {
    Factory,
    Srgb,
}
impl IccProfile {
    pub const ALL: [Self; 2] = [Self::Factory, Self::Srgb];
    pub fn label(self) -> &'static str {
        match self {
            Self::Factory => "原厂出厂校色",
            Self::Srgb => "默认 sRGB",
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub icc: IccProfile,
    pub running_gpu: usize,
    pub filter: bool,
    pub color: DisplayColor,
    pub tuning: Tuning,
    pub can_undo: bool,
    /// None selects the current named swatch. Zero is a valid custom black.
    pub custom_rgb: Option<u32>,
    /// Kept by the isolated Core even while the white lamp is off.
    pub last_white_level: i32,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            icc: IccProfile::Srgb,
            running_gpu: 1,
            filter: false,
            color: DisplayColor::default(),
            tuning: Tuning::default(),
            can_undo: false,
            custom_rgb: None,
            last_white_level: 3,
        }
    }
}
impl Preferences {
    pub fn valid(&self) -> bool {
        (1..=8).contains(&self.last_white_level)
            && self.custom_rgb.is_none_or(|rgb| rgb <= 0xffffff)
            && self.running_gpu <= 2
            && self.color.valid()
            && self.tuning.valid()
    }
}

mod lighting;
pub use lighting::*;

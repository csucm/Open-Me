//! Isolated color profiles. No calls to Windows color services.
use super::Range;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum ColorStage {
    #[default]
    Off,
    Simulated,
    Confirmed,
    Unavailable,
    Unconfirmed,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ColorStatus {
    pub matrix: ColorStage,
    pub gamma: ColorStage,
}
impl ColorStatus {
    pub fn applied(self, enabled: bool) -> bool {
        if enabled {
            self.matrix == ColorStage::Confirmed && self.valid(true)
        } else {
            self == Self::default()
        }
    }
    pub fn valid(self, enabled: bool) -> bool {
        use ColorStage::*;
        if !enabled {
            return self == Self::default() || (self.matrix == Unconfirmed && self.gamma == Off);
        }
        matches!(
            (self.matrix, self.gamma),
            (Simulated, Simulated)
                | (
                    Confirmed | Unconfirmed,
                    Confirmed | Off | Unavailable | Unconfirmed
                )
        )
    }
}

// Only positive normal inputs in [1/255, 90] reach this function.
// Normalize to [1,2) so the atanh series has |z| <= 1/3.
// This keeps the colour calculation independent of additional CRT imports.
fn log_positive(x: f64) -> f64 {
    let bits = x.to_bits();
    let exponent = (bits >> 52) as i32 - 1023;
    let m = f64::from_bits((bits & ((1u64 << 52) - 1)) | (1023u64 << 52));
    let z = (m - 1.) / (m + 1.);
    let mut sum = 0.;
    for k in (0..16).rev() {
        sum = 1. / (2 * k + 1) as f64 + z * z * sum;
    }
    exponent as f64 * std::f64::consts::LN_2 + 2. * z * sum
}
// For the bounded temperature and LUT exponents, |n| <= 12.
// Range reduction leaves a residual of at most ln(2)/2.
pub(crate) fn color_power(x: f64, power: f64) -> f64 {
    if x == 0. {
        return 0.;
    }
    let y = power * log_positive(x);
    let n = (y / std::f64::consts::LN_2).round();
    let r = y - n * std::f64::consts::LN_2;
    let mut sum = 1.;
    for k in (1..=14).rev() {
        sum = 1. + r * sum / k as f64;
    }
    f64::from_bits(((n as i32 + 1023) as u64) << 52) * sum
}

#[test]
fn bounded_math_agrees_with_standard_curve_for_every_gamma_and_kelvin() {
    for g in COLOR_LIMITS[3].0..=COLOR_LIMITS[3].1 {
        let lut = gamma_ramp(g).unwrap();
        for (i, v) in lut[0].iter().enumerate() {
            let expected = ((i as f64 / 255.).powf(UNIT as f64 / g as f64) * 65535.).round() as u16;
            assert_eq!(*v, expected, "gamma {g} index {i}");
        }
    }
    for kelvin in 4000..=9000 {
        let t = kelvin as f64 / 100.;
        assert!((log_positive(t) - t.ln()).abs() < 1e-12);
        if t > 66. {
            for p in [-0.13320476, -0.07551485] {
                assert!((color_power(t - 60., p) - (t - 60.).powf(p)).abs() < 1e-12);
            }
        }
    }
}

/// Pure scheme-B colour math. Hardware calls are deliberately kept outside
/// the model crate so these functions remain deterministic and safe to test.
pub fn color_matrix(values: [i32; 7]) -> Option<[f32; 25]> {
    if !values
        .iter()
        .zip(COLOR_LIMITS)
        .all(|(v, r)| (r.0..=r.1).contains(v))
    {
        return None;
    }
    // Blackbody approximation normalized per channel against D65.
    fn white(t: f64) -> [f32; 3] {
        let r = if t <= 66. {
            255.
        } else {
            329.69873 * color_power(t - 60., -0.13320476)
        };
        let g = if t <= 66. {
            99.4708 * log_positive(t) - 161.11957
        } else {
            288.12216 * color_power(t - 60., -0.07551485)
        };
        let b = if t >= 66. {
            255.
        } else {
            138.51773 * log_positive(t - 10.) - 305.0448
        };
        [r, g, b].map(|v| v.clamp(0., 255.) as f32)
    }
    let w = white(values[0] as f64 / 100.);
    let reference = white(65.);
    let s = values[1] as f32 / UNIT as f32;
    let c = values[2] as f32 / UNIT as f32;
    let mut m = [0.; 25];
    for (i, luma) in [0.2126, 0.7152, 0.0722].into_iter().enumerate() {
        for j in 0..3 {
            let gain = values[4 + j] as f32 / UNIT as f32 * w[j] / reference[j];
            m[5 * i + j] = ((1. - s) * luma + if i == j { s } else { 0. }) * gain * c;
        }
    }
    // Zero saturation is intentional grayscale. No output channel may collapse.
    if (0..3).any(|j| (0..3).all(|i| m[5 * i + j] == 0.)) {
        return None;
    }
    m[18] = 1.0;
    let off = 0.5 * (1.0 - c);
    m[20] = off;
    m[21] = off;
    m[22] = off;
    m[24] = 1.0;
    m.iter().all(|v| v.is_finite()).then_some(m)
}
pub fn gamma_ramp(gamma: i32) -> Option<[[u16; 256]; 3]> {
    let exponent = UNIT as f64 / gamma as f64;
    if !(COLOR_LIMITS[3].0..=COLOR_LIMITS[3].1).contains(&gamma) {
        return None;
    }
    let mut out = [[0u16; 256]; 3];
    for i in 0..256 {
        let x = i as f64 / 255.0;
        let v = (color_power(x, exponent).clamp(0.0, 1.0) * 65535.0).round() as u16;
        for c in &mut out {
            c[i] = v;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn channels_are_independent() {
        let mut v = [6500, UNIT, UNIT, UNIT, UNIT, UNIT, UNIT];
        let identity = color_matrix(v).unwrap();
        for i in 0..25 {
            assert_eq!(identity[i], if i % 6 == 0 { 1. } else { 0. });
        }
        v[3] = 4160;
        assert_eq!(color_matrix(v).unwrap(), identity);
        v[0] = 4500;
        assert!(color_matrix(v).unwrap()[12] < 1.);
        v[0] = 9000;
        assert!(color_matrix(v).unwrap()[0] < 1.);
        v = [6500, 0, 1600, 3200, 4800, 3200, 1600];
        let m = color_matrix(v).unwrap();
        assert_eq!(m[20], 0.25);
        assert!((m[0] - 0.2126 * 0.75).abs() < 1e-6);
        for g in [2240, 3200, 4160] {
            let r = gamma_ramp(g).unwrap();
            assert!(r[0].windows(2).all(|a| a[0] < a[1]));
        }
    }
    #[test]
    fn gamma_is_a_single_pure_curve() {
        let unity = gamma_ramp(UNIT).unwrap();
        assert_eq!(unity[0][0], 0);
        assert_eq!(unity[0][255], u16::MAX);
        assert_eq!(unity[0], unity[1]);
        assert_eq!(unity[1], unity[2]);
        assert!(gamma_ramp(0).is_none());
    }
    #[test]
    fn matrix_rejects_non_finite_or_out_of_range_inputs() {
        assert!(color_matrix([6500, UNIT, UNIT, UNIT, UNIT, UNIT, UNIT]).is_some());
        assert!(color_matrix([3999, UNIT, UNIT, UNIT, UNIT, UNIT, UNIT]).is_none());
        assert!(color_matrix([6500, UNIT, UNIT, UNIT, 0, UNIT, UNIT]).is_none());
    }
}

// LCM(128, 100). Preserve all factory fractions and exact 0.01 edits.
pub const UNIT: i32 = 3200;
pub const COLOR_LIMITS: [Range; 7] = [
    Range(4000, 9000, 50),
    Range(0, 2 * UNIT, 32),
    Range(1600, 4800, 32),
    Range(2240, 4160, 32),
    Range(1600, 4800, 32),
    Range(1600, 4800, 32),
    Range(1600, 4800, 32),
];
type Values = [i32; 7];
#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ColorId {
    #[default]
    PresetVibrant,
    PresetInternet,
    PresetVideo,
    PresetLowblue,
    PresetCinema,
    PresetPhoto,
    PresetCustom,
}
use ColorId::*;
pub const BUILTINS: [ColorId; 6] = [
    PresetVibrant,
    PresetInternet,
    PresetVideo,
    PresetLowblue,
    PresetCinema,
    PresetPhoto,
];

impl ColorId {
    pub fn name(self) -> &'static str {
        match self {
            PresetVibrant => "多彩鲜艳",
            PresetInternet => "上网模式",
            PresetVideo => "视频模式",
            PresetLowblue => "低蓝光护眼",
            PresetCinema => "影院模式",
            PresetPhoto => "照片模式",
            PresetCustom => "用户自定义",
        }
    }
    pub fn factory(self) -> Option<Values> {
        // OpenRevo 0.7.4 display_tuning::get_builtin_presets, without brightness.
        let (kelvin, saturation, [r, g, b]) = match self {
            PresetVibrant => (6500, 4800, [128, 128, 128]),
            PresetInternet => (6500, UNIT, [98, 88, 114]),
            PresetVideo => (6500, UNIT, [110, 119, 114]),
            PresetLowblue => (5000, UNIT, [128, 128, 128]),
            PresetCinema => (6000, UNIT, [107, 119, 116]),
            PresetPhoto => (6500, UNIT, [98, 129, 114]),
            PresetCustom => return None,
        };
        Some([kelvin, saturation, UNIT, UNIT, r * 25, g * 25, b * 25])
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DisplayColor {
    pub selected: ColorId,
    builtin: [Values; 6],
    custom: Option<Values>,
}
impl Default for DisplayColor {
    fn default() -> Self {
        Self {
            selected: PresetVibrant,
            builtin: BUILTINS.map(|id| id.factory().expect("factory profile")),
            custom: None,
        }
    }
}
impl DisplayColor {
    pub fn ids(&self) -> impl Iterator<Item = ColorId> {
        BUILTINS
            .into_iter()
            .chain(self.custom.map(|_| PresetCustom))
    }
    pub fn valid(&self) -> bool {
        self.ids().any(|id| id == self.selected)
            && self.builtin.iter().chain(self.custom.iter()).all(|values| {
                values
                    .iter()
                    .zip(COLOR_LIMITS)
                    .all(|(v, r)| (r.0..=r.1).contains(v))
            })
    }
    pub fn active(&self) -> &Values {
        if self.selected == PresetCustom {
            self.custom.as_ref().expect("validated custom profile")
        } else {
            &self.builtin[self.selected as usize]
        }
    }
    /// Populate an imported preset without changing the current selection.
    pub fn import_preset(&mut self, id: ColorId, values: Values) -> bool {
        if !values
            .iter()
            .zip(COLOR_LIMITS)
            .all(|(v, r)| (r.0..=r.1).contains(v))
        {
            return false;
        }
        if id == PresetCustom {
            self.custom = Some(values)
        } else {
            self.builtin[id as usize] = values
        }
        true
    }
    pub fn replace(&mut self, id: ColorId, values: Values) -> bool {
        if self.selected != id {
            return false;
        }
        if id == PresetCustom {
            if self.custom.is_none() {
                return false;
            }
            self.custom = Some(values);
        } else {
            self.builtin[id as usize] = values;
        }
        true
    }
}

//! Convert the supported subset of a 0.7.4 bundle into resident settings.
//! Each store owns its input files and decodes the bundle before conversion.
use crate::Settings;
use openme_model::{
    mini::MiniLayoutV1, tiles::TileOrder, ColorId, DisplayColor, IccProfile, Tuning, COLOR_LIMITS,
    TEMPS, UNIT,
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bundle {
    source: String,
    #[serde(rename = "config.json")]
    app: App,
    #[serde(rename = "overview-layout.json", default)]
    tiles: TileOrder,
    #[serde(rename = "mini-layout.json", default)]
    mini: MiniLayoutV1,
    #[serde(default)]
    profiles: Vec<Preset>,
    #[serde(rename = "display_tuning.json")]
    display: Option<Display>,
    // Explicit fixture metadata only. Never accept an ICC filename or bytes.
    icc: Option<IccProfile>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct App {
    power_mode: Option<u8>,
    battery_limit: Option<u8>,
    auto_min_refresh_on_battery: Option<bool>,
    active_profile_id: Option<String>,
    // 0.7.4 read_config_document discards both; profiles are authoritative.
    #[serde(rename = "custom_profile")]
    _obsolete: Option<serde::de::IgnoredAny>,
    #[serde(rename = "hardware_snapshot")]
    _hardware: Option<serde::de::IgnoredAny>,
    touchpad_enabled: Option<bool>,
    win_key_locked: Option<bool>,
    fn_lock_enabled: Option<bool>,
    camera_enabled: Option<bool>,
    mic_enabled: Option<bool>,
    osd_enabled: Option<bool>,
    fan_boost: Option<bool>,
    keep_awake_enabled: Option<bool>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preset {
    id: String,
    name: String,
    is_builtin: bool,
    profile: Profile,
    #[serde(rename = "file_name")]
    _file: Option<String>,
    #[serde(rename = "icon_key")]
    _icon: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Point {
    temp: i32,
    duty: u8,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    cpu_pl1_watts: i32,
    cpu_pl2_watts: i32,
    cpu_pl4_watts: i32,
    cpu_temp_target: Option<i32>,
    gpu_ctgp_watts: Option<i32>,
    gpu_db_watts: Option<i32>,
    gpu_core_offset_mhz: Option<i32>,
    gpu_mem_offset_mhz: Option<i32>,
    fan_ramp_speed_ms: Option<i32>,
    cpu_temp_target_enabled: Option<bool>,
    gpu_super_perf: Option<bool>,
    gpu_db_enabled: Option<bool>,
    fan_ramp_rate: Option<bool>,
    fan_curve_enabled: Option<bool>,
    cpu_fan_curve: Option<[Point; 8]>,
    gpu_fan_curve: Option<[Point; 8]>,
    #[serde(rename = "bios_oc_enabled")]
    _bios: Option<bool>,
    #[serde(rename = "gpu_ctgp_enabled")]
    _ctgp: Option<bool>,
    #[serde(rename = "fan_isolated_output")]
    _isolated: Option<bool>,
    #[serde(rename = "fan_curve_linked")]
    _linked: Option<bool>,
}
impl Profile {
    fn project(self, mut base: Tuning) -> Option<Tuning> {
        base.values[..3].copy_from_slice(&[
            self.cpu_pl1_watts,
            self.cpu_pl2_watts,
            self.cpu_pl4_watts,
        ]);
        for (v, value) in base.values[3..].iter_mut().zip([
            self.cpu_temp_target,
            self.gpu_ctgp_watts,
            self.gpu_db_watts,
            self.gpu_core_offset_mhz,
            self.gpu_mem_offset_mhz,
            self.fan_ramp_speed_ms,
        ]) {
            if let Some(value) = value {
                *v = value
            }
        }
        base.temp_limit = self.cpu_temp_target_enabled.unwrap_or(base.temp_limit);
        base.turbo = self.gpu_super_perf.unwrap_or(base.turbo);
        base.boost = self.gpu_db_enabled.unwrap_or(base.boost);
        base.smooth = self.fan_ramp_rate.unwrap_or(base.smooth);
        base.custom_fans = self.fan_curve_enabled.unwrap_or(base.custom_fans);
        for (fan, curve) in [self.cpu_fan_curve, self.gpu_fan_curve]
            .into_iter()
            .enumerate()
        {
            if let Some(points) = curve {
                if points.iter().zip(TEMPS).any(|(p, t)| p.temp != t) {
                    return None;
                }
                base.fans[fan] = points.map(|p| p.duty);
            }
        }
        base.valid().then_some(base)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Display {
    enabled: bool,
    active_preset_id: ColorId,
    custom_preset: Option<Color>,
    #[serde(default)]
    preset_overrides: Overrides,
}
// Decode a map without accepting duplicate preset IDs.
#[derive(Default)]
struct Overrides(Vec<Color>);
impl<'de> Deserialize<'de> for Overrides {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Overrides;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("distinct built-in preset IDs")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                mut m: M,
            ) -> Result<Overrides, M::Error> {
                let mut v = Overrides::default();
                while let Some((key, c)) = m.next_entry::<ColorId, Color>()? {
                    if c.id != key
                        || key == ColorId::PresetCustom
                        || v.0.iter().any(|p| p.id == key)
                    {
                        return Err(serde::de::Error::custom("invalid override"));
                    }
                    v.0.push(c);
                }
                Ok(v)
            }
        }
        d.deserialize_map(Visitor)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Color {
    id: ColorId,
    color_temp_k: u32,
    saturation: f64,
    contrast: f64,
    gamma: f64,
    gain_r: f64,
    gain_g: f64,
    gain_b: f64,
    #[serde(rename = "name")]
    _name: Option<String>,
    #[serde(rename = "author")]
    _author: Option<String>,
    #[serde(rename = "brightness_pct")]
    _brightness: Option<f64>,
    is_builtin: Option<bool>,
}
impl Color {
    fn import(self, out: &mut DisplayColor) -> Option<()> {
        if self.is_builtin == Some(self.id == ColorId::PresetCustom) {
            return None;
        }
        let mut v = [0; 7];
        for (i, n) in [
            self.color_temp_k as f64,
            self.saturation,
            self.contrast,
            self.gamma,
            self.gain_r,
            self.gain_g,
            self.gain_b,
        ]
        .into_iter()
        .enumerate()
        {
            let n = if i == 0 { n } else { n * UNIT as f64 };
            let r = COLOR_LIMITS[i];
            if !(r.0 as f64..=r.1 as f64).contains(&n) {
                return None;
            }
            v[i] = n.round() as i32;
        }
        out.import_preset(self.id, v).then_some(())
    }
}

pub fn migrate(mut b: Bundle) -> Option<Settings> {
    if b.source != "0.7.4" || b.profiles.len() > 12 {
        return None;
    }
    let a = b.app;
    let mut c = Settings {
        tiles: b.tiles,
        mini: b.mini,
        ..Default::default()
    };
    c.mode = a.power_mode.unwrap_or(2).checked_sub(1)? as usize;
    c.battery_limit = a.battery_limit.unwrap_or(80);
    c.low_refresh = a.auto_min_refresh_on_battery.unwrap_or(false);
    for (value, old) in c.toggles.iter_mut().zip([
        a.touchpad_enabled,
        a.win_key_locked,
        a.fn_lock_enabled,
        a.camera_enabled,
        a.mic_enabled,
        a.osd_enabled,
        a.fan_boost,
        a.keep_awake_enabled,
    ]) {
        if let Some(v) = old {
            *value = v
        }
    }
    if let Some(icc) = b.icc {
        c.icc = icc
    }
    if let Some(display) = b.display {
        c.filter = display.enabled;
        for p in display.preset_overrides.0 {
            p.import(&mut c.color)?
        }
        if let Some(p) = display.custom_preset {
            if p.id != ColorId::PresetCustom {
                return None;
            }
            p.import(&mut c.color)?;
        }
        c.color.selected = display.active_preset_id;
    }
    // Stable generated IDs independent of source enumeration order.
    b.profiles.sort_by(|a, b| a.id.cmp(&b.id));
    let mut ids = BTreeSet::new();
    let mut aliases: BTreeMap<String, String> = c
        .book
        .items
        .iter()
        .map(|p| (p.id.clone(), p.id.clone()))
        .collect();
    for p in b.profiles {
        if p.id.is_empty() || p.id.len() > 128 || !ids.insert(p.id.clone()) {
            return None;
        }
        if p.is_builtin {
            let i = c
                .book
                .items
                .iter()
                .position(|v| v.builtin && v.id == p.id)?;
            c.presets[i] = p.profile.project(c.presets[i])?;
            c.book.items[i].name = p.name;
        } else {
            if aliases.contains_key(&p.id) {
                return None;
            }
            let t = p.profile.project(Tuning::default())?;
            if !c.book.create(&p.name, t) {
                return None;
            }
            aliases.insert(p.id, c.book.active.clone());
            c.presets.push(t);
        }
    }
    let active = a
        .active_profile_id
        .as_deref()
        .unwrap_or("preset_silent_beast");
    c.book.active = aliases.get(active)?.clone();
    let i = c.book.items.iter().position(|p| p.id == c.book.active)?;
    c.book.saved = c.presets[i];
    // A saved preset does not establish the last applied tuning values.
    c.valid().then_some(c)
}

//! Pure, closed plugin package and static theme values shared by Core and UI.
//! File enumeration, path pinning and digest I/O remain in the host/adapter.
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const STATIC_SURFACES: [&str; 4] = ["main", "mini", "menu", "dialog"];
pub const STATIC_MODES: [&str; 2] = ["light", "dark"];
pub const STATIC_TOKENS: [&str; 8] = [
    "background",
    "surface",
    "border",
    "text",
    "muted",
    "accent",
    "tint",
    "subtle",
];

pub const SUMMARY: &str = "state.summary.read";
pub const POWER: &str = "state.power.read";
pub const CONFIG: &str = "config.own";
pub const VIEW: &str = "ui.view";
pub const NAVIGATE: &str = "ui.navigate";
pub const BACKGROUND: &str = "lifecycle.background";
pub const PERFORMANCE: &str = "hardware.performance.set";
pub const FAN: &str = "hardware.fanBoost.set";
pub const BATTERY: &str = "hardware.battery.limit.set";
pub const THEME: &str = "ui.theme";
pub const PLUGIN_PERMISSIONS: [&str; 14] = [
    SUMMARY,
    POWER,
    CONFIG,
    VIEW,
    NAVIGATE,
    BACKGROUND,
    PERFORMANCE,
    FAN,
    BATTERY,
    "ui.navigation.contribute",
    THEME,
    "ui.motion",
    "input.mapping",
    "control.policy",
];
pub const SURFACES: [&str; 5] = ["main", "mini", "osd", "menu", "dialog"];

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub enum PluginPackageClass {
    StaticTheme,
    CodePackage,
    Invalid,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThemeColor {
    pub surface: String,
    pub mode: String,
    pub token: String,
    pub value: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThemePalette {
    pub background: u32,
    pub surface: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub tint: u32,
    pub subtle: u32,
    pub input_bg: u32,
    pub input_edge: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActiveStaticTheme {
    pub plugin_id: String,
    pub digest: String,
    pub palettes: [[ThemePalette; 2]; 4],
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NativePluginInfo {
    pub plugin_id: String,
    pub name: String,
    pub version: String,
    pub digest: String,
    pub class: PluginPackageClass,
    pub enabled: bool,
    pub granted: bool,
    pub active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
}

/// The file-facing plugin contract shared by isolated validation and the
/// candidate scanner. JSON parsing remains at the caller so it can enforce a
/// bounded depth before deserializing this closed shape.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginManifest {
    pub api_major: i32,
    pub id: String,
    pub name: String,
    pub version: String,
    pub entry_assembly: String,
    pub entry_type: String,
    pub permissions: Vec<String>,
    pub background: bool,
    #[serde(default)]
    pub platform: Option<PluginPlatform>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub minimum_api_minor: i32,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginPlatform {
    pub schema_version: i32,
    pub runtime: String,
    pub required_capabilities: Vec<String>,
    pub optional_capabilities: Vec<String>,
    pub contributions: PluginContributions,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginContributions {
    #[serde(default)]
    pub pages: Vec<Page>,
    pub theme: Vec<ThemeColor>,
    #[serde(default)]
    pub motions: Vec<Motion>,
    #[serde(default)]
    pub keys: Vec<Key>,
    #[serde(default)]
    pub policies: Vec<Policy>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Page {
    pub id: String,
    pub title: String,
    pub show_in_navigation: bool,
    pub view: View,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Motion {
    pub surface: String,
    pub trigger: String,
    pub steps: Vec<Step>,
}
fn easing() -> String {
    "easeOut".into()
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Step {
    pub property: String,
    pub from: f64,
    pub to: f64,
    pub duration_ms: i32,
    #[serde(default)]
    pub delay_ms: i32,
    #[serde(default = "easing")]
    pub easing: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Key {
    pub event: String,
    pub action: Action,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Policy {
    pub id: String,
    pub resource: String,
    pub condition: String,
    pub action: Action,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Action {
    pub action: String,
    pub arguments: Arguments,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct View {
    pub title: String,
    pub controls: Vec<Control>,
}
fn yes() -> bool {
    true
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Control {
    pub id: String,
    pub kind: String,
    pub label: String,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub choices: Option<Vec<Choice>>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Choice {
    pub value: String,
    pub label: String,
}
impl View {
    pub fn validate(&self) -> Result<(), String> {
        if !text(&self.title, 1, 120)
            || self.controls.len() > 32
            || !unique(self.controls.iter().map(|c| c.id.as_str()))
        {
            return Err("无效插件页面".into());
        }
        for c in &self.controls {
            if !identifier(&c.id)
                || !matches!(c.kind.as_str(), "text" | "button" | "toggle" | "choice")
                || !text(&c.label, 0, 160)
                || c.value.as_ref().is_some_and(|v| !text(v, 0, 1024))
            {
                return Err("无效插件控件".into());
            }
            if c.kind == "toggle" && !matches!(c.value.as_deref(), Some("true" | "false")) {
                return Err("无效开关值".into());
            }
            if c.kind == "choice" {
                let choices = c
                    .choices
                    .as_ref()
                    .filter(|v| (1..=12).contains(&v.len()))
                    .ok_or("无效选择项")?;
                if choices
                    .iter()
                    .any(|v| !identifier(&v.value) || !text(&v.label, 1, 80))
                    || !unique(choices.iter().map(|v| v.value.as_str()))
                    || !choices.iter().any(|v| Some(&v.value) == c.value.as_ref())
                {
                    return Err("无效选择项".into());
                }
            } else if c.choices.is_some() {
                return Err("非选择控件不能附带选项".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Arguments {
    Mode(i64),
    Enabled(bool),
    Percent(i64),
    Page(String),
}
impl Action {
    pub fn permission(&self, navigate: bool) -> Option<&'static str> {
        match (self.action.as_str(), &self.arguments) {
            ("performance.set", Arguments::Mode(1..=3)) => Some(PERFORMANCE),
            ("fanBoost.set", Arguments::Enabled(_)) => Some(FAN),
            ("battery.limit.set", Arguments::Percent(60 | 80 | 100)) => Some(BATTERY),
            ("ui.navigate", Arguments::Page(v))
                if navigate
                    && matches!(
                        v.as_str(),
                        "overview" | "display" | "power" | "devices" | "settings"
                    ) =>
            {
                Some(NAVIGATE)
            }
            _ => None,
        }
    }
    pub fn resource(&self) -> &str {
        match self.action.as_str() {
            "performance.set" => "performance",
            "fanBoost.set" => "fanBoost",
            "battery.limit.set" => "battery.limit",
            _ => "",
        }
    }
}
impl PluginPlatform {
    pub fn validate(&self, permissions: &[String]) -> Result<(), String> {
        if self.schema_version != 1
            || !matches!(self.runtime.as_str(), "static" | "worker")
            || self.required_capabilities.len() > 64
            || self.optional_capabilities.len() > 64
            || self
                .required_capabilities
                .iter()
                .chain(&self.optional_capabilities)
                .any(|s| !capability(s))
            || !unique(
                self.required_capabilities
                    .iter()
                    .chain(&self.optional_capabilities)
                    .map(String::as_str),
            )
        {
            return Err("无效插件平台声明".into());
        }
        let v = &self.contributions;
        if v.pages.len() > 8
            || v.theme.len() > 80
            || v.motions.len() > 24
            || v.keys.len() > 16
            || v.policies.len() > 8
        {
            return Err("插件贡献超过预算".into());
        }
        let mut resources = HashSet::new();
        let mut claim = |key: String| {
            if resources.insert(key) {
                Ok(())
            } else {
                Err("插件资源重复声明".to_owned())
            }
        };
        let require = |key: &str| {
            if permissions.iter().any(|p| p == key) {
                Ok(())
            } else {
                Err(format!("插件声明缺少权限：{key}"))
            }
        };
        for p in &v.pages {
            if !identifier(&p.id) || !text(&p.title, 1, 80) {
                return Err("无效插件导航页".into());
            }
            p.view.validate()?;
            claim(format!("page.{}", p.id))?;
            require(VIEW)?;
            if p.show_in_navigation {
                require("ui.navigation.contribute")?;
            }
        }
        for c in &v.theme {
            if !SURFACES.contains(&c.surface.as_str())
                || !matches!(c.mode.as_str(), "light" | "dark")
                || !STATIC_TOKENS.contains(&c.token.as_str())
                || parse_rgb(&c.value).is_none()
            {
                return Err("无效主题颜色".into());
            }
            claim(format!("theme.{}.{}.{}", c.surface, c.mode, c.token))?;
            require(THEME)?;
        }
        for motion in &v.motions {
            if !SURFACES.contains(&motion.surface.as_str())
                || !matches!(
                    motion.trigger.as_str(),
                    "enter" | "exit" | "press" | "release"
                )
                || !(1..=8).contains(&motion.steps.len())
            {
                return Err("无效插件动效".into());
            }
            claim(format!("motion.{}.{}", motion.surface, motion.trigger))?;
            let mut properties = HashSet::new();
            for s in &motion.steps {
                if !(50..=500).contains(&s.duration_ms)
                    || !(0..=250).contains(&s.delay_ms)
                    || s.delay_ms + s.duration_ms > 600
                    || !matches!(s.easing.as_str(), "linear" | "easeIn" | "easeOut")
                    || !s.from.is_finite()
                    || !s.to.is_finite()
                    || !properties.insert(&s.property)
                {
                    return Err("无效动效参数".into());
                }
                let valid = match s.property.as_str() {
                    "opacity" => (0.0..=1.0).contains(&s.from) && (0.0..=1.0).contains(&s.to),
                    "translateX" | "translateY" => s.from.abs() <= 16.0 && s.to.abs() <= 16.0,
                    "scale" => (0.96..=1.04).contains(&s.from) && (0.96..=1.04).contains(&s.to),
                    _ => false,
                };
                if !valid
                    || matches!(motion.trigger.as_str(), "enter" | "release")
                        && s.to
                            != if matches!(s.property.as_str(), "opacity" | "scale") {
                                1.0
                            } else {
                                0.0
                            }
                {
                    return Err("动效目标越界".into());
                }
            }
            require("ui.motion")?;
        }
        for key in &v.keys {
            if key.event != "input.mode-key" {
                return Err("未知按键事件".into());
            }
            let permission = key.action.permission(false).ok_or("无效按键动作")?;
            require(permission)?;
            require("input.mapping")?;
            claim(format!("key.{}", key.event))?;
        }
        for p in &v.policies {
            if !identifier(&p.id)
                || !matches!(p.condition.as_str(), "always" | "on-ac" | "on-battery")
                || p.resource.is_empty()
                || p.resource != p.action.resource()
            {
                return Err("无效策略声明".into());
            }
            let permission = p.action.permission(false).ok_or("无效策略动作")?;
            require(permission)?;
            require("control.policy")?;
            claim(format!("policy-id.{}", p.id))?;
            claim(format!("policy.{}", p.resource))?;
        }
        Ok(())
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Approval {
    pub version: i32,
    pub plugin_id: String,
    pub package_digest: String,
    pub permissions: Vec<String>,
}

impl Approval {
    pub fn validate(&self) -> bool {
        self.version == 1
            && identifier(&self.plugin_id)
            && hex_digest(&self.package_digest)
            && self.permissions.len() <= 16
            && self
                .permissions
                .iter()
                .all(|p| PLUGIN_PERMISSIONS.contains(&p.as_str()))
            && unique(self.permissions.iter().map(String::as_str))
    }
}

impl PluginManifest {
    pub fn runtime(&self) -> &str {
        self.platform
            .as_ref()
            .map(|p| p.runtime.as_str())
            .unwrap_or("worker")
    }

    pub fn validate(&self, has_entry_assembly: bool) -> Result<(), &'static str> {
        if self.api_major != 1
            || !identifier(&self.id)
            || !text(&self.name, 1, 80)
            || self.description.as_ref().is_some_and(|v| !text(v, 0, 512))
            || self.author.as_ref().is_some_and(|v| !text(v, 0, 80))
            || !version(&self.version)
            || !(0..=2).contains(&self.minimum_api_minor)
            || self.permissions.len() > 16
            || self
                .permissions
                .iter()
                .any(|p| !PLUGIN_PERMISSIONS.contains(&p.as_str()))
            || !unique(self.permissions.iter().map(String::as_str))
            || self.background && !self.permissions.iter().any(|p| p == "lifecycle.background")
        {
            return Err("invalid plugin manifest");
        }

        let static_runtime = self.runtime() == "static";
        if static_runtime {
            if !self.entry_assembly.is_empty() || !self.entry_type.is_empty() || self.background {
                return Err("invalid static entry");
            }
        } else if !filename(&self.entry_assembly)
            || !self.entry_assembly.to_ascii_lowercase().ends_with(".dll")
            || !has_entry_assembly
            || !text(&self.entry_type, 1, 160)
            || !self
                .entry_type
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_'))
        {
            return Err("invalid plugin entry");
        }

        let Some(platform) = &self.platform else {
            return Ok(());
        };
        platform
            .validate(&self.permissions)
            .map_err(|_| "invalid plugin platform")
    }

    pub fn native_theme(
        &self,
        digest: &str,
        has_dll: bool,
    ) -> Result<Option<ActiveStaticTheme>, &'static str> {
        let Some(p) = &self.platform else {
            return Ok(None);
        };
        let c = &p.contributions;
        if p.runtime != "static"
            || has_dll
            || self.permissions != ["ui.theme"]
            || p.required_capabilities
                .iter()
                .chain(&p.optional_capabilities)
                .any(|v| v != THEME)
            || !c.pages.is_empty()
            || !c.motions.is_empty()
            || !c.keys.is_empty()
            || !c.policies.is_empty()
        {
            return Ok(None);
        }
        static_theme(
            &self.id,
            digest,
            &self.permissions,
            &self.entry_assembly,
            &self.entry_type,
            self.background,
            &c.theme,
        )
        .map(Some)
    }
}

pub fn digest_lines(files: &std::collections::BTreeMap<String, String>) -> String {
    files
        .iter()
        .map(|(name, hash)| format!("{name}:{hash}"))
        .collect::<Vec<_>>()
        .join("\n")
}

impl NativePluginInfo {
    pub fn valid(&self) -> bool {
        identifier(&self.plugin_id)
            && !reserved(&self.plugin_id)
            && hex_digest(&self.digest)
            && version(&self.version)
            && display_text(&self.name, 1, 80)
            && self.author.as_ref().is_none_or(|s| display_text(s, 0, 80))
            && self
                .description
                .as_ref()
                .is_none_or(|s| display_text(s, 0, 512))
            && self.active == self.enabled
            && (!self.active || self.granted)
            && (self.class == PluginPackageClass::StaticTheme
                || self.class == PluginPackageClass::CodePackage
                    && !self.enabled
                    && !self.granted
                    && !self.active)
    }
}

fn display_text(s: &str, min: usize, max: usize) -> bool {
    text(s, min, max)
        && !s.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

impl ActiveStaticTheme {
    pub fn valid(&self) -> bool {
        identifier(&self.plugin_id)
            && hex_digest(&self.digest)
            && self
                .palettes
                .iter()
                .flat_map(|surface| surface.iter().enumerate())
                .all(|(mode, palette)| valid_palette(palette, mode == 1))
    }
}

pub fn static_theme(
    plugin_id: &str,
    digest: &str,
    permissions: &[String],
    entry_assembly: &str,
    entry_type: &str,
    background: bool,
    colors: &[ThemeColor],
) -> Result<ActiveStaticTheme, &'static str> {
    if !identifier(plugin_id)
        || !hex_digest(digest)
        || permissions != ["ui.theme"]
        || !entry_assembly.is_empty()
        || !entry_type.is_empty()
        || background
        || colors.is_empty()
        || colors.len() > 64
    {
        return Err("invalid static theme declaration");
    }
    let mut out = [[default_palette(false); 2]; 4];
    for (surface_index, _surface) in STATIC_SURFACES.iter().enumerate() {
        for (mode_index, _mode) in STATIC_MODES.iter().enumerate() {
            let defaults = default_palette(mode_index == 1);
            let mut values = [
                Some(defaults.background),
                Some(defaults.surface),
                Some(defaults.border),
                Some(defaults.text),
                Some(defaults.muted),
                Some(defaults.accent),
                Some(defaults.tint),
                Some(defaults.subtle),
            ];
            let mut seen = [false; 8];
            for color in colors {
                let Some(color_surface) = STATIC_SURFACES.iter().position(|s| *s == color.surface)
                else {
                    return Err("invalid theme surface");
                };
                let Some(color_mode) = STATIC_MODES.iter().position(|m| *m == color.mode) else {
                    return Err("invalid theme mode");
                };
                let token = STATIC_TOKENS
                    .iter()
                    .position(|t| *t == color.token)
                    .ok_or("invalid theme token")?;
                if color_surface != surface_index || color_mode != mode_index {
                    continue;
                }
                if seen[token] {
                    return Err("duplicate theme token");
                }
                seen[token] = true;
                values[token] = Some(parse_rgb(&color.value).ok_or("invalid theme color")?);
            }
            let [background, surface, border, text, muted, accent, tint, subtle] =
                values.map(|value| value.expect("default palette is complete"));
            let input_bg = surface;
            if contrast(text, input_bg) < 4.5
                || [background, surface, tint, subtle]
                    .into_iter()
                    .any(|bg| contrast(text, bg) < 4.5)
                || contrast(muted, background) < 4.5
                || contrast(muted, surface) < 4.5
                || contrast(accent, if mode_index == 0 { 0xffffff } else { 0x171b24 }) < 4.5
                || contrast(accent, tint) < 3.0
            {
                return Err("theme contrast");
            }
            let input_edge = if contrast(border, input_bg) >= 3.0 {
                border
            } else if contrast(accent, input_bg) >= 3.0 {
                accent
            } else {
                let fallback = defaults.input_edge;
                if contrast(fallback, input_bg) < 3.0 {
                    return Err("input edge contrast");
                }
                fallback
            };
            out[surface_index][mode_index] = ThemePalette {
                background,
                surface,
                border,
                text,
                muted,
                accent,
                tint,
                subtle,
                input_bg,
                input_edge,
            };
        }
    }
    Ok(ActiveStaticTheme {
        plugin_id: plugin_id.into(),
        digest: digest.into(),
        palettes: out,
    })
}

pub fn contrast(foreground: u32, background: u32) -> f64 {
    let lum = |rgb: u32| {
        let channel = |shift: u32| {
            let c = ((rgb >> shift) & 0xff) as f64 / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                crate::display_color::color_power((c + 0.055) / 1.055, 2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    };
    let (a, b) = (lum(foreground), lum(background));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn valid_palette(p: &ThemePalette, dark: bool) -> bool {
    [
        p.background,
        p.surface,
        p.border,
        p.text,
        p.muted,
        p.accent,
        p.tint,
        p.subtle,
        p.input_bg,
        p.input_edge,
    ]
    .iter()
    .all(|rgb| *rgb <= 0xffffff)
        && [p.border, p.accent, default_palette(dark).input_edge]
            .into_iter()
            .find(|edge| contrast(*edge, p.surface) >= 3.0)
            == Some(p.input_edge)
        && p.input_bg == p.surface
        && contrast(p.text, p.input_bg) >= 4.5
        && contrast(p.text, p.background) >= 4.5
        && contrast(p.text, p.tint) >= 4.5
        && contrast(p.text, p.subtle) >= 4.5
        && contrast(p.muted, p.background) >= 4.5
        && contrast(p.muted, p.surface) >= 4.5
        && contrast(p.accent, if dark { 0x171b24 } else { 0xffffff }) >= 4.5
        && contrast(p.accent, p.tint) >= 3.0
        && contrast(p.input_edge, p.input_bg) >= 3.0
}

fn default_palette(dark: bool) -> ThemePalette {
    let (background, surface, border, text, muted, accent, tint, subtle, input_bg, input_edge) =
        if dark {
            (
                0x171b24, 0x252b37, 0x3d4451, 0xeef1f8, 0xacb6c8, 0x92b9ff, 0x333d51, 0x343c4b,
                0x1e2430, 0x454e5e,
            )
        } else {
            (
                0xeceef2, 0xf8f9fb, 0xdcdfe4, 0x242b38, 0x5f697a, 0x3468ce, 0xdfe6f5, 0xe8ecf2,
                0xffffff, 0xcfd5df,
            )
        };
    ThemePalette {
        background,
        surface,
        border,
        text,
        muted,
        accent,
        tint,
        subtle,
        input_bg,
        input_edge,
    }
}

pub fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && matches!(s.as_bytes()[0], b'a'..=b'z' | b'0'..=b'9')
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
}

fn text(s: &str, min: usize, max: usize) -> bool {
    let n = s.encode_utf16().count();
    n >= min && n <= max
}

fn capability(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 96
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
}

fn reserved(s: &str) -> bool {
    let stem = s.split('.').next().unwrap_or_default().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "NUL" | "AUX" | "PRN")
        || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']))
}

pub fn filename(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 120
        && !s.starts_with('.')
        && !s.ends_with('.')
        && !reserved(s)
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

fn version(s: &str) -> bool {
    s.len() <= 32
        && (2..=4).contains(&s.split('.').count())
        && s.split('.').all(|n| {
            !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) && n.parse::<i32>().is_ok()
        })
}

fn unique<'a>(values: impl IntoIterator<Item = &'a str>) -> bool {
    let mut seen = HashSet::new();
    values.into_iter().all(|value| seen.insert(value))
}

pub fn hex_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

fn parse_rgb(s: &str) -> Option<u32> {
    (s.len() == 6 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(s, 16).ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn q70_all_surfaces_and_modes_check_contrast_and_derive_edges() {
        assert!(!identifier("Alpha") && !identifier("-a") && identifier("a_0"));
        for surface in STATIC_SURFACES {
            for mode in STATIC_MODES {
                let color = |key: &str, v: &str| ThemeColor {
                    surface: surface.into(),
                    mode: mode.into(),
                    token: key.into(),
                    value: v.into(),
                };
                let make = |colors: &[ThemeColor]| {
                    static_theme(
                        "theme",
                        &"A".repeat(64),
                        &["ui.theme".into()],
                        "",
                        "",
                        false,
                        colors,
                    )
                };
                let dark = mode == "dark";
                let side = usize::from(dark);
                let index = STATIC_SURFACES.iter().position(|v| *v == surface).unwrap();
                let border = color("border", if dark { "FFFFFF" } else { "000000" });
                let t = make(&[border.clone()]).unwrap();
                let p = t.palettes[index][side];
                assert!(t.valid());
                assert_eq!((p.input_bg, p.input_edge), (p.surface, p.border));
                assert!(make(&[border.clone(), border]).is_err());
                for key in ["text", "muted", "accent"] {
                    assert!(make(&[color(key, if dark { "171B24" } else { "FFFFFF" })]).is_err());
                }
                let mut t =
                    make(&[color("border", if dark { "252b37" } else { "f8f9fb" })]).unwrap();
                let p = &mut t.palettes[index][side];
                assert_eq!(p.input_edge, p.accent);
                p.border |= 0x1000000;
                assert!(!t.valid());
            }
        }
        let custom = |surface: &str| {
            let colors = [
                ("surface", surface),
                ("border", surface),
                ("muted", "000000"),
                ("text", "000000"),
                ("accent", "707070"),
            ]
            .map(|(token, value)| ThemeColor {
                surface: "dialog".into(),
                mode: "light".into(),
                token: token.into(),
                value: value.into(),
            });
            static_theme(
                "theme",
                &"0".repeat(64),
                &["ui.theme".into()],
                "",
                "",
                false,
                &colors,
            )
        };
        assert_eq!(
            custom("777777").unwrap().palettes[3][0].input_edge,
            default_palette(false).input_edge
        );
        assert!(custom("999999").is_err());
    }
    #[test]
    fn contrast_is_monotonic_for_input_values() {
        for byte in 0..=255 {
            let c = byte as f64 / 255.;
            let linear = if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            };
            assert!((contrast(byte * 0x10101, 0) - (linear + 0.05) / 0.05).abs() < 1e-12);
        }
        assert!(contrast(0xffffff, 0x000000) > 20.0);
        assert!(contrast(0x242b38, 0xffffff) > 10.0);
    }
}

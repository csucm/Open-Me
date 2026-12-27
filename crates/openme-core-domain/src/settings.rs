//! Durable simulator preferences. No lease, draft, execution receipt, sensor
//! reading, running GPU, trial deadline or undo history is a preference.
use super::*;
use openme_model::{
    mini::{MiniLayoutV1, MiniSource},
    ColorStage, DisplayColor,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveError {
    Blocked,
    Write,
}
pub trait ConfigStore {
    fn save(&mut self, value: &Settings) -> Result<(), SaveError>;
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Settings {
    pub tiles: TileOrder,
    #[serde(default, skip_serializing_if = "PluginPrefs::empty")]
    pub plugins: PluginPrefs,
    #[serde(
        default,
        skip_serializing_if = "Options::empty",
        deserialize_with = "disk_options"
    )]
    pub options: Options,
    pub mini: MiniLayoutV1,
    // Only an explicit editor save overrides a CLI layout fixture on reopen.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mini_saved: bool,
    #[serde(default, skip_serializing_if = "Custom::empty")]
    pub custom: Custom,
    pub book: TuneBook,
    // Same order as book.items. A map decoder must not collapse duplicate IDs.
    pub presets: Vec<Tuning>,
    pub applied: Tuning,
    pub mode: usize,
    pub battery_limit: u8,
    pub low_refresh: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sleep_office: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub performance_link: bool,
    pub toggles: [bool; 8],
    pub name: String,
    pub named_mode: usize,
    pub filter: bool,
    pub color: DisplayColor,
    pub icc: IccProfile,
    pub swatch: usize,
    #[serde(deserialize_with = "rgb")]
    pub custom_rgb: Option<u32>,
}
// Legacy names are accepted only while decoding disk Settings, never IPC snapshots.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegacyOptions {
    startup: bool,
    full: bool,
    automatic: bool,
}
fn disk_options<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Options, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        Current(Options),
        Old(LegacyOptions),
    }
    Ok(match Stored::deserialize(d)? {
        Stored::Current(v) => v,
        Stored::Old(v) => Options {
            restore_mode: false,
            battery_performance: false,
            restore_filter: false,
            panel: Default::default(),
            resident: Default::default(),
            startup: v.startup,
            automatic: v.automatic,
            wake: if v.full {
                WakeMode::Full
            } else {
                WakeMode::Mini
            },
            last_mini: !v.full,
        },
    })
}
fn rgb<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    Option::<u32>::deserialize(d)
}
impl Default for Settings {
    fn default() -> Self {
        let book = TuneBook::default();
        let presets = book.items.iter().map(|p| p.factory().unwrap()).collect();
        Self {
            tiles: Default::default(),
            plugins: Default::default(),
            options: Default::default(),
            mini: Default::default(),
            mini_saved: false,
            book,
            custom: Default::default(),
            presets,
            applied: Default::default(),
            mode: 1,
            battery_limit: 80,
            low_refresh: false,
            sleep_office: false,
            performance_link: false,
            toggles: [true, false, false, true, true, true, false, false],
            name: "日常办公".into(),
            named_mode: 3,
            filter: false,
            color: Default::default(),
            icc: IccProfile::Srgb,
            swatch: 0,
            custom_rgb: None,
        }
    }
}
impl Settings {
    pub fn valid(&self) -> bool {
        self.options.valid()
            && self.plugins.valid(&self.tiles)
            && self.mini.valid()
            && self.book.valid()
            && !self.book.has_factory_inputs()
            && self.custom.valid(&self.book)
            && self.book.turbo.is_some()
            && self.presets.len() == self.book.items.len()
            && self.presets.iter().all(Tuning::valid)
            && (self.book.items.is_empty()
                || self
                    .book
                    .items
                    .iter()
                    .zip(&self.presets)
                    .any(|(p, t)| p.id == self.book.active && t == &self.book.saved))
            && self.applied.valid()
            && self.mode <= 3
            && matches!(self.battery_limit, 60 | 80 | 100)
            && self.named_mode <= 3
            && !self.name.trim().is_empty()
            && self.name.encode_utf16().count() <= 32
            && !self.name.chars().any(char::is_control)
            && self.color.valid()
            && self.swatch < 8
            && self.custom_rgb.is_none_or(|v| v <= 0xffffff)
    }
}

pub(super) struct Binding {
    confirmed: Settings,
    store: Box<dyn ConfigStore>,
}
impl Binding {
    // Start with the last committed image. Never carry transient fixtures or a
    // previously failed preference into an unrelated later write.
    pub fn stage(
        &self,
        cmd: &Command,
        s: &Snapshot,
        saved: &BTreeMap<String, Tuning>,
    ) -> Option<Settings> {
        if matches!(cmd, Command::Gpu { .. }) && s.switching.status == GpuStatus::Balanced {
            let mut c = self.confirmed.clone();
            c.mode = 1;
            return Some(c);
        }
        if matches!(
            cmd,
            Command::TestOsd
                | Command::Update(_)
                | Command::Maintain(_)
                | Command::ReadGpu
                | Command::ReadTuning
                | Command::ReadTuningAuto
                | Command::MockProfile(_)
                | Command::Brightness(_)
                | Command::White(_)
                | Command::Gpu { .. }
                | Command::RgbLevel(_)
                | Command::Toggle(8)
        ) {
            return None;
        }
        let mut c = self.confirmed.clone();
        match cmd {
            Command::SaveMini { .. } => {
                c.mini = s.mini.effective.clone();
                c.mini_saved = true;
            }
            Command::Preference(_) => c.options = s.options,
            Command::Plugin(_) => {
                c.plugins = s.plugins.prefs;
                c.tiles.clone_from(&s.tiles)
            }
            Command::Layout(_) => c.tiles = s.tiles.clone(),
            Command::Manage { .. } | Command::ApplyTuning(_) => {
                if matches!(cmd, Command::ApplyTuning(_)) {
                    c.mode = s.mode;
                    c.applied = s.prefs.tuning;
                }
                c.custom = s.custom.clone();
                if c.mode == 3 && c.custom.applied.is_none() {
                    c.mode = 1;
                }
                c.book = s.book.persistent();
                // Missing entries invalidate the candidate instead of inventing defaults.
                c.presets = c
                    .book
                    .items
                    .iter()
                    .filter_map(|item| {
                        if item.id == s.book.active {
                            Some(s.book.saved)
                        } else {
                            saved.get(&item.id).copied().or_else(|| {
                                s.book.default_for(item).filter(|_| {
                                    matches!(
                                        cmd,
                                        Command::Manage {
                                            edit: TuneEdit::RestoreDefaults,
                                            ..
                                        }
                                    )
                                })
                            })
                        }
                    })
                    .collect();
            }
            Command::Rename(_) => {
                c.name = s.name.clone();
                c.named_mode = s.named_mode;
            }
            Command::Toggle(i @ 0..=7) => c.toggles[*i] = s.toggles[*i],
            Command::Mode(3) => {
                c.custom = s.custom.clone();
                c.mode = s.mode;
                c.applied = s.prefs.tuning;
            }
            Command::Mode(_) => c.mode = s.mode,
            Command::Battery(n) => c.battery_limit = *n,
            Command::LowRefresh(_) => c.low_refresh = s.low,
            cmd if cmd.icc_write() => {
                c.icc = s.prefs.icc;
                c.filter = s.prefs.filter;
            }
            Command::CustomRgb(_)
            | Command::Swatch(_)
            | Command::Color(_)
            | Command::Lighting(_) => {
                c.custom_rgb = s.prefs.custom_rgb;
                c.swatch = s.color;
            }
            cmd if cmd.display_edit() => {
                c.color = s.prefs.color;
                c.filter = s.prefs.filter;
            }
            _ => return None,
        }
        Some(c)
    }
    // A later unrelated save must not resurrect the disabled mode.
    pub fn balance_after_failure(&mut self) {
        self.confirmed.mode = 1;
    }
    pub fn withdraw(&mut self, s: &Snapshot) {
        // Future writes in this process cannot restore a revoked privilege.
        self.confirmed.plugins = s.plugins.prefs;
        self.confirmed.tiles.clone_from(&s.tiles);
    }
    pub fn commit(&mut self, c: Settings) -> Result<(), SaveError> {
        if !c.valid() {
            return Err(SaveError::Blocked);
        }
        self.store.save(&c)?;
        self.confirmed = c;
        Ok(())
    }
}
impl Core<SimBackend> {
    pub fn install_store(
        &mut self,
        store: Box<dyn ConfigStore>,
        value: Option<Settings>,
    ) -> Checked<()> {
        if self.last.0 != 0 || self.backend.config.is_some() || self.snapshot.revision.0 != 1 {
            return Err("store already active");
        }
        let loaded = value.is_some();
        let c = value.unwrap_or_default();
        if !c.valid() {
            return Err("invalid preferences");
        }
        let mut s = self.snapshot.clone();
        if loaded {
            s.tiles = c.tiles.clone();
            s.plugins.prefs = c.plugins;
            s.options = c.options;
            if c.mini_saved || s.mini.source == MiniSource::Default {
                s.mini.effective = c.mini.clone();
                s.mini.source = MiniSource::Saved;
            }
            s.book = c.book.clone();
            s.book.capability(s.profile);
            s.prefs.tuning = c.applied;
            s.custom = c.custom.clone();
            s.mode = if c.mode == 3
                && (s.profile == 2
                    || s.custom.applied.is_none()
                    || (!s.tuning_access().discrete && s.custom.needs_discrete()))
            {
                1
            } else {
                c.mode
            };
            s.percent = Some(c.battery_limit);
            s.low = c.low_refresh;
            s.toggles[..8].copy_from_slice(&c.toggles);
            s.name = c.name.clone();
            s.named_mode = c.named_mode;
            s.prefs.filter = c.filter;
            s.prefs.icc = c.icc;
            s.prefs.color = c.color;
            if c.filter {
                s.color_status.matrix = ColorStage::Simulated;
                s.color_status.gamma = ColorStage::Simulated;
            }
            if s.lighting().rgb() {
                s.prefs.custom_rgb = c.custom_rgb;
                s.color = c.swatch;
            }
            if !s.valid() {
                return Err("invalid restored snapshot");
            }
            self.backend.saved = c
                .book
                .items
                .iter()
                .zip(&c.presets)
                .map(|(item, t)| (item.id.clone(), *t))
                .collect();
            self.snapshot = s;
        }
        // A legacy custom mode without an applied identity was already downgraded
        // in memory. Do not resurrect it when a later v7 preference is saved.
        let mut c = c;
        if c.mode == 3 && c.custom.applied.is_none() {
            c.mode = 1;
        }
        self.backend.config = Some(Binding {
            confirmed: c,
            store,
        });
        Ok(())
    }
}

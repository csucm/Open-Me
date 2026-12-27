//! Persistence belongs only to the isolated resident. The standalone UI has
//! neither this dependency nor a path argument for configuration files.
pub mod auxiliary;
mod disk;
use disk::{Disk, Input};
use openme_core_domain::{legacy, ConfigStore, SaveError, Settings, SimHost};
use openme_protocol::isolation::Namespace;
use serde::{Deserialize, Serialize};
use std::io;

#[derive(Debug, PartialEq, Eq, Serialize)]
pub enum Load {
    Defaults,
    Loaded,
    Migrated074,
    InvalidLegacyReadOnly,
    MigrationFailedReadOnly,
    FutureReadOnly(u64),
    Quarantined,
    Unavailable,
}
// Emit the oldest readable schema. Earlier readers preserve future documents.
const VERSION: u64 = 10;
fn version_for(settings: &Settings) -> u64 {
    if settings.options.panel.has_mini_position_data() {
        VERSION
    } else if settings.options.panel.sample_ms != 1000 {
        9
    } else if !settings.options.panel.empty() {
        8
    } else if !settings.book.has_defaults() || !settings.options.resident.empty() {
        7
    } else if !settings.custom.empty() {
        6
    } else if !settings.options.empty() {
        5
    } else if !settings.plugins.empty() {
        4
    } else if settings.mini_saved {
        2
    } else {
        1
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "PascalCase")]
struct Document {
    version: u64,
    settings: Settings,
}
// Only use the permissive header to decide whether to preserve a future file.
// The current body must be decoded again directly, with strict field checks.
#[derive(Deserialize)]
struct Header {
    #[serde(rename = "Version")]
    version: u64,
}
#[derive(Deserialize)]
struct MiniHeader {
    #[serde(rename = "Settings")]
    settings: Nested,
}
#[derive(Deserialize)]
struct Nested {
    #[serde(rename = "Mini")]
    mini: Header,
}
fn future(bytes: &[u8]) -> Option<u64> {
    let version = serde_json::from_slice::<Header>(bytes).ok()?.version;
    if version > VERSION {
        return Some(version);
    }
    let mini = serde_json::from_slice::<MiniHeader>(bytes)
        .ok()?
        .settings
        .mini
        .version;
    (mini > 1).then_some(mini)
}

// Verify the version-specific options shape without decoding the full document
// into a JSON map (that would silently coalesce duplicate keys).
#[derive(Deserialize)]
struct WithSettings<T> {
    #[serde(rename = "Settings")]
    settings: T,
}
#[derive(Deserialize)]
struct WithOptions<T> {
    #[serde(rename = "Options")]
    _options: T,
}
#[derive(Deserialize)]
struct PreviousSettings {
    #[serde(default, rename = "Options")]
    options: Option<openme_core_domain::LegacyOptions>,
}
fn compatible(doc: &Document, bytes: &[u8]) -> bool {
    let s = &doc.settings;
    if !s.valid() {
        return false;
    }
    // Legacy files cannot smuggle a v6 field, even a default-valued one.
    #[derive(Deserialize)]
    struct Shape {
        #[serde(default, rename = "Custom", deserialize_with = "present")]
        custom: bool,
        #[serde(default, rename = "Options", deserialize_with = "options")]
        _options: (),
    }
    fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
        serde::de::IgnoredAny::deserialize(d).map(|_| true)
    }
    fn options<'de, D: serde::Deserializer<'de>>(d: D) -> Result<(), D::Error> {
        openme_protocol::Options::deserialize(d).map(|_| ())
    }
    // Presence matters even for a hand-written block containing all defaults.
    #[derive(Deserialize)]
    struct PanelShape {
        #[serde(default)]
        panel: Option<SampleShape>,
    }
    #[derive(Deserialize)]
    struct SampleShape {
        #[serde(default, deserialize_with = "present")]
        sample_ms: bool,
        #[serde(default, deserialize_with = "present")]
        remember_mini_position: bool,
        #[serde(default, deserialize_with = "present")]
        mini_position: bool,
    }
    let panel = serde_json::from_slice::<WithSettings<WithOptions<PanelShape>>>(bytes)
        .map(|v| v.settings._options.panel)
        .unwrap_or_default();
    if panel.is_some() != (doc.version >= 8)
        || (doc.version < 10 && panel.as_ref().is_some_and(|p| p.sample_ms) != (doc.version == 9))
        || (doc.version < 10 && panel.is_some_and(|p| p.remember_mini_position || p.mini_position))
        || s.options.panel.has_mini_position_data() != (doc.version == 10)
    {
        return false;
    }
    if matches!(doc.version, 7..=VERSION) {
        return (s.mode != 3 || s.custom.applied.is_some())
            && serde_json::from_slice::<WithSettings<Shape>>(bytes).is_ok();
    }
    #[derive(Deserialize)]
    struct BeforeSeven {
        #[serde(default, deserialize_with = "present")]
        resident: bool,
    }
    if !s.book.has_defaults()
        || serde_json::from_slice::<WithSettings<WithOptions<BeforeSeven>>>(bytes)
            .is_ok_and(|v| v.settings._options.resident)
    {
        return false;
    }
    if doc.version == 6 {
        return !s.custom.empty()
            && (s.mode != 3 || s.custom.applied.is_some())
            && serde_json::from_slice::<WithSettings<Shape>>(bytes)
                .is_ok_and(|v| v.settings.custom);
    }
    #[derive(Deserialize)]
    struct OldShape {
        #[serde(default, rename = "Custom", deserialize_with = "present")]
        custom: bool,
    }
    if !serde_json::from_slice::<WithSettings<OldShape>>(bytes).is_ok_and(|v| !v.settings.custom) {
        return false;
    }
    if doc.version == 5 {
        return serde_json::from_slice::<WithSettings<WithOptions<openme_protocol::Options>>>(
            bytes,
        )
        .is_ok();
    }
    if !(1..=4).contains(&doc.version)
        || (doc.version < 4 && !s.plugins.empty())
        || (doc.version < 2 && s.mini_saved)
    {
        return false;
    }
    serde_json::from_slice::<WithSettings<PreviousSettings>>(bytes)
        .is_ok_and(|prior| prior.settings.options.is_some() || doc.version == version_for(s))
}
struct Store {
    disk: Disk,
    previous: Option<Vec<u8>>,
    writable: bool,
}
impl ConfigStore for Store {
    fn save(&mut self, c: &Settings) -> Result<(), SaveError> {
        if !self.writable || !c.valid() {
            return Err(SaveError::Blocked);
        }
        let data = serde_json::to_vec(&Document {
            version: version_for(c),
            settings: c.clone(),
        })
        .map_err(|_| SaveError::Blocked)?;
        self.disk.replace(self.previous.as_deref(), &data)?;
        self.previous = Some(data);
        Ok(())
    }
}
impl Store {
    fn open(ns: &Namespace) -> io::Result<(Self, Load, Option<Settings>)> {
        let mut store = Self {
            disk: Disk::new(ns)?,
            previous: None,
            writable: false,
        };
        if let Some(current) = store.disk.current()? {
            if let Input::Bytes(bytes) = Disk::input(&current)? {
                if let Some(v) = future(&bytes) {
                    return Ok((store, Load::FutureReadOnly(v), None));
                }
                if let Ok(doc) = serde_json::from_slice::<Document>(&bytes) {
                    if compatible(&doc, &bytes) {
                        store.previous = Some(bytes);
                        store.writable = true;
                        return Ok((store, Load::Loaded, Some(doc.settings)));
                    }
                }
            }
            store.disk.quarantine(&current)?;
            store.writable = true;
            return Ok((store, Load::Quarantined, None));
        }
        // Never replay the legacy source after a broken migrated image was quarantined.
        if store.disk.quarantined()? {
            store.writable = true;
            return Ok((store, Load::Quarantined, None));
        }
        match store.disk.legacy()? {
            Input::Missing => {
                store.writable = true;
                Ok((store, Load::Defaults, None))
            }
            Input::Bytes(bytes) => {
                let Some(c) = serde_json::from_slice::<legacy::Bundle>(&bytes)
                    .ok()
                    .and_then(legacy::migrate)
                else {
                    return Ok((store, Load::InvalidLegacyReadOnly, None));
                };
                store.writable = true;
                if store.save(&c).is_err() {
                    store.writable = false;
                    return Ok((store, Load::MigrationFailedReadOnly, None));
                }
                Ok((store, Load::Migrated074, Some(c)))
            }
            Input::TooLarge => Ok((store, Load::InvalidLegacyReadOnly, None)),
        }
    }
}
struct Blocked;
impl ConfigStore for Blocked {
    fn save(&mut self, _: &Settings) -> Result<(), SaveError> {
        Err(SaveError::Blocked)
    }
}
pub fn attach(ns: &Namespace, host: &mut SimHost) -> openme_protocol::Checked<Load> {
    match Store::open(ns) {
        Ok((store, status, value)) => {
            host.install_store(Box::new(store), value)?;
            Ok(status)
        }
        Err(_) => {
            host.install_store(Box::new(Blocked), None)?;
            Ok(Load::Unavailable)
        }
    }
}
#[cfg(test)]
mod tests;

//! Closed data names only. No install discovery, file deletion of legacy data,
//! or use of a profile's embedded filename.
use crate::strict;
use local_files::{dispose, invalid, open, optional, pin, rename};
use openme_core_domain::{legacy, Settings};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const CLOCK_RECEIPT: &str = "clock-session.json";
#[derive(serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClockReceipt {
    device_key: String,
    adapter: u64,
    native_mhz: [i32; 2],
}
mod factory;
const OBSERVED_CURVES: &str = "observed-curves.json";
const T140_MODE: &str = "t140-mode.json";
const TURBO_PREF: &str = "turbo-submode.json";
#[derive(serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TurboPreference {
    key: String,
    control: [u8; 4],
    selected: openme_model::TurboSubmode,
}
impl Store {
    pub(crate) fn turbo_preference(
        &self,
        key: &str,
        control: [u8; 4],
    ) -> Option<openme_model::TurboSubmode> {
        if self.sealed || !valid_key(key) {
            return None;
        }
        let (_pin, raw) = bounded_file(&self.data.join(TURBO_PREF)).ok()??;
        if raw.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
            return None;
        }
        let row: TurboPreference = serde_json::from_slice(&raw).ok()?;
        (row.key == key && row.control == control).then_some(row.selected)
    }
    pub(crate) fn save_turbo_preference(
        &self,
        key: &str,
        control: [u8; 4],
        selected: openme_model::TurboSubmode,
    ) -> bool {
        if self.sealed
            || !valid_key(key)
            || !matches!(self.state, Some(State::Loaded | State::Migrated))
        {
            return false;
        }
        let Ok(bytes) = serde_json::to_vec(&TurboPreference {
            key: key.into(),
            control,
            selected,
        }) else {
            return false;
        };
        self.replace_small(TURBO_PREF, "turbo-submode.pending", &bytes)
            == crate::driver::Save::Saved
            && self.turbo_preference(key, control) == Some(selected)
    }
}
#[derive(serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct T140Mode {
    key: String,
    mode: usize,
}
const FACTORY_MODE: &str = "factory-mode.json";
#[derive(serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FactoryMode {
    device_key: String,
    project: u8,
    platform: u8,
    mode: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    custom: Option<CustomRestore>,
}

// The record authorizes only an exact match against the current saved row.
// No parameter from this file is copied into the profile or the factory tables.
#[derive(serde::Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct CustomRestore {
    pub id: String,
    pub tuning: openme_protocol::Tuning,
    pub running: usize,
    pub gpu: openme_protocol::GpuPower,
    pub thermal: openme_protocol::CpuThermal,
    pub curve: bool,
    pub(crate) owner: Option<crate::control::tuning::OwnedGpu>,
}
// Old custom receipts contain points, not bytes. Scope only receipts whose
// encoded GPU tail changed to the new layout, so neither version can replay
// the other's curve with different bytes. Unchanged curves keep their key.
fn mode_key(key: &str, row: Option<&CustomRestore>) -> String {
    if let Some(row) = row.filter(|r| r.curve) {
        let mut gpu = [0; 48];
        if crate::session::curve(&crate::commands::curve(row.tuning.fans[1]), &mut gpu).is_err()
            || gpu[45..] != [200; 3]
        {
            return plugins::hash(format!("OpenMe/dual-curve-200/{key}").as_bytes());
        }
    }
    key.into()
}

impl CustomRestore {
    // A CPU-only edit cannot grant a new GPU target. A previously settled
    // receipt remains useful for release, still subject to live identity and
    // exact EC readback. It never turns Keep into a replayable power plan.
    pub(crate) fn releasable_gpu(&self) -> Option<crate::control::tuning::OwnedGpu> {
        self.owner.filter(|o| {
            if self.gpu == openme_protocol::GpuPower::Keep {
                o.retained_for(&self.tuning) && self.tuning.offsets().is_none()
            } else {
                o.for_plan(self.gpu) && self.gpu.matches_tuning(&self.tuning)
            }
        })
    }
    pub(crate) fn confirmed(
        c: &openme_protocol::Command,
        s: &openme_protocol::Snapshot,
        owner: Option<crate::control::tuning::OwnedGpu>,
    ) -> Option<Self> {
        use openme_protocol::{Command, CpuFans};
        let Command::ApplyCpuFans {
            active,
            gpu_power,
            thermal,
            fans,
            ..
        } = c
        else {
            return None;
        };
        if s.mode != 3
            || active != &s.book.active
            || &s.custom.applied.as_ref()?.id != active
            || s.custom.blocked(&s.book, s.tuning_access()).is_some()
        {
            return None;
        }
        if *gpu_power == openme_protocol::GpuPower::Keep
            && owner.is_some_and(|o| !o.retained_for(&s.book.saved))
        {
            return None;
        }
        Some(Self {
            id: active.clone(),
            tuning: s.book.saved,
            running: s.prefs.running_gpu,
            gpu: *gpu_power,
            thermal: thermal.clone(),
            curve: matches!(fans, CpuFans::Curve(_)),
            owner,
        })
    }
}
const BATTERY_LIMIT: &str = "battery-limit.json";
#[derive(serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Limit {
    device_key: String,
    support1: u8,
    support2: u8,
    pub(crate) percent: u8,
    #[serde(default)]
    pub(crate) override_owned: bool,
    #[serde(default)]
    controller: Option<[u8; 2]>,
    #[serde(default)]
    storage_owned: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LimitStamp {
    pub percent: u8,
    pub gate: bool,
    pub storage: bool,
    pub controller: Option<[u8; 2]>,
}
impl Limit {
    pub(crate) fn stamp(&self) -> LimitStamp {
        LimitStamp {
            percent: self.percent,
            gate: self.override_owned,
            storage: self.storage_owned,
            controller: self.controller,
        }
    }
}
impl LimitStamp {
    pub(crate) fn new(control: [u8; 4], percent: u8, gate: bool, storage: bool) -> Self {
        Self {
            percent,
            gate: gate && percent != 100,
            storage: storage && percent != 100,
            controller: Some([control[0], control[1]]),
        }
    }
    pub(crate) fn bound(self, control: [u8; 4]) -> bool {
        self.controller == Some([control[0], control[1]])
    }
}
const GPU_UNLOCK: &str = "gpu-unlock.json";
#[derive(serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Unlock {
    device_key: String,
    unlocked: bool,
}
fn valid_key(k: &str) -> bool {
    k.len() == 64 && k.bytes().all(|c| c.is_ascii_hexdigit())
}
fn bounded_file(path: &Path) -> io::Result<Option<(File, Vec<u8>)>> {
    let Some(mut file) = optional(path, READ)? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    (&mut file).take(1025).read_to_end(&mut bytes)?;
    if bytes.len() > 1024 {
        return Err(invalid());
    }
    Ok(Some((file, bytes)))
}
/// Retains the store's directory pins and keeps the checked file exclusive
/// through the transaction. A missing or replaced preference cannot grant access.
#[derive(Clone)]
pub struct UnlockReader {
    _pins: std::sync::Arc<Vec<File>>,
    path: PathBuf,
}
impl UnlockReader {
    pub fn hold(&self, key: &str) -> Option<File> {
        if !valid_key(key) {
            return None;
        }
        let (file, bytes) = bounded_file(&self.path).ok()??;
        // serde also accepts positional structs. Only a named JSON object is valid here.
        if bytes.iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'{') {
            return None;
        }
        let u: Unlock = serde_json::from_slice(&bytes).ok()?;
        (u.device_key == key && u.unlocked).then_some(file)
    }
}
impl Store {
    pub(crate) fn has_clock_receipt(&self) -> bool {
        let Ok(Some((_pin, bytes))) = bounded_file(&self.data.join(CLOCK_RECEIPT)) else {
            return false;
        };
        serde_json::from_slice::<ClockReceipt>(&bytes).is_ok_and(|r| r.native_mhz != [0, 0])
    }
    // Only a confirmed nonzero target of this board and adapter can match.
    // This record never supplies a write target or a factory baseline.
    pub(crate) fn clock_matches(&self, key: &str, id: u64, live: [i32; 2]) -> bool {
        if !valid_key(key) || live == [0, 0] {
            return false;
        }
        let Ok(Some((_pin, bytes))) = bounded_file(&self.data.join(CLOCK_RECEIPT)) else {
            return false;
        };
        if bytes.first() != Some(&b'{') {
            return false;
        }
        serde_json::from_slice::<ClockReceipt>(&bytes)
            .is_ok_and(|r| r.device_key == key && r.adapter == id && r.native_mhz == live)
    }
    pub(crate) fn record_clock(&self, key: &str, id: u64, pair: [i32; 2]) -> crate::driver::Save {
        use crate::driver::Save;
        if !valid_key(key) {
            return Save::Blocked;
        }
        let Ok(bytes) = serde_json::to_vec(&ClockReceipt {
            device_key: key.into(),
            adapter: id,
            native_mhz: pair,
        }) else {
            return Save::Failed;
        };
        self.replace_small(CLOCK_RECEIPT, "clock-session.pending", &bytes)
    }
    pub fn unlock_reader(&self) -> UnlockReader {
        UnlockReader {
            _pins: self._pins.clone(),
            path: self.data.join(GPU_UNLOCK),
        }
    }
    fn replace_small(&self, name: &str, pending: &str, bytes: &[u8]) -> crate::driver::Save {
        self.replace_small_if(name, pending, bytes, |_| true)
    }
    fn replace_small_if(
        &self,
        name: &str,
        pending: &str,
        bytes: &[u8],
        accept: impl FnOnce(Option<&[u8]>) -> bool,
    ) -> crate::driver::Save {
        use crate::driver::Save;
        let dest = self.data.join(name);
        let read = || Ok::<_, io::Error>(bounded_file(&dest)?.map(|(_, b)| b));
        let Ok(prior) = read() else {
            return Save::Blocked;
        };
        if bytes.len() > 1024 || !accept(prior.as_deref()) {
            return Save::Blocked;
        }
        let Ok(mut tmp) = open(&self.data.join(pending), WRITE | DELETE, true) else {
            return Save::Failed;
        };
        let result = (|| {
            tmp.write_all(bytes)?;
            tmp.sync_all()?;
            if read()? != prior {
                return Err(invalid());
            }
            rename(&tmp, &dest, prior.is_some())
        })();
        if result.is_err() {
            let _ = dispose(&tmp);
            Save::Failed
        } else {
            Save::Saved
        }
    }
    // Do not turn an imported or native EC preference into a WMI startup write.
    // Hold both files open through the checked switch.
    pub(crate) fn t140_target(&self, key: &str) -> Option<(File, File, usize)> {
        if self.sealed || self.state != Some(State::Loaded) || !valid_key(key) {
            return None;
        }
        let config = optional(&self.data.join(CURRENT), READ).ok()??;
        if bytes(&config).ok()?.as_slice() != self.previous.as_deref()? {
            return None;
        }
        let x = self.committed()?;
        let (pin, raw) = bounded_file(&self.data.join(T140_MODE)).ok()??;
        if raw.first() != Some(&b'{') {
            return None;
        }
        let saved: T140Mode = serde_json::from_slice(&raw).ok()?;
        (x.options.restore_mode && saved.key == key && saved.mode == x.mode && saved.mode <= 2)
            .then_some((config, pin, saved.mode))
    }
    pub(crate) fn save_t140(&mut self, key: &str, mode: usize) -> crate::driver::Save {
        use crate::driver::Save;
        if self.sealed
            || !matches!(self.state, Some(State::Loaded | State::Migrated))
            || !valid_key(key)
            || mode > 2
        {
            return Save::Blocked;
        }
        let Some(mut x) = self.committed() else {
            return Save::Blocked;
        };
        // A legacy enabled flag with the same mode must not become effective
        // merely by publishing a receipt if the final config commit fails.
        if x.options.restore_mode && x.mode == mode {
            if self.t140_target(key).is_some() {
                return Save::Saved;
            }
            x.options.restore_mode = false;
            if self.save(&x).is_err() {
                return Save::Failed;
            }
        }
        let Ok(raw) = serde_json::to_vec(&T140Mode {
            key: key.into(),
            mode,
        }) else {
            return Save::Blocked;
        };
        if self.replace_small(T140_MODE, "t140-mode.pending", &raw) != Save::Saved {
            return Save::Failed;
        }
        let Ok(Some((_pin, check))) = bounded_file(&self.data.join(T140_MODE)) else {
            return Save::Failed;
        };
        x.mode = mode;
        x.options.restore_mode = true;
        if raw == check && self.save(&x).is_ok() {
            Save::Saved
        } else {
            Save::Failed
        }
    }
    pub(crate) fn factory_mode(
        &self,
        key: &str,
        control: [u8; 4],
    ) -> Option<(File, usize, Option<CustomRestore>)> {
        self.mode_record(key, control)
            .map(|(pin, mode, row, _)| (pin, mode, row))
    }

    // The last flag separates observation / safe owner release from replay.
    pub(crate) fn mode_record(
        &self,
        key: &str,
        [project, platform, ..]: [u8; 4],
    ) -> Option<(File, usize, Option<CustomRestore>, bool)> {
        if !valid_key(key) {
            return None;
        }
        let (pin, raw) = bounded_file(&self.data.join(FACTORY_MODE)).ok()??;
        if raw.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
            return None;
        }
        let f: FactoryMode = serde_json::from_slice(&raw).ok()?;
        let exact = f.device_key == mode_key(key, f.custom.as_ref());
        ((exact || f.device_key == key)
            && f.project == project
            && f.platform == platform
            && ((f.mode <= 2 && f.custom.is_none()) || (f.mode == 3 && f.custom.is_some())))
        .then_some((pin, f.mode, f.custom, exact))
    }
    pub(crate) fn save_factory(
        &self,
        key: &str,
        control: [u8; 4],
        mode: usize,
    ) -> crate::driver::Save {
        self.save_mode(key, control, mode, None)
    }
    pub(crate) fn save_mode(
        &self,
        key: &str,
        [project, platform, ..]: [u8; 4],
        mode: usize,
        custom: Option<CustomRestore>,
    ) -> crate::driver::Save {
        use crate::driver::Save;
        if !valid_key(key) || mode > 3 || (mode == 3) != custom.is_some() {
            return Save::Blocked;
        }
        let Ok(raw) = serde_json::to_vec(&FactoryMode {
            device_key: mode_key(key, custom.as_ref()),
            project,
            platform,
            mode,
            custom,
        }) else {
            return Save::Failed;
        };
        self.replace_small(FACTORY_MODE, "factory-mode.pending", &raw)
    }
    #[cfg(test)]
    pub fn has_battery_limit(&self, key: &str, support: [u8; 2]) -> bool {
        self.battery_limit(key, support)
            .is_some_and(|(_, v)| matches!(v.percent, 60 | 80))
    }
    pub(crate) fn battery_limit(
        &self,
        key: &str,
        [support1, support2]: [u8; 2],
    ) -> Option<(File, Limit)> {
        if !valid_key(key) {
            return None;
        }
        let (hold, bytes) = bounded_file(&self.data.join(BATTERY_LIMIT)).ok()??;
        if bytes.iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'{') {
            return None;
        }
        let v: Limit = serde_json::from_slice(&bytes).ok()?;
        (v.device_key == key
            && v.support1 == support1
            && v.support2 == support2
            && matches!(v.percent, 60 | 80 | 100))
        .then_some((hold, v))
    }
    #[cfg(test)]
    pub(crate) fn save_limit(
        &self,
        key: &str,
        [support1, support2]: [u8; 2],
        percent: u8,
        owned: bool,
    ) -> crate::driver::Save {
        self.write_limit(
            key,
            [support1, support2],
            LimitStamp {
                percent,
                gate: owned,
                storage: false,
                controller: None,
            },
            None,
        )
    }
    // Delayed changes compare the complete receipt, including the independent
    // mailbox ownership. Never overwrite another device or a newer selection.
    pub(crate) fn commit_limit(
        &self,
        key: &str,
        support: [u8; 2],
        next: LimitStamp,
        prior: Option<LimitStamp>,
    ) -> crate::driver::Save {
        self.write_limit(key, support, next, Some(prior))
    }
    fn write_limit(
        &self,
        key: &str,
        [support1, support2]: [u8; 2],
        next: LimitStamp,
        expected: Option<Option<LimitStamp>>,
    ) -> crate::driver::Save {
        let LimitStamp {
            percent,
            gate: owned,
            storage,
            controller,
        } = next;
        use crate::driver::Save;
        if !valid_key(key) || !matches!(percent, 60 | 80 | 100) {
            return Save::Blocked;
        }
        let Ok(bytes) = serde_json::to_vec(&Limit {
            device_key: key.into(),
            support1,
            support2,
            percent,
            override_owned: owned && percent != 100,
            storage_owned: storage && percent != 100,
            controller,
        }) else {
            return Save::Blocked;
        };
        self.replace_small_if(BATTERY_LIMIT, "battery-limit.pending", &bytes, |prior| {
            let Some(old) = expected else { return true };
            let Some(stamp) = old else {
                return prior.is_none();
            };
            prior
                .filter(|b| b.iter().find(|c| !c.is_ascii_whitespace()) == Some(&b'{'))
                .and_then(|b| serde_json::from_slice::<Limit>(b).ok())
                .is_some_and(|v| {
                    v.device_key == key
                        && v.support1 == support1
                        && v.support2 == support2
                        && v.stamp() == stamp
                })
        })
    }
    #[cfg(test)]
    fn gpu_unlocked(&self, key: &str) -> bool {
        self.unlock_reader().hold(key).is_some()
    }
    pub fn save_gpu_unlock(&self, key: &str, unlocked: bool) -> io::Result<()> {
        if !valid_key(key) {
            return Err(invalid());
        }
        let bytes = serde_json::to_vec(&Unlock {
            device_key: key.into(),
            unlocked,
        })
        .map_err(|_| invalid())?;
        (self.replace_small(GPU_UNLOCK, "gpu-unlock.pending", &bytes) == crate::driver::Save::Saved)
            .then_some(())
            .ok_or_else(invalid)
    }
}
const GPU_BOOT: &str = "gpu-boot-state.json";
#[derive(serde::Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
struct Boot {
    device_key: String,
    boot_unix: u64,
    initial_mode: u8,
    firmware_mode: u8,
}
impl Store {
    pub fn record_gpu(&self, key: &str, boot: u64, selected: u8, running: u8) -> io::Result<u8> {
        if !valid_key(key) || boot == 0 || selected > 2 || running > 2 {
            return Err(invalid());
        }
        let dest = self.data.join(GPU_BOOT);
        let read = || -> io::Result<Option<Vec<u8>>> {
            let Some(file) = optional(&dest, READ)? else {
                return Ok(None);
            };
            let mut buf = Vec::new();
            file.take(4097).read_to_end(&mut buf)?;
            if buf.len() > 4096 {
                return Err(invalid());
            }
            Ok(Some(buf))
        };
        let prior = read()?;
        let mut next = Boot {
            device_key: key.into(),
            boot_unix: boot,
            initial_mode: running,
            firmware_mode: selected,
        };
        if let Some(raw) = &prior {
            let old: Boot = serde_json::from_slice(raw).map_err(|_| invalid())?;
            if !valid_key(&old.device_key)
                || old.boot_unix == 0
                || old.initial_mode > 2
                || old.firmware_mode > 2
            {
                return Err(invalid());
            }
            if old.device_key == key && old.boot_unix.abs_diff(boot) <= 5 {
                next.initial_mode = old.initial_mode;
                next.boot_unix = old.boot_unix;
                if next == old {
                    return Ok(old.initial_mode);
                }
            }
        }
        let bytes = serde_json::to_vec(&next).map_err(|_| invalid())?;
        let mut tmp = open(
            &self.data.join("gpu-boot-state.pending"),
            WRITE | DELETE,
            true,
        )?;
        let result = (|| {
            tmp.write_all(&bytes)?;
            tmp.sync_all()?;
            if read()? != prior {
                return Err(invalid());
            }
            rename(&tmp, &dest, prior.is_some())
        })();
        if result.is_err() {
            dispose(&tmp)?
        }
        result?;
        Ok(next.initial_mode)
    }
}
const CURRENT: &str = "openme-config.json";
const SLOTS: usize = 8;
fn bad(i: usize) -> String {
    format!("openme-config.corrupt-{i}")
}
const MAX: usize = 1 << 20;
const READ: u32 = 0x80000000;
const WRITE: u32 = 0x40000000;
const DELETE: u32 = 0x10000;
mod maintenance;
mod plugins;

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum State {
    Loaded,
    Migrated,
    NoSource,
    ReadOnly(u64),
    Quarantined,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "PascalCase")]
struct Document {
    version: u64,
    settings: Settings,
}

fn bytes(file: &File) -> io::Result<Vec<u8>> {
    let mut b = Vec::new();
    file.take(MAX as u64 + 1).read_to_end(&mut b)?;
    if b.len() > MAX {
        return Err(invalid());
    }
    Ok(b)
}
fn decode(raw: &[u8]) -> io::Result<Settings> {
    let v: Value = strict::parse(raw, MAX, 32).map_err(|_| invalid())?;
    let shape = &v["Settings"];
    let options = shape.get("Options");
    let doc: Document = serde_json::from_value(v.clone())?;
    let mut s = doc.settings;
    let n = doc.version;
    // Pre-v6 custom selections carried no proof of the applied profile.
    // Match domain/settings.rs in memory, leaving the disk untouched on load.
    if n < 6 && s.mode == 3 && s.custom.applied.is_none() {
        s.mode = 1;
    }
    // Match the isolated reader's version-specific field presence rules.
    if !s.valid()
        || !(1..=10).contains(&n)
        || (v.pointer("/Settings/Options/panel").is_some() != (n >= 8))
        || (v.pointer("/Settings/Options/panel/sample_ms").is_some() != (n >= 9))
        || (n < 10
            && (v
                .pointer("/Settings/Options/panel/remember_mini_position")
                .is_some()
                || v.pointer("/Settings/Options/panel/mini_position").is_some()))
        || s.options.panel.has_mini_position_data() != (n == 10)
        || (n < 7 && (!s.book.has_defaults() || v.pointer("/Settings/Options/resident").is_some()))
        || (n < 6 && shape.get("Custom").is_some())
        || (n == 6 && s.custom.empty())
        || (n == 5 && options.is_none())
        || (n < 4 && !s.plugins.empty())
        || (n < 2 && s.mini_saved)
        || (s.mode == 3 && s.custom.applied.is_none())
    {
        return Err(invalid());
    }
    match options {
        Some(x) if n <= 4 => {
            serde_json::from_value::<openme_core_domain::LegacyOptions>(x.clone())?;
        }
        Some(x) => {
            serde_json::from_value::<openme_protocol::Options>(x.clone())?;
        }
        None if n <= 4
            && n != if !s.plugins.empty() {
                4
            } else if s.mini_saved {
                2
            } else {
                1
            } =>
        {
            return Err(invalid())
        }
        None => {}
    }
    Ok(s)
}
fn encode(s: &Settings) -> io::Result<Vec<u8>> {
    if !s.valid() {
        return Err(invalid());
    }
    let mut settings = serde_json::to_value(s)?;
    settings["Options"] = serde_json::to_value(s.options)?;
    settings["Options"]["panel"] = serde_json::to_value(s.options.panel)?;
    settings["Options"]["panel"]["sample_ms"] = json!(s.options.panel.sample_ms);
    let version = if s.options.panel.has_mini_position_data() {
        10
    } else {
        9
    };
    let raw = serde_json::to_vec(&json!({"Version":version,"Settings":settings}))?;
    if decode(&raw)? != *s {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "settings round trip",
        ));
    }
    Ok(raw)
}

/// The host owns Win32 policy. Keep the undo and the exclusive snapshot
/// handle alive until the matching configuration rename has committed.
pub struct DcChange(Option<Box<dyn FnOnce(bool)>>, Option<&'static str>);
impl DcChange {
    pub fn new(note: Option<&'static str>, finish: impl FnOnce(bool) + 'static) -> Self {
        Self(Some(Box::new(finish)), note)
    }
    pub fn commit(mut self) {
        if let Some(finish) = self.0.take() {
            finish(true);
        }
    }
}
impl Drop for DcChange {
    fn drop(&mut self) {
        if let Some(finish) = self.0.take() {
            finish(false);
        }
    }
}
type DcBegin = fn(&Path, bool) -> io::Result<DcChange>;

pub struct Store {
    dc: Option<DcBegin>,
    pub(crate) dc_notice: Option<&'static str>,
    pub(crate) dc_released: bool,
    data: PathBuf,
    _pins: std::sync::Arc<Vec<File>>,
    _lock: File,
    previous: Option<Vec<u8>>,
    sealed: bool,
    state: Option<State>,
    inspection: maintenance::Inspection,
    unmapped: Vec<String>,
}
impl Store {
    pub fn open(root: &Path) -> io::Result<Self> {
        let text = root.to_str().ok_or_else(invalid)?;
        if !root.is_absolute()
            || !matches!(root.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)))
            || text[2..]
                .split(['\\', '/'])
                .skip(1)
                .any(|p| p.is_empty() || p.ends_with([' ', '.']) || p.contains(':'))
        {
            return Err(invalid());
        }
        let mut chain: Vec<_> = root.ancestors().collect();
        chain.reverse();
        let mut pins = chain.into_iter().map(pin).collect::<io::Result<Vec<_>>>()?;
        for dir in ["data", "maintenance"] {
            pins.push(pin(&root.join(dir))?);
        }
        let data = root.join("data");
        let lock = open(&data.join("openme-config.lock"), WRITE | DELETE, true)?;
        dispose(&lock)?;
        Ok(Self {
            data,
            dc: None,
            dc_notice: None,
            dc_released: false,
            _pins: pins.into(),
            _lock: lock,
            previous: None,
            sealed: false,
            state: None,
            inspection: Default::default(),
            unmapped: Vec::new(),
        })
    }
    /// Names only. Never copy raw hardware snapshots, path hints or credentials.
    pub fn unmapped_config_fields(&self) -> &[String] {
        &self.unmapped
    }
    pub fn bind_dc_policy(&mut self, begin: DcBegin) {
        self.dc = Some(begin);
    }
    pub(crate) fn start_dc_policy(&mut self, s: &openme_protocol::Snapshot) {
        if s.declarative && !s.panel_route.is_some_and(openme_protocol::PanelRoute::wmi) {
            self.dc = None;
            return;
        }
        self.dc_released = s.released();
        // An unreadable or quarantined main file is not an explicit "off".
        if let (Some(begin), false, Some(settings)) = (self.dc, self.dc_released, self.committed())
        {
            match begin(&self.data, settings.options.battery_performance) {
                Ok(tx) => {
                    if let Some(note) = tx.1 {
                        eprintln!("{note}");
                    }
                    tx.commit();
                }
                Err(e) => eprintln!("Windows 电池策略启动同步未确认: {e}"),
            }
        }
    }
    fn dc_change(&self, enabled: bool) -> io::Result<Option<DcChange>> {
        if self.dc_released {
            return Err(invalid());
        }
        self.dc.map(|begin| begin(&self.data, enabled)).transpose()
    }
    fn import(&mut self) -> io::Result<Option<Settings>> {
        let mut bundle = json!({"source":"0.7.4","profiles":[]});
        let mut held = Vec::new();
        for name in [
            "config.json",
            "mini-layout.json",
            "overview-layout.json",
            "display_tuning.json",
        ] {
            if let Some(file) = optional(&self.data.join(name), READ)? {
                let mut value: Value =
                    strict::parse(&bytes(&file)?, MAX, 32).map_err(|_| invalid())?;
                if name == "config.json" {
                    if !matches!(
                        value.get("battery_limit").and_then(Value::as_u64),
                        Some(60 | 80 | 100)
                    ) || value.get("Version").is_some()
                        || value.get("version").is_some()
                    {
                        return Err(invalid());
                    }
                    // AppConfig also holds unrelated OEM, cooler and per-device data.
                    // The strict legacy converter accepts only the fields it can map.
                    value.as_object_mut().ok_or_else(invalid)?.retain(|k, _| {
                        let take = matches!(
                            k.as_str(),
                            "battery_limit"
                                | "power_mode"
                                | "auto_min_refresh_on_battery"
                                | "active_profile_id"
                                | "touchpad_enabled"
                                | "win_key_locked"
                                | "fn_lock_enabled"
                                | "camera_enabled"
                                | "mic_enabled"
                                | "osd_enabled"
                                | "fan_boost"
                                | "keep_awake_enabled"
                        );
                        if !take {
                            self.unmapped.push(k.clone());
                        }
                        take
                    });
                }
                bundle[name] = value;
                held.push(file);
            } else if name == "config.json" {
                return Ok(None);
            }
        }
        let profiles = self.data.join("profiles");
        match pin(&profiles) {
            Ok(dir) => {
                held.push(dir);
                for e in fs::read_dir(&profiles)? {
                    let name = e?.file_name().into_string().map_err(|_| invalid())?;
                    if !name.to_ascii_lowercase().ends_with(".json") {
                        continue;
                    }
                    if name.contains(['/', '\\', ':']) || name.starts_with('.') {
                        return Err(invalid());
                    }
                    let items = bundle["profiles"].as_array_mut().ok_or_else(invalid)?;
                    if items.len() >= 12 {
                        return Err(invalid());
                    }
                    let file = open(&profiles.join(name), READ, false)?;
                    let mut profile: Value =
                        strict::parse(&bytes(&file)?, MAX, 32).map_err(|_| invalid())?;
                    // Only the independently validated profile payload is mapped.
                    profile
                        .as_object_mut()
                        .ok_or_else(invalid)?
                        .remove("native_profile");
                    items.push(profile);
                    held.push(file);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        let mut s = serde_json::from_slice::<legacy::Bundle>(&serde_json::to_vec(&bundle)?)
            .ok()
            .and_then(legacy::migrate)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "unsupported legacy data"))?;
        s.mini_saved = bundle.get("mini-layout.json").is_some();
        Ok(Some(s))
    }
    pub fn load(&mut self) -> io::Result<(State, Option<Settings>)> {
        if self.sealed {
            return Err(invalid());
        }
        self.state = None;
        self.inspection.clear();
        let result = self.load_inner()?;
        self.state = Some(result.0);
        Ok(result)
    }
    fn load_inner(&mut self) -> io::Result<(State, Option<Settings>)> {
        self.previous = None;
        self.unmapped.clear();
        let dest = self.data.join(CURRENT);
        if let Some(file) = optional(&dest, READ)? {
            let raw = bytes(&file)?;
            #[derive(Deserialize)]
            struct Header {
                #[serde(rename = "Version")]
                version: u64,
            }
            if let Ok(h) = serde_json::from_slice::<Header>(&raw) {
                if h.version > 10 {
                    return Ok((State::ReadOnly(h.version), None));
                }
            }
            if let Ok(v) = strict::parse::<Value>(&raw, MAX, 32) {
                if let Some(n) = v
                    .pointer("/Settings/Mini/Version")
                    .and_then(Value::as_u64)
                    .filter(|n| *n > 1)
                {
                    return Ok((State::ReadOnly(n), None));
                }
            }
            if let Ok(s) = decode(&raw) {
                self.previous = Some(raw);
                return Ok((State::Loaded, Some(s)));
            }
            drop(file);
            let corrupt = open(&dest, READ | DELETE, false)?;
            if bytes(&corrupt)? != raw {
                return Err(invalid());
            }
            for i in 0..SLOTS {
                match rename(&corrupt, &self.data.join(bad(i)), false) {
                    Ok(()) => return Ok((State::Quarantined, None)),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e),
                }
            }
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "quarantine full",
            ));
        }
        for i in 0..SLOTS {
            if optional(&self.data.join(bad(i)), READ)?.is_some() {
                return Ok((State::Quarantined, None));
            }
        }
        let Some(s) = self.import()? else {
            return Ok((State::NoSource, None));
        };
        self.commit(&s, false)?;
        Ok((State::Migrated, Some(s)))
    }
    /// Candidate provisioning only. Never bootstrap over a prior import, an
    /// incomplete transaction, a quarantine sample or any unknown entry.
    pub fn initialize_clean(&mut self) -> io::Result<bool> {
        if self.previous.is_some() {
            return Ok(false);
        }
        for entry in fs::read_dir(&self.data)? {
            if entry?.file_name() != "openme-config.lock" {
                return Ok(false);
            }
        }
        self.commit(&Settings::default(), false)?;
        Ok(true)
    }
    pub(crate) fn committed(&self) -> Option<Settings> {
        self.previous.as_deref().and_then(|b| decode(b).ok())
    }
    pub fn save(&mut self, s: &Settings) -> io::Result<()> {
        if self.previous.is_none() {
            return Err(invalid());
        }
        self.commit(s, true)
    }
    fn commit(&mut self, s: &Settings, replace: bool) -> io::Result<()> {
        if self.sealed {
            return Err(invalid());
        }
        self.inspection.clear();
        let raw = encode(s)?;
        let dest = self.data.join(CURRENT);
        let mut pending = open(
            &self.data.join("openme-config.pending"),
            WRITE | DELETE,
            true,
        )?;
        let result = (|| {
            pending.write_all(&raw)?;
            pending.sync_all()?;
            let current = optional(&dest, READ)?.as_ref().map(bytes).transpose()?;
            if current != self.previous {
                return Err(invalid());
            }
            rename(&pending, &dest, replace)
        })();
        if result.is_err() {
            dispose(&pending)?;
        }
        result?;
        self.previous = Some(raw);
        self.state = Some(State::Loaded);
        Ok(())
    }
}
#[cfg(test)]
pub(crate) mod tests;

impl Store {
    /// Save only the command's fields. An earlier failed write must never
    /// hitch a ride on a later independent confirmation.
    pub(crate) fn persist(
        &mut self,
        c: &openme_protocol::Command,
        s: &openme_protocol::Snapshot,
    ) -> crate::driver::Save {
        use crate::driver::Save;
        use openme_protocol::Command::*;
        let Some(mut x) = self.previous.as_deref().and_then(|b| decode(b).ok()) else {
            return Save::Blocked;
        };
        match c {
            Gpu { .. } if s.switching.status == openme_protocol::GpuStatus::Balanced => x.mode = 1,
            Manage { active, edit } => {
                if *active != x.book.active || !s.book.valid() || s.book.turbo.is_none() {
                    return Save::Blocked;
                }
                let restored = matches!(edit, openme_protocol::TuneEdit::RestoreDefaults);
                let Some(rows) = s
                    .book
                    .items
                    .iter()
                    .map(|item| {
                        if item.id == s.book.active {
                            return Some(s.book.saved);
                        }
                        x.book
                            .items
                            .iter()
                            .zip(&x.presets)
                            .find(|(old, _)| old.id == item.id)
                            .map(|(_, t)| *t)
                            .or_else(|| {
                                if restored {
                                    s.book.default_for(item)
                                } else {
                                    None
                                }
                            })
                    })
                    .collect::<Option<Vec<_>>>()
                else {
                    return Save::Blocked;
                };
                x.presets = rows;
                x.book = s.book.persistent();
                x.custom.choice = s.custom.choice.clone();
            }
            Mode(3) | ApplyTuning(_) => {
                if matches!(c, ApplyTuning(_)) {
                    if x.book.items != s.book.items {
                        return Save::Blocked;
                    }
                    let Some(i) = s.book.items.iter().position(|p| p.id == s.book.active) else {
                        return Save::Blocked;
                    };
                    x.presets[i] = s.book.saved;
                    x.book = s.book.persistent();
                }
                x.custom = s.custom.clone();
                x.mode = s.mode;
                x.applied = s.prefs.tuning;
            }
            Mode(v) if *v == s.mode => x.mode = *v,
            Lighting(_) => {
                x.swatch = s.color;
                x.custom_rgb = s.prefs.custom_rgb;
            }
            Power(openme_protocol::PowerCommand::SetPowerPolicy {
                key: openme_protocol::PolicyKey::Link,
                enabled,
                ..
            }) if s.power.supply[2].enabled == Some(*enabled) => x.performance_link = *enabled,
            Power(openme_protocol::PowerCommand::SetPowerPolicy {
                key: openme_protocol::PolicyKey::Office,
                enabled,
                ..
            }) if s.power.supply[3].enabled == Some(*enabled) => x.sleep_office = *enabled,
            LowRefresh(v) if *v == s.low => x.low_refresh = *v,
            Toggle(5) => x.toggles[5] = s.toggles[5],
            cmd if cmd.display_edit() => {
                x.color = s.prefs.color;
                x.filter = s.prefs.filter;
            }
            Preference(openme_protocol::Preference::RestoreMode) => {
                x.options.restore_mode = s.options.restore_mode
            }
            Preference(openme_protocol::Preference::RestoreFilter) => {
                x.options.restore_filter = s.options.restore_filter
            }
            Preference(openme_protocol::Preference::Startup) => return Save::Blocked,
            Preference(openme_protocol::Preference::BatteryPerformance) => {
                self.dc_notice = None;
                if s.released()
                    || (s.declarative
                        && !s.panel_route.is_some_and(openme_protocol::PanelRoute::wmi))
                {
                    return Save::Blocked;
                }
                x.options.battery_performance = s.options.battery_performance;
                let Ok(Some(change)) = self.dc_change(x.options.battery_performance) else {
                    return Save::Failed;
                };
                if self.save(&x).is_err() {
                    return Save::Failed;
                }
                self.dc_notice = change.1;
                change.commit();
                return Save::Saved;
            }
            Preference(_) => {
                let old = x.options.startup;
                let dc = x.options.battery_performance;
                x.options = s.options;
                x.options.startup = old;
                x.options.battery_performance = dc;
            }
            Layout(order) if order == &s.tiles => x.tiles.clone_from(order),
            SaveMini { layout, .. } if layout == &s.mini.effective => {
                x.mini.clone_from(layout);
                x.mini_saved = true;
            }
            _ => return Save::Blocked,
        }
        if !x.valid() {
            return Save::Blocked;
        }
        if self.save(&x).is_ok() {
            Save::Saved
        } else {
            Save::Failed
        }
    }
}

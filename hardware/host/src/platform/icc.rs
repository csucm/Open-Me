//! A short-lived, serialized owner. Only the private directory binds IDs to names.
use hardware_adapter::driver::{IccControl, IccResult};
use openme_protocol::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
// Diagnostic names are fixed at compile time. Never format device or profile text.
macro_rules! diag {
    ($step:ident, $reason:expr $(, $key:ident = $value:expr)* $(,)?) => {{
        let reason: IccReason = $reason;
        eprintln!(concat!("icc.diag step=", stringify!($step), " reason={:?}", $(" ", stringify!($key), "={}",)*),
            reason, $(i64::from($value),)*);
        reason
    }};
}

mod files;
mod native;
mod panel;
#[cfg(test)]
mod tests;

type Res<T> = Result<T, IccReason>;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
#[repr(i32)]
enum ProfileScope {
    SystemWide = 0,
    CurrentUser = 1,
}
fn digest(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}
fn filename(sum: [u8; 32]) -> String {
    format!(
        "OpenMe_{}.icm",
        sum.iter().map(|b| format!("{b:02x}")).collect::<String>()
    )
}
fn owned(name: &str, bytes: &[u8]) -> bool {
    filename(digest(bytes)) == name
}
fn safe(name: &str) -> bool {
    let ext = name.to_ascii_lowercase();
    name.len() <= 240
        && !name.starts_with(['.', ' '])
        && !name.contains(['\\', '/', ':', '"', '?', '*', '<', '>', '|'])
        && !name.chars().any(char::is_control)
        && (ext.ends_with(".icm") || ext.ends_with(".icc"))
}
fn key(data: &[u8]) -> u64 {
    u64::from_le_bytes(digest(data)[..8].try_into().unwrap()).max(1)
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct Panel {
    adapter_luid_hi: i32,
    adapter_luid_lo: u32,
    source_id: u32,
    target_id: u32,
    monitor_hash: [u8; 32],
}
impl Panel {
    // Schema 1 pinned the panel, not the surrounding extended desktop.
    fn epoch(&self) -> u64 {
        key(&serde_json::to_vec(self).expect("fixed panel fields"))
    }
    fn id(&self, name: &str) -> IccId {
        IccId(key(
            &[self.monitor_hash.as_slice(), name.as_bytes()].concat()
        ))
    }
}
#[derive(PartialEq, Eq, Clone, Debug)]
struct Live {
    panel: Panel,
    topology: [u8; 32],
    scope: ProfileScope,
    acm: AcmStatus,
    default: Option<String>,
    list: Vec<String>,
}
impl Live {
    fn check(&self) -> Res<()> {
        if self.list.len() > 128
            || self.default.is_none() != self.list.is_empty()
            || self
                .default
                .as_ref()
                .is_some_and(|d| !self.list.contains(d))
            || self
                .list
                .iter()
                .enumerate()
                .any(|(i, n)| !safe(n) || self.list[..i].iter().any(|p| p.eq_ignore_ascii_case(n)))
        {
            return Err(IccReason::Readback);
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Eq, PartialEq)]
enum Association {
    Add,
    AddDefault,
    Remove,
}
#[derive(Clone, Copy)]
enum ReadStage {
    Ready,
    Read,
    Verify,
    Post,
}

trait System {
    fn live(&self, stage: ReadStage) -> Res<Live>;
    fn installed(&self, name: &str) -> Res<Option<[u8; 32]>>;
    fn install(&self, path: &Path) -> Res<()>;
    fn associate(&self, name: &str, op: Association) -> Res<()>;
    fn select(&self, name: &str) -> Res<()>;
    fn set_acm(&self, enabled: bool) -> Res<Live>;
    fn unreferenced(&self, name: &str) -> bool;
    fn uninstall(&self, name: &str) -> Res<()>;
}
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct State {
    schema: u8,
    panel: Panel,
    topology_epoch: u64,
    scope: ProfileScope,
    #[serde(deserialize_with = "Option::deserialize")]
    original_default: Option<String>,
    original_list: Vec<String>,
    openme_installed: Vec<String>,
    openme_associated: Vec<String>,
    captured_at_epoch: u64,
    #[serde(deserialize_with = "Option::deserialize")]
    expected_default: Option<String>,
}
impl State {
    fn capture(l: &Live) -> Self {
        Self {
            schema: 2,
            panel: l.panel.clone(),
            topology_epoch: l.panel.epoch(),
            scope: l.scope,
            original_default: l.default.clone(),
            original_list: l.list.clone(),
            openme_installed: vec![],
            openme_associated: vec![],
            captured_at_epoch: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            expected_default: l.default.clone(),
        }
    }
    fn matches(&self, l: &Live) -> Res<()> {
        l.check()?;
        let mut expected = self.original_list.clone();
        expected.extend(self.openme_associated.clone());
        expected.sort();
        if !(self.schema == 2 || (self.schema == 1 && self.scope == ProfileScope::CurrentUser))
            || self.scope != l.scope
            || self.panel != l.panel
            || self.topology_epoch != l.panel.epoch()
            || self.original_default.is_none() != self.original_list.is_empty()
            || self
                .original_default
                .as_ref()
                .is_some_and(|d| !self.original_list.contains(d))
            || self.expected_default != l.default
            || expected != l.list
            || self
                .openme_installed
                .iter()
                .any(|n| !safe(n) || !n.starts_with("OpenMe_") || self.original_list.contains(n))
        {
            return Err(IccReason::Conflict);
        }
        Ok(())
    }
    fn status(&self, acm: AcmStatus, forced: bool) -> IccStatus {
        let stage = if self.expected_default != self.original_default
            || !self.openme_associated.is_empty()
        {
            IccStage::Applied
        } else {
            IccStage::Available
        };
        IccStatus {
            stage,
            reason: IccReason::None,
            scope: match self.scope {
                ProfileScope::SystemWide => IccScope::System,
                ProfileScope::CurrentUser => IccScope::User,
            },
            acm,
            active_id: self.expected_default.as_deref().map(|n| self.panel.id(n)),
            default_id: self.original_default.as_deref().map(|n| self.panel.id(n)),
            panel_epoch: self.topology_epoch,
            filter_forced_off: forced,
        }
    }
}
struct Directory {
    live: Live,
    names: Vec<String>,
    catalog: IccCatalog,
    state: Option<State>,
}
impl Directory {
    fn read(sys: &impl System, root: &Path, revision: u64) -> Res<(Self, IccStatus)> {
        let live = sys.live(ReadStage::Read)?;
        live.check()?;
        let (_, state) = files::Disk::load(root)?;
        let snapshot = state.clone().unwrap_or_else(|| State::capture(&live));
        snapshot.matches(&live)?;
        let status = snapshot.status(live.acm, false);
        let mut catalog = IccCatalog {
            revision,
            panel_key: live.panel.monitor_hash,
            entries: vec![],
            active_id: status.active_id,
            default_id: status.default_id,
            scope: status.scope,
        };
        let mut names: Vec<String> = Vec::new();
        let mut add = |name: &str, kind, label, sha256, installed| {
            if names.len() == 32 || names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                return false;
            }
            let associated = live.list.iter().find(|n| n.eq_ignore_ascii_case(name));
            let name = associated.map_or(name, String::as_str);
            let id = live.panel.id(name);
            if catalog.entries.iter().any(|e| e.id == id) {
                return false;
            }
            names.push(name.to_owned());
            catalog.entries.push(IccEntry {
                id,
                kind,
                label,
                sha256,
                installed: installed || associated.is_some(),
                associated: associated.is_some(),
                active: live.default.as_deref() == Some(name),
            });
            true
        };
        if let Some(original) = &snapshot.original_default {
            add(original, IccKind::Factory, IccLabel::Original, None, true);
        }
        for (i, hash) in files::inventory(root)
            .unwrap_or_default()
            .into_iter()
            .enumerate()
        {
            let name = filename(hash);
            add(
                &name,
                IccKind::Builtin,
                files::PRESETS[i].3,
                Some(hash),
                snapshot.openme_installed.contains(&name),
            );
        }
        // Reserve the active profile before truncating the remaining associations.
        let (mut imported, mut system) = (1, 1);
        for name in live.default.iter().chain(&live.list) {
            if snapshot.openme_installed.contains(name) {
                if add(
                    name,
                    IccKind::Imported,
                    IccLabel::Imported(imported),
                    None,
                    true,
                ) {
                    imported += 1;
                }
            } else if add(name, IccKind::System, IccLabel::System(system), None, true) {
                system += 1;
            }
        }
        if !catalog.valid(status) || sys.live(ReadStage::Read)? != live {
            return Err(IccReason::Conflict);
        }
        Ok((
            Self {
                live,
                names,
                catalog,
                state,
            },
            status,
        ))
    }
    fn apply(self, sys: &impl System, root: &Path, cmd: &Command) -> Res<IccStatus> {
        if !cmd.allowed_icc(Some(&self.catalog)) || sys.live(ReadStage::Verify)? != self.live {
            return Err(IccReason::Conflict);
        }
        let (mut disk, saved) = files::Disk::load(root)?;
        if saved != self.state {
            return Err(IccReason::Conflict);
        }
        let mut state = saved.unwrap_or_else(|| State::capture(&self.live));
        state.matches(&self.live)?;
        state.schema = 2;
        if let Command::SetAcm(enabled) = cmd {
            if !self.live.acm.writable() {
                return Err(IccReason::Unsupported);
            }
            let live = sys.set_acm(*enabled)?;
            if live.panel != self.live.panel
                || live.topology != self.live.topology
                || live.scope != self.live.scope
                || live.acm.enabled != *enabled
                || !live.acm.writable()
            {
                return Err(IccReason::Conflict);
            }
            state.matches(&live)?;
            return Ok(state.status(live.acm, false));
        }
        let (name, bytes) = match cmd {
            Command::SelectIcc(id) => {
                let i = self
                    .catalog
                    .entries
                    .iter()
                    .position(|e| e.id == *id)
                    .ok_or(IccReason::Conflict)?;
                let entry = &self.catalog.entries[i];
                let bytes = if entry.kind == IccKind::Builtin {
                    let index = files::PRESETS
                        .iter()
                        .position(|p| p.3 == entry.label)
                        .ok_or(IccReason::Invalid)?;
                    Some(files::preset(root, index)?)
                } else {
                    None
                };
                (Some(self.names[i].clone()), bytes)
            }
            Command::ImportIcc { sha256, bytes, .. }
                if digest(bytes) == *sha256 && validate_icc(bytes).is_ok() =>
            {
                (Some(filename(*sha256)), Some(bytes.clone()))
            }
            Command::RestoreIcc if self.state.is_some() => (state.original_default.clone(), None),
            _ => return Err(IccReason::Invalid),
        };
        let mut tx = Transaction {
            pinned: &self.live,
            sys,
            disk: &mut disk,
            state: &mut state,
        };
        tx.verify()?;
        tx.disk.save(tx.state)?;
        let restore = matches!(cmd, Command::RestoreIcc);
        if let Some(name) = name {
            if let Some(bytes) = bytes {
                let hash = digest(&bytes);
                match sys.installed(&name)? {
                    None => {
                        tx.verify()?;
                        tx.disk.stage(&name, &bytes, |path| {
                            tx.verify()?;
                            sys.install(path)
                        })?;
                        if sys.installed(&name)? != Some(hash) {
                            return Err(IccReason::Install);
                        }
                        if !tx.state.openme_installed.contains(&name) {
                            tx.state.openme_installed.push(name.clone());
                        }
                        tx.checkpoint()?;
                    }
                    Some(h) if h == hash && tx.state.openme_installed.contains(&name) => (),
                    _ => return Err(IccReason::Install),
                }
            } else if tx.state.openme_installed.contains(&name)
                && !sys
                    .installed(&name)?
                    .is_some_and(|sum| filename(sum) == name)
            {
                return Err(IccReason::Conflict);
            } else if !self.live.list.contains(&name) && sys.installed(&name)?.is_none() {
                return Err(IccReason::Conflict);
            }
            let added = !self.live.list.contains(&name);
            if added {
                tx.verify()?;
                if tx.state.expected_default.is_none() {
                    sys.associate(&name, Association::AddDefault)?;
                    tx.state.expected_default = Some(name.clone());
                } else {
                    sys.associate(&name, Association::Add)?;
                }
                tx.state.openme_associated.push(name.clone());
                tx.checkpoint()?;
            }
            if tx.state.expected_default.as_ref() != Some(&name) {
                tx.verify()?;
                if let Err(e) = sys.select(&name) {
                    if added && tx.verify().is_ok() {
                        tx.remove_last()?;
                    }
                    return Err(e);
                }
                tx.state.expected_default = Some(name);
                tx.checkpoint()?;
            }
        }
        if restore {
            while !tx.state.openme_associated.is_empty() {
                tx.remove_last()?;
            }
            for n in tx.state.openme_installed.clone().into_iter().rev() {
                tx.verify()?;
                if sys.unreferenced(&n) && sys.installed(&n)?.is_some_and(|h| filename(h) == n) {
                    sys.uninstall(&n)?;
                    tx.state.openme_installed.retain(|x| x != &n);
                    tx.checkpoint()?;
                }
            }
        }
        tx.verify()?;
        let mut status = tx.state.status(self.live.acm, false);
        if !restore {
            status.stage = IccStage::Applied;
        }
        Ok(status)
    }
}
struct Transaction<'a, S> {
    pinned: &'a Live,
    sys: &'a S,
    disk: &'a mut files::Disk,
    state: &'a mut State,
}
impl<S: System> Transaction<'_, S> {
    fn verify(&self) -> Res<()> {
        self.verify_at(ReadStage::Verify)
    }
    fn verify_at(&self, stage: ReadStage) -> Res<()> {
        let live = self.sys.live(stage)?;
        if live.topology != self.pinned.topology || live.acm != self.pinned.acm {
            return Err(IccReason::Conflict);
        }
        self.state.matches(&live)
    }
    fn checkpoint(&mut self) -> Res<()> {
        self.verify_at(ReadStage::Post)?;
        self.disk.save(self.state)
    }
    fn remove_last(&mut self) -> Res<()> {
        self.verify()?;
        // Keep the active profile until last on an originally empty display.
        // Otherwise Windows may promote an arbitrary remaining association.
        let s = &mut self.state;
        let i = s
            .openme_associated
            .iter()
            .rposition(|n| Some(n) != s.expected_default.as_ref())
            .unwrap_or(0);
        let name = s.openme_associated.get(i).ok_or(IccReason::Conflict)?;
        let active = s.expected_default.as_ref() == Some(name);
        if s.original_list.contains(name)
            || (active && (s.original_default.is_some() || s.openme_associated.len() != 1))
        {
            return Err(IccReason::Conflict);
        }
        self.sys.associate(name, Association::Remove)?;
        s.openme_associated.remove(i);
        if active {
            s.expected_default = None;
        }
        self.checkpoint()
    }
}
pub(super) struct Controller {
    root: PathBuf,
    revision: u64,
    cache: Option<Directory>,
}
impl Controller {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            revision: 0,
            cache: None,
        }
    }
    fn run(&mut self, op: &Command, sys: &impl System) -> IccResult {
        let cached = self.cache.take();
        if matches!(op, Command::ReadIcc) {
            self.revision = self.revision.checked_add(1).ok_or(IccReason::Conflict)?;
            let (directory, status) = Directory::read(sys, &self.root, self.revision)?;
            let cat = directory.catalog.clone();
            self.cache = Some(directory);
            Ok((status, Some(cat)))
        } else {
            let status = cached
                .ok_or(IccReason::Conflict)?
                .apply(sys, &self.root, op)?;
            Ok((status, None))
        }
    }
}
impl IccControl for Controller {
    fn ready(&self, op: &Command) -> bool {
        let Some(dir) = self.cache.as_ref() else {
            return false;
        };
        // Reject stale display or corrupt input before touching a working filter.
        if let Command::ImportIcc { bytes, sha256, .. } = op {
            if digest(bytes) != *sha256 {
                return false;
            }
        }
        if matches!(op, Command::RestoreIcc) && dir.state.is_none() {
            return false;
        }
        if let Command::SelectIcc(id) = op {
            let Some(e) = dir.catalog.entries.iter().find(|e| e.id == *id) else {
                return false;
            };
            if e.kind == IccKind::Builtin
                && !files::PRESETS
                    .iter()
                    .position(|p| p.3 == e.label)
                    .is_some_and(|i| files::preset(&self.root, i).is_ok())
            {
                return false;
            }
        }
        if matches!(op, Command::SetAcm(_)) && !dir.live.acm.writable() {
            return false;
        }
        native::Api::open()
            .and_then(|api| api.live(ReadStage::Ready))
            .is_ok_and(|l| l == dir.live)
            && files::Disk::load(&self.root).is_ok_and(|(_, state)| state == dir.state)
    }
    fn invalidate(&mut self) {
        self.cache = None;
    }
    fn execute(&mut self, op: &Command) -> IccResult {
        let api = native::Api::open()?;
        self.run(op, &api)
    }
}

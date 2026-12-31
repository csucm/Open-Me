//! Only Core holds the file handles. The panel receives a one-use inspection
//! number, never a file name to open or a configuration to deserialize.
use super::*;
use openme_protocol::{
    wire::{StorageOp, StorageState},
    ConfigStatus, DataAction, StorageInfo,
};
use std::io::{Seek, SeekFrom};

#[derive(Default)]
pub(super) struct Inspection {
    next: u64,
    offered: Option<(StorageInfo, Slots)>,
}
impl Inspection {
    pub(super) fn clear(&mut self) {
        self.offered = None;
    }
}

#[derive(Default, PartialEq)]
struct Slots {
    manual: Option<Vec<u8>>,
    before: Option<Vec<u8>>,
}

fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    optional(path, READ)?.as_ref().map(bytes).transpose()
}

fn canonical(raw: &[u8]) -> io::Result<Vec<u8>> {
    let data = encode(&decode(raw)?)?;
    if data.len() > MAX {
        return Err(invalid());
    }
    Ok(data)
}

fn directory(dir: &Path, create: bool) -> io::Result<Option<File>> {
    match pin(dir) {
        Ok(handle) => Ok(Some(handle)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if !create {
                return Ok(None);
            }
            fs::create_dir(dir)?;
            pin(dir).map(Some)
        }
        Err(e) => Err(e),
    }
}

fn slots(dir: &Path) -> io::Result<Slots> {
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        if name != "manual.json" && name != "before-change.json" {
            return Err(invalid());
        }
    }
    let load = |name: &str| -> io::Result<_> {
        let raw = read(&dir.join(name))?;
        if let Some(ref data) = raw {
            canonical(data)?;
        }
        Ok(raw)
    };
    Ok(Slots {
        manual: load("manual.json")?,
        before: load("before-change.json")?,
    })
}

// The exclusive handle follows the rename, so readback cannot race a new writer.
struct Stage {
    file: File,
    pending: bool,
}
impl Drop for Stage {
    fn drop(&mut self) {
        if self.pending {
            let _ = dispose(&self.file);
        }
    }
}
impl Stage {
    fn new(dest: &Path, raw: &[u8]) -> io::Result<Self> {
        let file = open(&dest.with_extension("pending"), READ | WRITE | DELETE, true)?;
        let mut stage = Self {
            file,
            pending: true,
        };
        stage.file.write_all(raw)?;
        stage.file.sync_all()?;
        stage.verify(raw)?;
        Ok(stage)
    }
    fn verify(&mut self, raw: &[u8]) -> io::Result<()> {
        self.file.seek(SeekFrom::Start(0))?;
        if bytes(&self.file)? != raw {
            return Err(invalid());
        }
        Ok(())
    }
    fn publish(&mut self, path: &Path, replace: bool) -> io::Result<()> {
        rename(&self.file, path, replace)?;
        self.pending = false;
        Ok(())
    }
}

impl Store {
    fn check_source(&self) -> io::Result<()> {
        let active = matches!(self.state, Some(State::Loaded | State::Migrated));
        if self.sealed
            || self.previous.is_some() != active
            || !matches!(
                self.state,
                Some(State::Loaded | State::Migrated | State::NoSource | State::Quarantined)
            )
        {
            return Err(invalid());
        }
        let pristine = matches!(self.state, Some(State::NoSource));
        for entry in fs::read_dir(&self.data)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_str().ok_or_else(invalid)?;
            if name == "openme-config.lock" {
                continue;
            }
            if name == "profiles" {
                let _dir = pin(&entry.path())?;
                for file in fs::read_dir(entry.path())? {
                    if pristine {
                        return Err(invalid());
                    }
                    local_files::pin_read(&file?.path())?;
                }
                continue;
            }
            if name.eq_ignore_ascii_case("openme-config.pending")
                || (pristine
                    && !matches!(
                        name,
                        CLOCK_RECEIPT
                            | OBSERVED_CURVES
                            | factory::LOCAL_TABLES
                            | factory::EXIT
                            | factory::DIAG
                            | factory::WRITTEN
                            | T140_MODE
                            | FACTORY_MODE
                            | BATTERY_LIMIT
                            | GPU_UNLOCK
                            | GPU_BOOT
                    )
                    && !(0..SLOTS).any(|i| bad(i) == name))
            {
                return Err(invalid());
            }
            local_files::pin_read(&entry.path())?;
        }
        if read(&self.data.join(CURRENT))? != self.previous {
            return Err(invalid());
        }
        if let Some(raw) = &self.previous {
            canonical(raw)?;
        }
        Ok(())
    }

    fn inspect_storage(&mut self, root: &Path, dir: &Path) -> io::Result<StorageInfo> {
        self.inspection.clear();
        let mut info = StorageInfo {
            root: root.to_str().ok_or_else(invalid)?.to_owned(),
            status: match self.state.ok_or_else(invalid)? {
                State::Loaded => ConfigStatus::Loaded,
                State::Migrated => ConfigStatus::Migrated,
                State::NoSource => ConfigStatus::NoSource,
                State::ReadOnly(n) => ConfigStatus::ReadOnly(n),
                State::Quarantined => ConfigStatus::Quarantined,
            },
            manual: false,
            before: false,
            ticket: 0,
        };
        let checked = self
            .check_source()
            .and_then(|_| match directory(dir, false)? {
                Some(_pin) => slots(dir),
                None => Ok(Slots::default()),
            });
        if let Ok(data) = checked {
            info.manual = data.manual.is_some();
            info.before = data.before.is_some();
            self.inspection.next = self.inspection.next.checked_add(1).ok_or_else(invalid)?;
            info.ticket = self.inspection.next;
            self.inspection.offered = Some((info.clone(), data));
        }
        Ok(info)
    }

    pub(crate) fn manage(&mut self, op: StorageOp) -> StorageState {
        let Some(root) = self.data.parent().map(Path::to_owned) else {
            return StorageState::Failed;
        };
        let dir = root.join("maintenance/config-backups");
        match op {
            StorageOp::Inspect => self.inspect_storage(&root, &dir).map(StorageState::Info),
            StorageOp::Confirm { ticket, action, .. } => {
                let Some((info, expected)) = self.inspection.offered.take() else {
                    return StorageState::Stale;
                };
                if info.ticket != ticket || !info.allows(action) {
                    return StorageState::Stale;
                }
                self.change(&dir, action, expected)
            }
        }
        .unwrap_or(StorageState::Failed)
    }

    fn change(
        &mut self,
        dir: &Path,
        action: DataAction,
        expected: Slots,
    ) -> io::Result<StorageState> {
        self.check_source()?;
        let _pin = directory(dir, true)?.ok_or_else(invalid)?;
        if slots(dir)? != expected {
            return Ok(StorageState::Stale);
        }
        let dest = self.data.join(CURRENT);
        let old = self.previous.as_deref();
        if action == DataAction::Backup {
            let raw = canonical(old.ok_or_else(invalid)?)?;
            let manual = dir.join("manual.json");
            let mut backup = Stage::new(&manual, &raw)?;
            if read(&dest)? != self.previous || read(&manual)? != expected.manual {
                return Ok(StorageState::Stale);
            }
            backup.publish(&manual, expected.manual.is_some())?;
            backup.verify(&raw)?;
            return Ok(StorageState::Saved);
        }
        let desired = match action {
            DataAction::Reset => encode(&Settings::default())?,
            DataAction::RestoreManual => {
                canonical(expected.manual.as_deref().ok_or_else(invalid)?)?
            }
            DataAction::RestoreBefore => {
                canonical(expected.before.as_deref().ok_or_else(invalid)?)?
            }
            DataAction::Backup => return Err(invalid()),
        };
        let before = dir.join("before-change.json");
        // Keep exact original bytes staged for rollback, including legacy versions.
        let mut undo = old.map(|raw| Stage::new(&before, raw)).transpose()?;
        let mut next = Stage::new(&dest, &desired)?;
        if read(&dest)? != self.previous
            || read(&before)? != expected.before
            || read(&dir.join("manual.json"))? != expected.manual
        {
            return Ok(StorageState::Stale);
        }
        let enabled = decode(&desired)?.options.battery_performance;
        let dc = if self
            .committed()
            .is_some_and(|s| s.options.battery_performance != enabled)
        {
            self.dc_change(enabled)?
        } else {
            None
        };
        next.publish(&dest, old.is_some())?;
        let mut verified = next.verify(&desired).is_ok();
        let mut backed_up = false;
        if let (Some(backup), Some(raw)) = (&mut undo, old) {
            if verified && backup.publish(&before, expected.before.is_some()).is_ok() {
                backed_up = true;
                verified = backup.verify(raw).is_ok();
            } else {
                drop(next);
                if read(&dest).is_ok_and(|v| v.as_deref() == Some(&desired))
                    && backup.publish(&dest, true).is_ok()
                {
                    return Err(invalid());
                }
                // A second I/O fault prevented rollback. Keep the rescue copy
                // and force shutdown rather than accepting stale settings.
                backup.pending = false;
                verified = false;
            }
        } else if !verified && dispose(&next.file).is_ok() {
            return Err(invalid());
        }
        if verified {
            if let Some(tx) = dc {
                tx.commit();
            }
        }
        self.sealed = true;
        self.previous = None;
        Ok(StorageState::ExitRequired {
            backed_up,
            verified,
        })
    }
}

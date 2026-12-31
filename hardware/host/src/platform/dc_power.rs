//! DC-only transaction. The host supplies this callback only to the resident
//! store; the pending config rename and the policy share one rollback guard.
use hardware_adapter::storage::DcChange;
use local_files::invalid;
use serde::{Deserialize, Serialize};
use std::{io, path::Path};

mod journal;
mod native;
#[cfg(test)]
mod tests;

const BEST: u128 = 0xded574b5_45a0_4f42_8737_46345c09c238;
const TARGET: [u32; 5] = [100, 2, 0, 0, 0];
const LIMITED: &str = "已优化可用的电池子项，电池电源模式未接管";
const DELETED: &str = "原电源计划已删除，已跳过该计划的电池子项";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Backup {
    scheme: [u8; 16],
    // None means this OS had no paired DC API. Never synthesize a baseline
    // on a later OS upgrade while this snapshot is outstanding.
    mode: Option<[u8; 16]>,
    indices: [Option<u32>; 5],
}
impl Backup {
    fn valid(&self) -> bool {
        self.scheme != [0; 16]
            && self.indices[..2].iter().all(Option::is_some)
            && self
                .indices
                .iter()
                .zip([100, 6, 100, 100, 2])
                .all(|(v, max)| v.is_none_or(|n| n <= max))
    }
}
trait Policy {
    fn active(&self) -> io::Result<u128>;
    fn exists(&self, plan: u128) -> io::Result<bool>;
    fn read(&self, plan: u128, i: usize) -> io::Result<u32>;
    fn write(&self, plan: u128, i: usize, value: u32) -> io::Result<()>;
    fn refresh_if_active(&self, plan: u128) -> io::Result<()>;
    fn mode(&self) -> io::Result<Option<u128>>;
    fn set_mode(&self, value: u128) -> io::Result<()>;
    fn effective_dc(&self) -> io::Result<()> {
        Ok(())
    }
}
trait Journal {
    fn load(&mut self) -> io::Result<Option<Backup>>;
    fn create(&mut self, saved: Backup) -> io::Result<()>;
    fn remove(&mut self) -> io::Result<()>;
}

fn check(ok: bool) -> io::Result<()> {
    ok.then_some(()).ok_or_else(invalid)
}

fn capture(io: &impl Policy) -> io::Result<Backup> {
    let plan = io.active()?;
    let mut indices = [None; 5];
    for (i, v) in indices.iter_mut().enumerate() {
        *v = if i < 2 {
            Some(io.read(plan, i)?)
        } else {
            io.read(plan, i).ok()
        };
    }
    let b = Backup {
        scheme: plan.to_be_bytes(),
        mode: io.mode()?.map(u128::to_be_bytes),
        indices,
    };
    check(b.valid() && io.active()? == plan)?;
    Ok(b)
}

#[derive(Default)]
struct Undo {
    values: [Option<u32>; 5],
    mode: Option<u128>,
}
impl Undo {
    fn rollback(&self, io: &impl Policy, plan: u128) -> bool {
        // Include the failed operation itself: an API error does not prove
        // that the setting was left untouched. Try every earlier step.
        let mut ok = true;
        if let Some(old) = self.mode {
            if io.mode().ok() != Some(Some(old)) {
                ok &= io.set_mode(old).is_ok();
            }
        }
        for (i, old) in self.values.iter().enumerate().rev() {
            if let Some(v) = old {
                if io.read(plan, i).ok() != Some(*v) {
                    ok &= io.write(plan, i, *v).is_ok();
                }
            }
        }
        if self.values.iter().any(Option::is_some) {
            ok &= io.refresh_if_active(plan).is_ok();
        }
        ok && self
            .values
            .iter()
            .enumerate()
            .all(|(i, v)| v.is_none_or(|n| io.read(plan, i).ok() == Some(n)))
            && self.mode.is_none_or(|v| io.mode().ok() == Some(Some(v)))
    }
}

fn apply(
    io: &impl Policy,
    b: Backup,
    enable: bool,
    fresh: bool,
    undo: &mut Undo,
) -> io::Result<Option<&'static str>> {
    let plan = u128::from_be_bytes(b.scheme);
    let present = io.exists(plan)?;
    check(!enable || present)?;
    let mode = b.mode.map(u128::from_be_bytes);
    let old_mode = match mode {
        Some(_) => Some(io.mode()?.ok_or_else(invalid)?),
        None => None,
    };
    if fresh {
        check(io.active()? == plan && old_mode == mode)?;
    }
    let mut wanted = b.indices;
    if present {
        for (i, saved) in wanted.iter_mut().enumerate() {
            let Some(original) = *saved else { continue };
            let old = io.read(plan, i)?;
            if fresh {
                check(original == old && io.active()? == plan)?;
            }
            let value = if enable { TARGET[i] } else { original };
            *saved = Some(value);
            if value != old {
                undo.values[i] = Some(old);
                io.write(plan, i, value)?;
                check(io.read(plan, i)? == value)?;
            }
        }
        // A previous process may have exited after its last index write
        // but before notifying Windows, even when all values now match.
        // Refresh can also change the configured overlay on some systems.
        // Never pass a supply-agnostic overlay setter, even during rollback.
        undo.mode = old_mode;
        io.refresh_if_active(plan)?;
    } else {
        eprintln!("{DELETED}");
    }
    if let (Some(before), Some(original)) = (old_mode, mode) {
        let value = if enable { BEST } else { original };
        if io.mode()? != Some(value) {
            undo.mode = Some(before);
            io.set_mode(value)?;
        }
        check(io.mode()? == Some(value))?;
        if enable {
            io.effective_dc()?;
        }
    }
    if present {
        for (i, value) in wanted.into_iter().enumerate() {
            if let Some(n) = value {
                check(io.read(plan, i)? == n)?;
            }
        }
    }
    if fresh {
        check(io.active()? == plan)?;
    }
    Ok(if !present {
        Some(DELETED)
    } else if enable && mode.is_none() {
        Some(LIMITED)
    } else {
        None
    })
}

fn transact(
    io: impl Policy + 'static,
    mut file: impl Journal + 'static,
    enable: bool,
) -> io::Result<DcChange> {
    let (b, fresh) = match file.load()? {
        Some(b) => {
            check(b.valid())?;
            (b, false)
        }
        None if !enable => return Ok(DcChange::new(None, |_| {})),
        None => {
            let b = capture(&io)?;
            file.create(b)?;
            (b, true)
        }
    };
    let mut undo = Undo::default();
    let result = apply(&io, b, enable, fresh, &mut undo);
    let mut finish = move |committed: bool| {
        let clear = if committed {
            !enable
        } else if undo.rollback(&io, u128::from_be_bytes(b.scheme)) {
            fresh
        } else {
            eprintln!("Windows 电池策略补偿未确认，保留快照");
            false
        };
        if clear && file.remove().is_err() {
            eprintln!("Windows 电池策略已复原，快照清理失败，保留至下次启动");
        }
    };
    match result {
        Ok(note) => Ok(DcChange::new(note, finish)),
        Err(e) => {
            finish(false);
            Err(e)
        }
    }
}

pub(super) fn begin(data: &Path, enable: bool) -> io::Result<DcChange> {
    transact(native::Windows, journal::FileJournal::new(data), enable)
}

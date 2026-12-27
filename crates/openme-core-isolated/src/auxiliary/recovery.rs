//! OM-024 isolated rehearsal. Decisions only: no paths supplied to the OS,
//! installation authority, startup registration or process control.
//! The old and new groups both model the isolated v15 pair, never 0.7.4.
use serde::Serialize;

pub const FILES: [&str; 5] = [
    "pair/openme-ui.exe",
    "pair/openme-core-isolated.exe",
    "pair/openme-pair.sha256",
    "single-ui.json",
    "settings.json",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Leaf {
    pub relative: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Group {
    pub files: Vec<Leaf>,
    pub schema: u64,
}

impl Group {
    fn size(&self) -> Option<u64> {
        if self.files.len() != FILES.len() {
            return None;
        }
        let mut total = 0_u64;
        for (file, name) in self.files.iter().zip(FILES) {
            if file.relative != name
                || file.bytes == 0
                || file.sha256.len() != 64
                || !file
                    .sha256
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase())
            {
                return None;
            }
            total = total.checked_add(file.bytes)?;
        }
        Some(total)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Conditions {
    pub same_volume: bool,
    pub free_bytes: u64,
    pub exclusive_access: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    Inventory,
    UnknownCurrent,
    MissingBackup,
    UnknownCandidate,
    Storage,
    Busy,
}

#[derive(Debug, Serialize)]
pub struct Plan {
    old: Group,
    candidate: Group,
}

impl Plan {
    /// Expected hashes come from independent fixtures. Observations require
    /// handle-based inspection of the closed pair and a readable document.
    pub fn preflight(
        old: Group,
        candidate: Group,
        current: &Group,
        backup: &Group,
        staged: &Group,
        conditions: Conditions,
    ) -> Result<Self, Stop> {
        let old_size = old.size().ok_or(Stop::Inventory)?;
        let new_size = candidate.size().ok_or(Stop::Inventory)?;
        if old.schema != 7 || candidate.schema != 8 {
            return Err(Stop::Inventory);
        }
        if current != &old {
            return Err(Stop::UnknownCurrent);
        }
        if backup != &old {
            return Err(Stop::MissingBackup);
        }
        if staged != &candidate {
            return Err(Stop::UnknownCandidate);
        }
        if !conditions.same_volume
            || conditions.free_bytes < old_size.checked_add(new_size).ok_or(Stop::Storage)?
        {
            return Err(Stop::Storage);
        }
        if !conditions.exclusive_access {
            return Err(Stop::Busy);
        }
        Ok(Self { old, candidate })
    }

    pub fn begin(self) -> Switch {
        Switch {
            plan: self,
            state: State::Replacing,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, Serialize)]
pub enum State {
    Replacing,
    Trial,
    Disabled,
    Restoring,
    OldVerified,
    AwaitUser,
}

pub struct Switch {
    plan: Plan,
    state: State,
}

impl Switch {
    pub fn state(&self) -> State {
        self.state
    }

    /// No transition authorizes an actual launch. Only one simulated entry
    /// may be selected, and only after a complete group readback.
    pub fn check_trial(&mut self, installed: Option<&Group>) {
        if self.state != State::Replacing {
            return;
        }
        self.state = if installed == Some(&self.plan.candidate) {
            State::Trial
        } else {
            State::Disabled
        };
    }

    pub fn disable(&mut self) {
        if matches!(self.state, State::Trial | State::Replacing) {
            self.state = State::Disabled;
        }
    }

    pub fn rollback(&mut self, released: bool, backup: Option<&Group>, data_preserved: bool) {
        self.state = if self.state == State::Disabled
            && released
            && data_preserved
            && backup == Some(&self.plan.old)
        {
            State::Restoring
        } else {
            State::AwaitUser
        };
    }

    pub fn finish(&mut self, restored: Option<&Group>, exclusive_entry: bool) {
        self.state = if self.state == State::Restoring
            && exclusive_entry
            && restored == Some(&self.plan.old)
        {
            State::OldVerified
        } else {
            State::AwaitUser
        };
    }
}

#[cfg(test)]
mod tests;

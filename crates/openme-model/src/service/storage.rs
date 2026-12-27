use serde::{Deserialize, Serialize};

pub const ISSUE_FORM: &str = "https://github.com/csucm/Open-Me/issues/new";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum OpenTarget {
    DataRoot,
    ConfigDir,
    BackupDir,
    PluginsDir,
    GitHubIssues,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum OpenResult {
    Accepted,
    Missing,
    Failed,
    Unconfirmed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum DataAction {
    Backup,
    Reset,
    RestoreManual,
    RestoreBefore,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ConfigStatus {
    Loaded,
    Migrated,
    ReadOnly(u64),
    Quarantined,
    NoSource,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StorageInfo {
    pub root: String,
    pub status: ConfigStatus,
    pub manual: bool,
    pub before: bool,
    pub ticket: u64,
}

impl StorageInfo {
    pub fn active(&self) -> bool {
        matches!(self.status, ConfigStatus::Loaded | ConfigStatus::Migrated)
    }

    pub fn allows(&self, action: DataAction) -> bool {
        self.ticket != 0
            && !matches!(self.status, ConfigStatus::ReadOnly(_))
            && match action {
                DataAction::Backup => self.active(),
                DataAction::Reset => true,
                DataAction::RestoreManual => self.manual,
                DataAction::RestoreBefore => self.before,
            }
    }
}

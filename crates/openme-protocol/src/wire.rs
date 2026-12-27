//! Bounded byte-stream encoding. Endpoint authentication belongs to the Windows adapter.
use super::*;
pub const REQUEST_LIMIT: usize = 6 << 20;
pub const REPLY_LIMIT: usize = 8 << 20;
pub fn length(prefix: [u8; 4], limit: usize) -> Checked<usize> {
    let n = u32::from_le_bytes(prefix) as usize;
    if n == 0 || n > limit.min(REPLY_LIMIT) {
        Err("invalid packet length")
    } else {
        Ok(n)
    }
}
pub fn packet(data: &[u8], limit: usize) -> Checked<Vec<u8>> {
    let size = u32::try_from(data.len())
        .map_err(|_| "packet overflow")?
        .to_le_bytes();
    length(size, limit)?;
    let mut out = Vec::with_capacity(data.len() + 4);
    out.extend(size);
    out.extend(data);
    Ok(out)
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub enum RepairOp {
    Poll,
    Confirm { revision: Revision, active: String },
}
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum OemRecovery {
    #[default]
    Unconfirmed,
    NotAttempted,
    PackageApplied,
    NoPackage,
    Failed,
}
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum CustomRecovery {
    #[default]
    Unconfirmed,
    Confirmed,
    Missing,
}
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RepairResult {
    pub windows_confirmed: bool,
    pub custom: CustomRecovery,
    pub oem: OemRecovery,
}
impl RepairResult {
    pub fn complete(self) -> bool {
        self.windows_confirmed
            && self.custom == CustomRecovery::Confirmed
            && self.oem == OemRecovery::PackageApplied
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub enum RepairState {
    Idle,
    Busy,
    Running,
    Stale,
    BackupFailed,
    Finished {
        result: RepairResult,
        backup: String,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub enum StorageOp {
    Inspect,
    Confirm {
        revision: Revision,
        ticket: u64,
        action: DataAction,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub enum StorageState {
    Info(StorageInfo),
    Busy,
    Stale,
    Failed,
    Saved,
    ExitRequired { backed_up: bool, verified: bool },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub enum NativePluginOp {
    Inspect {
        revision: Revision,
    },
    Refresh {
        revision: Revision,
    },
    SetEnabled {
        revision: Revision,
        plugin_id: String,
        digest: String,
        enabled: bool,
    },
    GrantAndApply {
        revision: Revision,
        plugin_id: String,
        digest: String,
    },
    Revoke {
        revision: Revision,
        plugin_id: String,
        digest: String,
    },
}

impl NativePluginOp {
    pub fn revision(&self) -> Revision {
        match self {
            Self::Inspect { revision }
            | Self::Refresh { revision }
            | Self::SetEnabled { revision, .. }
            | Self::GrantAndApply { revision, .. }
            | Self::Revoke { revision, .. } => *revision,
        }
    }

    pub fn valid(&self, current: Revision) -> bool {
        if self.revision() != current || current.0 == 0 {
            return false;
        }
        let valid_identity = |id: &str, digest: &str| {
            openme_model::plugin_package::identifier(id)
                && openme_model::plugin_package::hex_digest(digest)
        };
        match self {
            Self::SetEnabled {
                plugin_id, digest, ..
            }
            | Self::GrantAndApply {
                plugin_id, digest, ..
            }
            | Self::Revoke {
                plugin_id, digest, ..
            } => valid_identity(plugin_id, digest),
            _ => true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub enum NativePluginState {
    Info {
        revision: Revision,
        items: Vec<openme_model::NativePluginInfo>,
        rejected: u16,
        duplicates: u16,
        active_theme: Option<openme_model::ActiveStaticTheme>,
    },
    Busy,
    Stale,
    Failed,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Wire {
    Open(OpenTarget),
    Opened(OpenTarget, OpenResult),
    Storage(StorageOp),
    StorageState(StorageState),
    NativePlugins(NativePluginOp),
    NativePluginsState(NativePluginState),
    Repair(RepairOp),
    RepairState(RepairState),
    Desktop(Desktop),
    TrayDone(bool),
    #[cfg(feature = "candidate")]
    Presented(WakeSequence),
    #[cfg(feature = "candidate")]
    StartupQuery,
    #[cfg(feature = "candidate")]
    StartupChecked,
    Community(CommunityOp),
    CommunityState(Community),
    Hello,
    Attached(Attached),
    Wake {
        sequence: WakeSequence,
        target: Target,
    },
    PageRequest(PageRequest),
    PageData(PageData),
    Request(Request),
    Receipt(Receipt),
    Snapshot(Snapshot),
    SamplingPlan(SamplingPlan),
    PlanAck(PlanAck),
    Board(BoardFrame),
    ReleasePage(Return),
    Released(ReturnAck, Option<u64>),
    Drain(Return),
    Draining(ReturnAck),
    CommitExit(WakeSequence),
    Resume(WakeSequence, Option<u64>),
    ExitAck(WakeSequence, Outcome),
}
impl WakeSequence {
    pub fn observe(&mut self, next: Self) -> Checked<()> {
        if next <= *self {
            return Err("obsolete wake");
        }
        *self = next;
        Ok(())
    }
    pub fn resumes(self, seen: Self, draining: Self) -> bool {
        self == seen && self > draining
    }
}
impl Wire {
    pub fn bytes(self, lease: OperationLease) -> Checked<Vec<u8>> {
        let page = matches!(self, Self::PageData(_));
        let bytes = Frame::new(lease, self).encode()?;
        if page && bytes.len() > PAGE_BUDGET {
            return Err("page budget exceeded");
        }
        Ok(bytes)
    }
    pub fn parse(bytes: &[u8], lease: OperationLease, limit: usize) -> Checked<Self> {
        let msg = Frame::<Self>::decode(bytes, lease, limit)?.payload;
        if limit == REQUEST_LIMIT
            && bytes.len() > 1 << 20
            && !matches!(
                &msg,
                Self::Request(Request {
                    command: Command::ImportIcc { .. },
                    ..
                })
            )
        {
            return Err("oversized non-ICC request");
        }
        match &msg {
            Self::NativePlugins(_) | Self::NativePluginsState(_)
                if !cfg!(feature = "candidate") =>
            {
                return Err("unsupported native plugin operation")
            }
            Self::Request(Request { command, .. })
                if (cfg!(feature = "candidate")
                    && matches!(command, Command::Mode(3) | Command::ApplyTuning(_)))
                    || (!cfg!(feature = "candidate")
                        && matches!(command, Command::ApplyCpuFans { .. })) =>
            {
                return Err("unsupported tuning command")
            }
            Self::PageData(data) => {
                if bytes.len() > PAGE_BUDGET {
                    return Err("oversized page");
                }
                data.check(lease, &data.request)?;
            }
            Self::ReleasePage(r) if r.release.stopped_sampling.is_some() => {
                return Err("page returned session sampling")
            }
            Self::PageRequest(r) => r.validate(lease).map_err(DomainError::reason)?,
            _ => (),
        }
        Ok(msg)
    }
}
impl Release {
    pub fn valid(&self, lease: OperationLease) -> bool {
        self.unknown.is_none()
            && self
                .stopped_sampling
                .is_none_or(|(g, id)| g == lease.generation && id != 0)
            && self.return_trial.as_ref().is_none_or(Trial::valid)
            && self.revoke_plugin != Some(0)
    }
}
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum Activation {
    Caps,
    ModeKey,
    Preferred,
    Mini,
    Full,
    Stop,
}
impl Activation {
    pub fn target(self, options: Options) -> Option<Target> {
        match self {
            Self::Caps | Self::ModeKey | Self::Stop => None,
            Self::Full => Some(Target::Full),
            Self::Mini => Some(Target::Mini),
            Self::Preferred => Some(match options.wake {
                WakeMode::Full => Target::Full,
                WakeMode::Mini => Target::Mini,
                WakeMode::RememberLast if options.last_mini => Target::Mini,
                WakeMode::RememberLast => Target::Full,
            }),
        }
    }
    pub fn encode(self) -> Vec<u8> {
        format!("{PROFILE}/{}:{self:?}", FRONTEND_CONTRACT).into_bytes()
    }
    pub fn decode(data: &[u8]) -> Checked<Self> {
        [
            Self::Mini,
            Self::Full,
            Self::Preferred,
            Self::Stop,
            Self::ModeKey,
            Self::Caps,
        ]
        .into_iter()
        .find(|c| c.encode() == data)
        .ok_or("invalid activation")
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum Desktop {
    Settings,
    Shutdown,
    Run(Quick),
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum Quick {
    #[cfg(feature = "candidate")]
    Hardware {
        active: bool,
        expected: crate::Revision,
    },
    Mode(usize),
    Gpu {
        target: usize,
        expected: usize,
        running: usize,
        epoch: u64,
    },
    ReadGpu,
    Charge(u8),
    Toggle(usize, bool),
}
impl Quick {
    pub fn command(self, s: &Snapshot) -> Checked<Command> {
        if s.trial.is_some() {
            return Err("refresh trial pending");
        }
        let cmd = match self {
            #[cfg(feature = "candidate")]
            Self::Hardware { active, expected } => Command::Hardware { active, expected },
            Self::Mode(i @ 0..=2) => Command::Mode(i),
            Self::Gpu {
                target,
                expected,
                running,
                epoch,
            } if s.profile != 2 && target < 3 => Command::Gpu {
                target,
                expected,
                running,
                epoch,
            },
            Self::ReadGpu if s.profile != 2 => Command::ReadGpu,
            Self::Charge(n @ (60 | 80 | 100)) => Command::Battery(n),
            Self::Toggle(i @ 6..=7, old) if old == s.toggles[i] => Command::Toggle(i),
            _ => return Err("stale tray selection"),
        };
        cmd.apply(s)?;
        Ok(cmd)
    }
}

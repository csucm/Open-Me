//! Persisted intent and the actually applied identity are independent.
use crate::{TuneBook, TuneItem, TuningAccess};
use serde::{Deserialize, Serialize};

/// Display evidence only. Neither a saved preset nor an editor/write grant.
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomTargets {
    pub pl1: Option<u8>,
    pub tgp: Option<u16>,
    pub matched_name: Option<String>,
}

impl CustomTargets {
    pub fn valid(&self) -> bool {
        self.pl1.is_none_or(|w| (15..=235).contains(&w))
            && self.tgp.is_none_or(|w| (35..=210).contains(&w))
            && self
                .matched_name
                .as_ref()
                .is_none_or(|n| self.pl1.is_some() && self.tgp.is_some() && crate::tuning_name(n))
    }
}

#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Choice {
    #[default]
    Never,
    Selected(String),
    Missing,
}

#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Custom {
    pub choice: Choice,
    #[serde(deserialize_with = "applied")]
    pub applied: Option<TuneItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CustomPrompt {
    First,
    Missing,
    Discrete,
    Balanced,
}

fn applied<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<TuneItem>, D::Error> {
    Option::<TuneItem>::deserialize(d)
}

impl Custom {
    pub fn empty(&self) -> bool {
        self == &Self::default()
    }

    pub fn valid(&self, book: &TuneBook) -> bool {
        // Only an explicit selection changes active, except deletion which
        // invalidates the choice. The wire carries just this single book row.
        if let Choice::Selected(id) = &self.choice {
            if id.is_empty() || id != &book.active {
                return false;
            }
        }
        if let Some(item) = &self.applied {
            if self.choice == Choice::Never {
                return false;
            }
            let mut projection = book.selection();
            projection.active.clone_from(&item.id);
            projection.items = vec![item.clone()];
            if !projection.valid_projection()
                || book.items.iter().any(|p| p.id == item.id && p != item)
            {
                return false;
            }
        }
        true
    }

    pub fn blocked(&self, book: &TuneBook, access: TuningAccess) -> Option<CustomPrompt> {
        use CustomPrompt::*;
        match &self.choice {
            Choice::Never => Some(First),
            Choice::Missing => Some(Missing),
            Choice::Selected(id)
                if book.items.is_empty() || id != &book.active || !book.fits(&book.saved) =>
            {
                Some(Missing)
            }
            Choice::Selected(_) if !access.allows(book.current()) => Some(Discrete),
            _ => None,
        }
    }
    pub fn needs_discrete(&self) -> bool {
        self.applied.as_ref().is_some_and(TuneItem::needs_discrete)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum IgpuLock {
    #[default]
    None,
    Hard,
    SoftLocked,
    SoftUnlocked,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GpuStatus {
    #[default]
    Ready,
    Balanced,
    Unconfirmed,
    RunningOnly,
    BalanceFailed,
    /// A stable NVIDIA-driven internal panel, without a verified MUX mode.
    PanelOnly,
}
impl GpuStatus {
    pub fn confirmed(self) -> bool {
        matches!(self, Self::Ready | Self::Balanced | Self::RunningOnly)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GpuSwitch {
    /// Bit by target index. Independent of the live switching paths.
    pub writable: u8,
    pub igpu_lock: IgpuLock,
    /// Verified ACPI capability retained while the soft lock masks live paths.
    pub soft_hot: bool,
    // Bit (3 * running + target). Diagonal and unknown bits are invalid.
    pub paths: u16,
    pub epoch: u64,
    pub status: GpuStatus,
}
impl GpuSwitch {
    pub const COLD_HD: u8 = 0b110;
    pub fn simulated(profile: usize) -> Self {
        Self {
            writable: if profile == 2 { 0 } else { 7 },
            ..Self::default()
        }
    }
    pub fn permits(self, target: usize) -> bool {
        self.status.confirmed()
            && self.status != GpuStatus::RunningOnly
            && target < 3
            && (target != 0 || !matches!(self.igpu_lock, IgpuLock::Hard | IgpuLock::SoftLocked))
            && self.writable & !7 == 0
            && self.writable & (1 << target) != 0
    }
    pub fn soft(unlocked: bool, hot: bool) -> Self {
        Self {
            writable: if unlocked { 7 } else { Self::COLD_HD },
            paths: if unlocked && hot { Self::HYBRID } else { 0 },
            igpu_lock: if unlocked {
                IgpuLock::SoftUnlocked
            } else {
                IgpuLock::SoftLocked
            },
            soft_hot: hot,
            ..Self::default()
        }
    }
    pub fn grants(self) -> Self {
        Self {
            epoch: 0,
            status: if matches!(self.status, GpuStatus::RunningOnly | GpuStatus::PanelOnly) {
                self.status
            } else {
                GpuStatus::Ready
            },
            ..self
        }
    }
    pub fn revoke(&mut self) {
        *self = Self {
            epoch: self.epoch,
            status: self.status,
            ..Self::default()
        };
    }
    fn valid_grant(self) -> bool {
        match self.igpu_lock {
            IgpuLock::None => {
                !self.soft_hot
                    && matches!((self.writable, self.paths), (0, 0) | (7, 0 | Self::HYBRID))
            }
            IgpuLock::Hard => !self.soft_hot && self.writable == Self::COLD_HD && self.paths == 0,
            lock => self.grants() == Self::soft(lock == IgpuLock::SoftUnlocked, self.soft_hot),
        }
    }
    pub fn candidate_valid(self, selected: usize, running: usize) -> bool {
        selected < 3
            && (self.status != GpuStatus::PanelOnly
                || (selected == 0 && running == 0 && self.writable == 0))
            && (self.status != GpuStatus::RunningOnly
                || (self.writable == 0 && selected == running))
            && running < 3
            && self.valid_grant()
            && (self.writable == 0
                || (self.status.confirmed()
                    && (self.igpu_lock != IgpuLock::Hard || (selected != 0 && running != 0))))
    }
    /// Keep the protocol indices when the firmware exposes only two targets.
    pub fn visible_targets(self) -> std::ops::Range<usize> {
        usize::from(self.igpu_lock == IgpuLock::Hard)..3
    }
    pub fn candidate_target(self, target: usize) -> bool {
        self.valid_grant() && self.permits(target)
    }
    pub fn candidate_label(self) -> &'static str {
        if !self.candidate_target(1) {
            "显卡只读"
        } else if self.paths == Self::HYBRID {
            "混合与核显可热切，独显直连需手动重启"
        } else {
            "显卡切换需手动重启"
        }
    }
    pub const HYBRID: u16 = (1 << 1) | (1 << 3);
    pub const ALL: u16 = Self::HYBRID | (1 << 2) | (1 << 5) | (1 << 6) | (1 << 7);
    pub fn hot(self, running: usize, target: usize) -> bool {
        running < 3 && target < 3 && self.paths & (1 << (3 * running + target)) != 0
    }
    pub fn valid(self, integrated: bool) -> bool {
        (!matches!(self.status, GpuStatus::RunningOnly | GpuStatus::PanelOnly)
            || (self.writable == 0
                && self.paths == 0
                && self.igpu_lock == IgpuLock::None
                && !self.soft_hot))
            && self.writable & !7 == 0
            && ((self.igpu_lock == IgpuLock::None && !self.soft_hot) || self.valid_grant())
            && self.paths & !Self::ALL == 0
            && (!integrated || self == Self::default())
    }
}

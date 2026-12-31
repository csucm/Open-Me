use crate::Command;
#[derive(Debug, PartialEq, Eq, Clone, Copy, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
#[repr(u8)]
pub enum Outcome {
    Applied = 1,
    ReadbackConfirmed,
    CommandSent,
    Rejected,
    Busy,
    Unknown,
    Detached,
    TrialStarted,
    ConfigurationSaved,
    ConfigurationSaveFailed,
}
impl From<Outcome> for u8 {
    fn from(v: Outcome) -> Self {
        v as u8
    }
}
impl TryFrom<u8> for Outcome {
    type Error = &'static str;
    fn try_from(v: u8) -> Result<Self, Self::Error> {
        use Outcome::*;
        Ok(match v {
            1 => Applied,
            2 => ReadbackConfirmed,
            3 => CommandSent,
            4 => Rejected,
            5 => Busy,
            6 => Unknown,
            7 => Detached,
            8 => TrialStarted,
            9 => ConfigurationSaved,
            10 => ConfigurationSaveFailed,
            _ => return Err("unknown outcome"),
        })
    }
}
impl Outcome {
    pub fn accepted(self) -> bool {
        matches!(
            self,
            Self::Applied | Self::ReadbackConfirmed | Self::TrialStarted | Self::ConfigurationSaved
        )
    }
    pub(crate) fn allowed(self, c: &Command) -> bool {
        use Outcome::*;
        match self {
            Detached => false,
            TrialStarted => matches!(c, Command::BeginRefresh { .. }),
            ConfigurationSaveFailed
                if matches!(
                    c,
                    Command::Mode(_)
                        | Command::ApplyTuning(_)
                        | Command::LowRefresh(_)
                        | Command::SelectIcc(_)
                        | Command::CustomRgb(_)
                        | Command::Color(_)
                        | Command::Swatch(_)
                        | Command::Lighting(_)
                ) || c.icc_write()
                    || c.display_edit() =>
            {
                true
            }
            ConfigurationSaved | ConfigurationSaveFailed => matches!(
                c,
                Command::Plugin(_)
                    | Command::Preference(_)
                    | Command::SetIgpuUnlock(_)
                    | Command::Layout(_)
                    | Command::SaveMini { .. }
                    | Command::Manage { .. }
                    | Command::Rename(_)
                    | Command::Toggle(0..=7)
            ),
            Applied | CommandSent | ReadbackConfirmed => {
                !matches!(
                    c,
                    Command::Plugin(_)
                        | Command::Preference(_)
                        | Command::SetIgpuUnlock(_)
                        | Command::BeginRefresh { .. }
                        | Command::SaveMini { .. }
                ) && (!c.finish_trial() || self == ReadbackConfirmed)
            }
            _ => true,
        }
    }
}
use serde::{Deserialize, Serialize};
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Persistence {
    pub state: u8,
    pub target: Option<u8>,
    pub write_attempted: Option<bool>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct ResultFacts {
    pub settlement: u8,
    pub device: u8,
    pub persistence: Persistence,
    pub readback_observed: Option<u8>,
    pub gpu_readback: Option<u8>,
    pub error: Option<String>,
    pub warning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tuning: Option<CpuFansFacts>,
}
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct CpuFansFacts {
    pub gpu_power: crate::GpuPower,
    pub clocks: ClockResult,
    pub failed_stage: Option<TuningStage>,
    pub baseline_id: u64,
    pub attempted: bool,
    pub thermal: u8,
    pub fans: u8,
    pub recovery: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prior_clocks_restored: Option<bool>,
}
#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
pub enum TuningStage {
    Seed,
    Mode,
    Fans,
    Cpu,
    Thermal,
    Ramp,
    Gpu,
    Trigger,
    Verify,
}
/// EC confirmation and the subsequent driver operation settle independently.
#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
pub enum ClockResult {
    Idle,
    Confirmed,
    Restored,
    Unconfirmed,
}
impl ClockResult {
    pub fn incomplete(self) -> bool {
        matches!(self, Self::Restored | Self::Unconfirmed)
    }
    pub fn project(self, snapshot: &mut crate::Snapshot) {
        if self.incomplete() {
            snapshot.custom.applied = None;
            snapshot.prefs.tuning.values[6..8].fill(0);
        }
    }
}
impl CpuFansFacts {
    pub fn requested(cmd: &Command) -> Option<Self> {
        let Command::ApplyCpuFans {
            baseline_id,
            thermal,
            fans,
            gpu_power,
            ..
        } = cmd
        else {
            return None;
        };
        Some(Self {
            baseline_id: *baseline_id,
            gpu_power: *gpu_power,
            clocks: ClockResult::Idle,
            failed_stage: None,
            attempted: false,
            recovery: 0,
            prior_clocks_restored: None,
            thermal: match thermal {
                crate::CpuThermal::Keep => 0,
                crate::CpuThermal::Target(_) => 1,
                crate::CpuThermal::Factory => 2,
            },
            fans: u8::from(matches!(fans, crate::CpuFans::Curve(_))),
        })
    }
}
pub fn bounded_text(s: &str) -> String {
    let mut n = 0;
    let out: String = s
        .chars()
        .map(|c| if c == '\0' { '\u{fffd}' } else { c })
        .take_while(|c| {
            n += c.len_utf16();
            n <= 1024
        })
        .collect();
    if out.trim().is_empty() {
        "未提供详细信息".into()
    } else {
        out
    }
}
impl ResultFacts {
    pub fn consistent(&self, outcome: Outcome) -> bool {
        use Outcome::*;
        // Completed legacy operations may report Unknown despite a more precise device axis.
        if self.tuning.is_none() && self.settlement == 1 && outcome == Unknown {
            return true;
        }
        outcome
            == match self.settlement {
                2..=6 => Busy,
                7 => Unknown,
                8 | 9 => Rejected,
                1 => match self.device {
                    2 => Applied,
                    3 => CommandSent,
                    4 if self.persistence.state == 4 && self.persistence.target == Some(3) => {
                        Unknown
                    }
                    4 => ReadbackConfirmed,
                    5 => Rejected,
                    6 => Unknown,
                    _ => return false,
                },
                _ => return false,
            }
    }
    pub fn message(&self) -> Option<&str> {
        self.error.as_deref().or(self.warning.as_deref())
    }
    // Mirrors generated-visual-boundary1 panel_models.rs, including request-dependent restrictions.
    pub fn valid(&self, cmd: &Command) -> bool {
        let p = &self.persistence;
        let d = self.device;
        let g = self.gpu_readback;
        let r = self.readback_observed;
        if !matches!(d, 1..=6)
            || !matches!(
                (p.state, p.target, p.write_attempted),
                (1 | 2 | 5, None, None) | (3, Some(1..=3), None) | (4, Some(1..=3), Some(_))
            )
        {
            return false;
        }
        let axes = match self.settlement {
            1 => d >= 2 && p.state < 5,
            2..=4 | 8 | 9 => d == 1 && p.state == 2,
            5..=7 => d == 6 && p.state == 5,
            _ => false,
        };
        if !axes
            || (r.is_some() && d != 3)
            || g.is_some_and(|v| {
                !(1..=2).contains(&v) || self.settlement != 1 || !matches!(d, 4 | 6)
            })
        {
            return false;
        }
        if [&self.error, &self.warning].into_iter().flatten().any(|s| {
            s.trim().is_empty()
                || s.contains('\0')
                || !(1..=1024).contains(&s.encode_utf16().count())
        }) {
            return false;
        }
        if !matches!(cmd, Command::ApplyCpuFans { .. }) && self.tuning.is_some() {
            return false;
        }
        match cmd {
            Command::ApplyCpuFans { offsets, .. } => {
                if r.is_some() || g.is_some() || p.target.is_some() {
                    return false;
                }
                if self.settlement == 2 {
                    return self.tuning.is_none() && d == 1 && p.state == 2;
                }
                let Some(mut expected) = CpuFansFacts::requested(cmd) else {
                    return false;
                };
                let Some(actual) = &self.tuning else {
                    return false;
                };
                if d == 4 && offsets.is_some() {
                    if actual.clocks == ClockResult::Idle {
                        return false;
                    }
                    expected.clocks = actual.clocks;
                }
                expected.attempted = matches!(d, 4 | 6);
                if d == 5 {
                    if actual.recovery > 2
                        || (actual.prior_clocks_restored == Some(false)
                            && (actual.recovery != 0
                                || self.error.as_deref() != Some("频偏恢复未确认")))
                    {
                        return false;
                    }
                    expected.recovery = actual.recovery;
                    expected.prior_clocks_restored = actual.prior_clocks_restored;
                }
                if d == 6 && matches!(actual.recovery, 1 | 2) {
                    if actual.failed_stage.is_none()
                        || (actual.failed_stage == Some(TuningStage::Gpu)
                            && actual.gpu_power == crate::GpuPower::Keep)
                    {
                        return false;
                    }
                    expected.failed_stage = actual.failed_stage;
                    expected.recovery = actual.recovery;
                }
                self.settlement == 1
                    && p.state == 1
                    && matches!(d, 4..=6)
                    && (d != 6 || expected.recovery != 0)
                    && *actual == expected
            }
            Command::Battery(_) => {
                r.is_none() && g.is_none() && d != 2 && matches!(p.target, None | Some(1))
            }
            Command::ReadGpu => {
                if cfg!(feature = "candidate") {
                    return r.is_none()
                        && p.target.is_none()
                        && matches!(
                            (self.settlement, d, g, p.state),
                            (1, 4, Some(1), 1) | (1, 6, None, 1) | (2..=4 | 8 | 9, 1, None, 2)
                        );
                }
                r.is_none()
                    && matches!(d, 1 | 4 | 6)
                    && matches!(g, None | Some(1))
                    && matches!(p.target, None | Some(2 | 3))
            }
            Command::Gpu { .. } => r.is_none() && matches!(p.target, None | Some(2 | 3)),
            Command::White(_) => g.is_none() && d != 2 && p.target.is_none(),
            _ => false,
        }
    }
}

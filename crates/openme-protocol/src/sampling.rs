//! Isolated sampling control. No sample values or business writes cross this channel.
use super::*;
use openme_model::mini::{LayoutIssue, MiniCard, MiniLayoutV1, MiniProjection, MiniSource};

// Only the isolated host selects these cases. Sleep is an initial state, not a fault.
pub const BATTERY_TAG: &str = "p3-ui-r11-battery";
pub const SHARED_TAG: &str = "p3-ui-r11-shared";
pub const RESOURCES_TAG: &str = "p3-ui-r11-resources";
pub const LATE_TAG: &str = "p3-ui-r11-late";
pub const DISCONNECT_TAG: &str = "p3-ui-r11-disconnect";
pub const HOT_TAG: &str = "p3-ui-r11-hot";
pub const ALL_HOT_TAG: &str = "p3-ui-r11-all-hot";
pub const SLEEP_TAG: &str = "p3-ui-r11-sleep";

#[derive(Clone, Copy, Debug)]
pub enum LayoutExample {
    Default,
    Compact,
    Empty,
    Invalid,
}
impl LayoutExample {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Default => "p3-ui-r11",
            Self::Compact => "p3-ui-r11-compact",
            Self::Empty => "p3-ui-r11-empty",
            Self::Invalid => "p3-ui-r11-invalid",
        }
    }
    pub fn bytes(self) -> Option<&'static [u8]> {
        Some(match self {
            Self::Default=>return None,
            Self::Compact=>br#"{"Version":1,"Top":["battery","performance","brightness"],"Quick":["touchpad",null,"fn","osd",null,"screen"]}"#,
            Self::Empty=>br#"{"Version":1,"Top":[],"Quick":[null,null,null,null,null,null]}"#,
            Self::Invalid=>br#"{"Version":2,"Top":[],"Quick":[null,null,null,null,null,null]}"#
        })
    }
}
pub fn project_layout(bytes: Option<&[u8]>) -> MiniProjection {
    let Some(bytes) = bytes else {
        return MiniProjection::default();
    };
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Header {
        version: u64,
    }
    let fallback = |reason, source_version| MiniProjection {
        effective: MiniLayoutV1::default(),
        source: MiniSource::Fallback {
            reason,
            source_version,
        },
    };
    if bytes.len() > 8192 {
        return fallback(LayoutIssue::TooLarge, None);
    }
    let Ok(header) = serde_json::from_slice::<Header>(bytes) else {
        return fallback(LayoutIssue::Malformed, None);
    };
    if header.version != 1 {
        return fallback(LayoutIssue::UnsupportedVersion, Some(header.version));
    }
    match serde_json::from_slice::<MiniLayoutV1>(bytes) {
        Ok(effective) if effective.valid() => MiniProjection {
            effective,
            source: MiniSource::Saved,
        },
        Ok(_) => fallback(LayoutIssue::InvalidItems, Some(1)),
        Err(_) => fallback(LayoutIssue::Malformed, Some(1)),
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct SamplingPlan {
    pub id: u64,
    pub previous: Option<u64>,
    pub target: Target,
    pub profile: usize,
    pub revision: Revision,
    pub fields: Demand,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct PlanAck {
    pub id: u64,
    pub fields: Demand,
    pub allow_gpu: bool,
    pub sample_gpu: bool,
}
impl Snapshot {
    pub fn discrete_telemetry(&self) -> bool {
        (self.switching.status.confirmed() && self.tuning_access().discrete)
            || (cfg!(feature = "candidate")
                && self.switching.status == GpuStatus::PanelOnly
                && self.hardware == HardwareControl::Active
                && !self.declarative
                && self.profile != 2)
    }
    pub fn tray_cpu_available(&self) -> bool {
        self.options.resident.live
            && !self.released()
            && (self.panel_route.is_some_and(|r| r.wmi())
                || (!self.declarative && self.hardware == HardwareControl::Active))
    }
    pub fn permission(&self, target: Target, fields: Demand, id: u64) -> PlanAck {
        if let Some(route) = self.panel_route {
            let telemetry = route.integrated() || self.panel_read.integrated();
            let mut possible = match target {
                Target::Full => {
                    Demand::CPU_TEMP
                        | Demand::CPU_METRICS
                        | Demand::BATTERY
                        | if telemetry { Demand::GPU_FIELDS } else { 0 }
                }
                Target::Mini if self.mini.effective.top.contains(&MiniCard::Performance) => {
                    Demand::CPU_TEMP
                }
                _ => 0,
            };
            if (route.rpm() || self.panel_read.sensors()) && possible != 0 {
                possible |= Demand::CPU_FAN;
                if target == Target::Full {
                    possible |= Demand::SECOND_FAN;
                }
            }
            return PlanAck {
                id,
                fields: Demand(fields.0 & possible),
                allow_gpu: telemetry,
                sample_gpu: false,
            };
        }
        if !self.switching.status.confirmed() {
            // EC tachometers are independent of MUX authority. Panel evidence
            // grants metrics only, never factory probes or tuning access.
            let native = cfg!(feature = "candidate")
                && !self.declarative
                && self.hardware == HardwareControl::Active
                && self.profile != 2
                && matches!(
                    self.switching.status,
                    GpuStatus::Unconfirmed | GpuStatus::PanelOnly | GpuStatus::BalanceFailed
                );
            let panel = native && self.switching.status == GpuStatus::PanelOnly;
            let possible = match target {
                _ if !native => 0,
                Target::Full => {
                    Demand::CPU_MINI
                        | Demand::CPU_METRICS
                        | Demand::BATTERY
                        | Demand::SECOND_FAN
                        | if self.mode < 3 && !self.mode_pending {
                            Demand::CPU_PL1
                        } else {
                            0
                        }
                        | if panel { Demand::GPU_FIELDS } else { 0 }
                }
                Target::Mini => {
                    let top = &self.mini.effective.top;
                    let mut bits = 0;
                    if top.contains(&MiniCard::Performance) {
                        bits |= Demand::CPU_MINI;
                    }
                    if top.contains(&MiniCard::Gpu) {
                        bits |= Demand::SECOND_FAN;
                        if panel {
                            bits |= Demand::GPU_TEMP;
                        }
                    }
                    bits
                }
            };
            let granted = Demand(fields.0 & possible).for_fans(self.fans);
            let metrics = panel && granted.has(Demand::GPU_FIELDS);
            return PlanAck {
                id,
                fields: granted,
                allow_gpu: metrics,
                sample_gpu: metrics,
            };
        }
        let integrated = self.profile == 2;
        let discrete = self.tuning_access().discrete;
        let allow_gpu = integrated || discrete;
        let possible = match target {
            Target::Mini => {
                let top = &self.mini.effective.top;
                let mut bits = 0;
                if top.contains(&MiniCard::Performance) {
                    bits |= Demand::CPU_MINI;
                }
                if top.contains(&MiniCard::Gpu) {
                    if discrete
                        && (self.gpu == self.prefs.running_gpu
                            || (cfg!(feature = "candidate")
                                && !self.declarative
                                && !self.released()))
                    {
                        bits |= Demand::mini_gpu(self.fans);
                    } else if cfg!(feature = "candidate")
                        && !self.declarative
                        && !integrated
                        && !self.released()
                    {
                        bits |= Demand::SECOND_FAN;
                    }
                }
                bits
            }
            Target::Full if allow_gpu => Demand::ALL,
            Target::Full => Demand::ALL & !Demand::GPU_FIELDS,
        };
        let possible = if self.mode < 3 && !self.mode_pending {
            possible
        } else {
            possible & !(Demand::FACTORY | Demand::CPU_PL1)
        };
        // CPU_PL1 is exclusively the fallback when no MUX evidence is available.
        let granted = Demand(fields.0 & possible & !Demand::CPU_PL1).for_fans(self.fans);
        PlanAck {
            id,
            fields: granted,
            allow_gpu,
            // A visible factory slot may request capabilities, never unrelated metrics.
            sample_gpu: discrete && granted.has(Demand::GPU_FIELDS | Demand::FACTORY),
        }
    }
}

// No board polling API in the front end. Each sample travels with one new grant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardValues {
    pub integrated_ready: bool,
    pub cpu_temp: Option<u16>,
    pub rpm: [Option<u16>; 2],
    pub pl1: Option<u16>,
    pub battery: Option<u16>,
    pub plugged: Option<bool>,
}
impl BoardValues {
    fn masked(mut self, f: Demand) -> Self {
        if !f.has(Demand::CPU_TEMP) {
            self.cpu_temp = None
        }
        if !f.has(Demand::CPU_FAN) {
            self.rpm[0] = None
        }
        if !f.has(Demand::SECOND_FAN) {
            self.rpm[1] = None
        }
        if !f.has(Demand::FACTORY | Demand::CPU_PL1) {
            self.pl1 = None
        }
        if !f.has(Demand::BATTERY) {
            self.battery = None;
            self.plugged = None
        }
        self.cpu_temp = self.cpu_temp.filter(|n| (1..=254).contains(n));
        self.battery = self.battery.filter(|n| *n <= 100);
        self.rpm = self.rpm.map(|v| v.filter(|n| *n < u16::MAX));
        self.pl1 = self.pl1.filter(|n| *n > 0);
        self
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardFrame {
    pub ack: PlanAck,
    pub epoch: u64,
    pub mode: usize,
    pub running: usize,
    pub values: BoardValues,
}
impl BoardFrame {
    pub fn project(s: &Snapshot, ack: PlanAck, values: BoardValues) -> Self {
        let mut values = values;
        values.integrated_ready &= s.panel_read.integrated()
            && ack.allow_gpu
            && !ack.sample_gpu
            && ack.fields.has(Demand::GPU_FIELDS);
        Self {
            ack,
            epoch: s.switching.epoch,
            mode: s.mode,
            running: s.prefs.running_gpu,
            values: values.masked(ack.fields),
        }
    }
    pub fn validate(&self, s: &Snapshot, p: SamplingPlan) -> Checked<()> {
        let a = s.permission(p.target, p.fields, p.id);
        if p.id == 0
            || p.fields.0 == 0
            || p.profile != s.profile
            || p.revision != s.revision
            || a.fields != p.fields
            || *self != Self::project(s, a, self.values)
        {
            return Err("stale or overbroad board frame");
        }
        Ok(())
    }
}

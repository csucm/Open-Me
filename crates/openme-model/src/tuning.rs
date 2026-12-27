//! The selected profile carries only the verified inputs needed for deterministic restore.
use super::{Range, Tuning, LIMITS};
use serde::{Deserialize, Serialize};

/// A required capability in each live snapshot. Never inferred from GPU status.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum FanTopology {
    Single,
    #[default]
    Dual,
    Unknown,
}
impl FanTopology {
    pub fn count(self) -> usize {
        match self {
            Self::Unknown => 0,
            Self::Single => 1,
            Self::Dual => 2,
        }
    }
    pub fn label(self, integrated: bool, index: usize) -> &'static str {
        match self {
            Self::Unknown => "风扇待确认",
            Self::Single => "系统风扇",
            Self::Dual if integrated => ["风扇 1", "风扇 2"][index],
            Self::Dual => ["CPU 风扇", "GPU 风扇"][index],
        }
    }
}

#[derive(Clone, Copy)]
pub struct TuningAccess {
    pub discrete: bool,
    pub fans: FanTopology,
}
impl TuningAccess {
    pub fn new(integrated: bool, running_gpu: usize, fans: FanTopology) -> Self {
        Self {
            discrete: !integrated && running_gpu != 0,
            fans,
        }
    }

    pub fn allows(self, item: &TuneItem) -> bool {
        self.discrete || !item.needs_discrete()
    }

    /// New rows have no previous GPU settings. Never seed them from an
    /// applied profile when the editor cannot access the GPU.
    pub fn creation_seed(mut previous: Tuning) -> Tuning {
        let stock = Tuning::preset(2);
        previous.values[4..8].copy_from_slice(&stock.values[4..8]);
        previous.turbo = true;
        previous.boost = false;
        previous
    }

    /// Preserve the destination's inaccessible fields. Saved and applied
    /// settings are independent, and can legitimately have different values.
    pub fn merge(self, mut proposed: Tuning, destination: Tuning) -> Tuning {
        if !self.discrete {
            proposed.values[4..8].copy_from_slice(&destination.values[4..8]);
            proposed.turbo = destination.turbo;
            proposed.boost = destination.boost;
        }
        if self.fans == FanTopology::Unknown {
            proposed.fans = destination.fans;
            proposed.custom_fans = destination.custom_fans;
        } else if self.fans == FanTopology::Single {
            proposed.fans[1] = destination.fans[1];
        }
        proposed
    }
}

const TURBO: [u8; 3] = [70, 95, 135];
// Same order of clamping as TuningSnapshot::ceiling_range. Admission
// rejects illegal configurations instead of silently repairing a peer frame.
fn ceiling_spec(turbo: [u8; 3], i: usize) -> (Range, i32) {
    let [a, b, c] = turbo.map(i32::from);
    let (min, default, max) = match i {
        0 => (a, a + 25, a + 50),
        1 => (b, b + 25, b + 50),
        _ => ((c + 20).max(b + 20), c + 50, c + 80),
    };
    let max = max.min(LIMITS[i].1);
    let min = min.min(max);
    (Range(min, max, 1), default.clamp(min, max))
}

mod catalogue;
const FACTORY: [(&str, &str, usize); 4] = [
    ("preset_silent_beast", "静音狂暴", 3),
    ("preset_balance", "均衡电竞", 1),
    ("preset_quiet", "极致静音", 0),
    ("preset_extreme", "极限狂暴", 2),
];
pub fn tuning_name(name: &str) -> bool {
    name == name.trim()
        && (1..=12).contains(&name.encode_utf16().count())
        && !name.chars().any(char::is_control)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TuneItem {
    pub id: String,
    pub name: String,
    pub builtin: bool,
}
impl TuneItem {
    pub fn needs_discrete(&self) -> bool {
        self.builtin && self.id != "preset_quiet"
    }
    pub fn factory(&self) -> Option<Tuning> {
        FACTORY
            .iter()
            .find(|x| x.0 == self.id)
            .map(|x| Tuning::preset(x.2))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TuneBook {
    pub items: Vec<TuneItem>,
    pub active: String,
    pub saved: Tuning,
    pub ceilings: [i32; 3],
    pub turbo: Option<[u8; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    factory: Option<catalogue::Factory>,
    #[serde(skip)]
    projected: bool,
    serial: u32,
}
impl Default for TuneBook {
    fn default() -> Self {
        Self {
            items: FACTORY
                .into_iter()
                .map(|(id, name, _)| TuneItem {
                    id: id.into(),
                    name: name.into(),
                    builtin: true,
                })
                .collect(),
            active: "preset_balance".into(),
            saved: Tuning::default(),
            ceilings: std::array::from_fn(|i| ceiling_spec(TURBO, i).1),
            turbo: Some(TURBO),
            factory: None,
            projected: false,
            serial: 0,
        }
    }
}
impl TuneBook {
    pub fn for_profile(profile: usize) -> Self {
        let mut book = Self::default();
        book.capability(profile);
        book
    }
    pub fn capability(&mut self, profile: usize) {
        self.factory = None;
        self.turbo = (profile != 2).then_some(TURBO);
    }
    pub fn current(&self) -> &TuneItem {
        self.items
            .iter()
            .find(|p| p.id == self.active)
            .expect("validated tuning ID")
    }
    /// Independent of the selected row and of any edits to the built-in extreme preset.
    pub fn extreme_default(&self) -> Option<Tuning> {
        self.turbo?;
        self.factory_preset(2)
    }
    pub fn can_create(&self) -> bool {
        self.turbo.is_some()
            && self.items.iter().filter(|p| !p.builtin).count() < 8
            && self.serial < u32::MAX
    }
    pub fn name_available(&self, name: &str, new: bool) -> bool {
        !self
            .items
            .iter()
            .any(|p| p.name == name && (new || p.id != self.active))
            && !FACTORY.iter().any(|p| {
                p.1 == name
                    && (new || p.0 != self.active)
                    && self.items.iter().any(|item| item.id == p.0)
            })
    }
    pub fn restore(&mut self) -> bool {
        let Some(&(_, name, index)) = FACTORY.iter().find(|p| p.0 == self.active) else {
            return false;
        };
        let Some(t) = self.factory_preset(index) else {
            return false;
        };
        let conflict = self
            .items
            .iter()
            .any(|p| p.name == name && p.id != self.active);
        let Some(item) = self.items.iter_mut().find(|p| p.id == self.active) else {
            return false;
        };
        if !conflict {
            item.name = name.into();
        };
        self.saved = t;
        true
    }
    /// Restore local ceilings only against a matching device reference.
    pub fn project_turbo(&mut self, turbo: Option<[u8; 3]>, saved: Option<&Self>) {
        self.factory = None;
        self.turbo = turbo;
        self.ceilings = match turbo {
            Some(t) => saved
                .filter(|b| b.turbo == Some(t) && b.valid_projection())
                .map_or_else(
                    || std::array::from_fn(|i| ceiling_spec(t, i).1),
                    |b| b.ceilings,
                ),
            None => std::array::from_fn(|i| ceiling_spec(TURBO, i).1),
        };
    }
    pub fn ceiling_default(&self, i: usize) -> Option<i32> {
        let turbo = self.turbo?;
        (i < 3).then(|| ceiling_spec(turbo, i).1)
    }
    pub fn ceiling_range(&self, i: usize) -> Option<Range> {
        let turbo = self.turbo?;
        (i < 3).then(|| ceiling_spec(turbo, i).0)
    }
    pub fn effective([first, second, peak]: [i32; 3]) -> [i32; 3] {
        let short = second.min(peak - 20);
        [first.min(short), short, peak]
    }
    pub fn power_range(&self, i: usize) -> Option<Range> {
        self.turbo?;
        Some(Range(
            LIMITS.get(i)?.0,
            *Self::effective(self.ceilings).get(i)?,
            1,
        ))
    }
    pub fn valid(&self) -> bool {
        !self.projected && self.valid_projection()
    }
    pub fn has_defaults(&self) -> bool {
        FACTORY
            .iter()
            .all(|f| self.items.iter().any(|p| p.id == f.0))
    }
    // The always-present selection contains only the selected item. A page
    // response must additionally pass valid(), including a genuinely loaded empty directory.
    pub fn selection(&self) -> Self {
        Self {
            items: self
                .items
                .iter()
                .filter(|p| p.id == self.active)
                .cloned()
                .collect(),
            active: self.active.clone(),
            saved: self.saved,
            ceilings: self.ceilings,
            turbo: self.turbo,
            factory: self.factory,
            projected: true,
            serial: self.serial,
        }
    }
    pub fn valid_projection(&self) -> bool {
        self.factory.is_none_or(|f| f.valid(self.turbo))
            && self.items.len() <= 12
            && self.saved.valid()
            && (if self.items.is_empty() {
                self.active.is_empty()
            } else {
                self.items.iter().any(|item| item.id == self.active)
            })
            && self.items.iter().filter(|p| !p.builtin).count() <= 8
            && self.items.iter().enumerate().all(|(i, item)| {
                let user = item
                    .id
                    .strip_prefix("user_")
                    .and_then(|n| n.parse::<u32>().ok());
                tuning_name(&item.name)
                    && (!item.builtin
                        || !FACTORY.iter().any(|p| p.1 == item.name && p.0 != item.id))
                    && !self.items[..i]
                        .iter()
                        .any(|other| other.id == item.id || other.name == item.name)
                    && if item.builtin {
                        item.factory().is_some()
                    } else {
                        user.is_some_and(|n| {
                            n > 0 && n <= self.serial && item.id == format!("user_{n}")
                        })
                    }
            })
            && self.turbo.is_none_or(|t| {
                t == TURBO
                    || (cfg!(feature = "board-limits")
                        && t[0] >= 15
                        && t[0] <= t[1]
                        && t[1] <= 235
                        && t[1] <= t[2])
            })
            && self
                .ceilings
                .iter()
                .enumerate()
                .all(|(i, &v)| ceiling_spec(self.turbo.unwrap_or(TURBO), i).0.valid(v))
    }
    pub fn fits(&self, t: &Tuning) -> bool {
        self.turbo.is_some()
            && t.valid()
            && Self::effective(self.ceilings)
                .iter()
                .enumerate()
                .all(|(i, &cap)| t.values[i] <= cap)
    }
    pub fn create(&mut self, name: &str, t: Tuning) -> bool {
        if !self.can_create()
            || !self.fits(&t)
            || !tuning_name(name)
            || !self.name_available(name, true)
        {
            return false;
        }
        self.serial += 1;
        self.active = format!("user_{}", self.serial);
        self.items.push(TuneItem {
            id: self.active.clone(),
            name: name.into(),
            builtin: false,
        });
        self.saved = t;
        true
    }
}

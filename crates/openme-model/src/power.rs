//! Power readback. Scheme identities are independent of menu order.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Scheme {
    Balanced,
    Performance,
    Travel,
    Limited,
    Partial,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct PowerPlan {
    pub id: String,
    pub name: String,
}
impl PowerPlan {
    pub fn valid(&self) -> bool {
        !self.id.is_empty()
            && self.id.len() <= 64
            && self
                .id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
            && !self.name.trim().is_empty()
            && self.name.chars().count() <= 160
            && !self.name.chars().any(char::is_control)
    }
}
impl Scheme {
    pub fn id(self) -> &'static str {
        match self {
            Self::Balanced => "balanced",
            Self::Performance => "performance",
            Self::Travel => "travel",
            Self::Limited => "limited",
            Self::Partial => "partial",
        }
    }
    pub fn plan(self) -> PowerPlan {
        PowerPlan {
            id: self.id().into(),
            name: self.name().into(),
        }
    }

    pub const ALL: [Self; 5] = [
        Self::Balanced,
        Self::Performance,
        Self::Travel,
        Self::Limited,
        Self::Partial,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Balanced => "平衡",
            Self::Performance => "高性能",
            Self::Travel => "自建 · 出行",
            Self::Limited => "自建 · 无睡眠策略",
            Self::Partial => "自建 · 部分失败演示",
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PolicyKey {
    Usb,
    Recovery,
    Link,
    Office,
    Master,
    DisconnectNet,
    BlockAway,
    IgnoreSysreq,
    DisableWakeTimers,
    DeepSleep,
    #[serde(rename = "hibernate_30m")]
    Hibernate30m,
}
impl PolicyKey {
    pub const SUPPLY: [Self; 4] = [Self::Usb, Self::Recovery, Self::Link, Self::Office];
    pub const SLEEP: [Self; 6] = [
        Self::DisconnectNet,
        Self::BlockAway,
        Self::IgnoreSysreq,
        Self::DisableWakeTimers,
        Self::DeepSleep,
        Self::Hibernate30m,
    ];
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Policy {
    pub key: PolicyKey,
    pub supported: bool,
    pub enabled: Option<bool>,
}
impl Policy {
    pub fn supply(key: PolicyKey, profile: usize, on: bool) -> Self {
        // Fixture capabilities only. No inference about real integrated GPUs.
        let supported = match key {
            PolicyKey::Usb | PolicyKey::Office => profile != 2,
            PolicyKey::Recovery => profile == 0,
            PolicyKey::Link => true,
            _ => false,
        };
        Self {
            key,
            supported,
            enabled: supported.then_some(on),
        }
    }
    pub fn sleep(key: PolicyKey, ac: Option<u32>, dc: Option<u32>) -> Self {
        let dc_only = key == PolicyKey::Hibernate30m;
        let on = match key {
            PolicyKey::DeepSleep => 1,
            PolicyKey::Hibernate30m => 1800,
            _ => 0,
        };
        let supported = dc.is_some() && (dc_only || ac.is_some());
        let enabled = (supported && (dc_only || ac == dc)).then_some(dc == Some(on));
        Self {
            key,
            supported,
            enabled,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct PowerSnapshot {
    pub plans: Vec<PowerPlan>,
    pub active_plan: String,
    pub supply: [Policy; 4],
    pub sleep: [Policy; 6],
}
impl Default for PowerSnapshot {
    fn default() -> Self {
        Self {
            plans: Scheme::ALL.map(Scheme::plan).to_vec(),
            active_plan: Scheme::Balanced.id().into(),
            supply: PolicyKey::SUPPLY.map(|key| Policy::supply(key, 0, false)),
            sleep: PolicyKey::SLEEP.map(|key| Policy::sleep(key, None, None)),
        }
    }
}
impl PowerSnapshot {
    pub fn active_name(&self) -> &str {
        self.plans
            .iter()
            .find(|v| v.id == self.active_plan)
            .map_or("不可读取", |v| v.name.as_str())
    }
    pub fn system(plans: Vec<PowerPlan>, active_plan: String, link: bool) -> Self {
        Self {
            plans,
            active_plan,
            supply: PolicyKey::SUPPLY.map(|key| Policy {
                key,
                supported: key == PolicyKey::Link,
                enabled: (key == PolicyKey::Link).then_some(link),
            }),
            sleep: PolicyKey::SLEEP.map(|key| Policy::sleep(key, None, None)),
        }
    }

    pub fn valid(&self, profile: usize) -> bool {
        self.valid_system()
            && self
                .supply
                .iter()
                .all(|p| !p.supported || Policy::supply(p.key, profile, false).supported)
    }

    /// Hardware capability is independent of the simulated GPU profile.
    pub fn valid_system(&self) -> bool {
        self.plans.len() <= 64
            && (if self.plans.is_empty() {
                self.active_plan.is_empty()
            } else {
                self.plans.iter().any(|v| v.id == self.active_plan)
            })
            && self
                .plans
                .iter()
                .enumerate()
                .all(|(i, v)| v.valid() && !self.plans[..i].iter().any(|p| p.id == v.id))
            && self.supply.iter().zip(PolicyKey::SUPPLY).all(|(p, key)| {
                p.key == key
                    && p.supported == p.enabled.is_some()
                    && (key != PolicyKey::Link || p.supported)
            })
            && self.sleep.iter().zip(PolicyKey::SLEEP).all(|(p, key)| {
                p.key == key
                    && (p.supported || p.enabled.is_none())
                    && (key != PolicyKey::Hibernate30m || p.supported == p.enabled.is_some())
            })
    }
    pub fn counts(&self) -> (usize, usize) {
        (
            self.sleep
                .iter()
                .filter(|p| p.supported && p.enabled == Some(true))
                .count(),
            self.sleep.iter().filter(|p| p.supported).count(),
        )
    }
    pub fn master(&self) -> Policy {
        let (on, n) = self.counts();
        Policy {
            key: PolicyKey::Master,
            supported: n > 0,
            enabled: (n > 0).then_some(on == n),
        }
    }
    pub fn policy(&self, key: PolicyKey) -> Option<Policy> {
        if key == PolicyKey::Master {
            return Some(self.master());
        }
        self.supply
            .iter()
            .chain(&self.sleep)
            .find(|p| p.key == key)
            .copied()
    }
}

#[test]
fn candidate_policy_shape_is_independent_of_fixture_profile() {
    let mut p = PowerSnapshot::default();
    assert!(!p.valid(2) && p.valid_system());
    p.sleep[0] = Policy::sleep(PolicyKey::DisconnectNet, Some(1), Some(0));
    assert!(p.valid_system());
    let mut bad = p.clone();
    bad.sleep.swap(0, 1);
    assert!(!bad.valid_system());
    bad = p.clone();
    bad.supply[2].supported = false;
    bad.supply[2].enabled = None;
    assert!(!bad.valid_system());
    bad = p.clone();
    bad.supply[1].enabled = None;
    assert!(!bad.valid_system());
    p.sleep[5].supported = true;
    assert!(!p.valid_system());
}

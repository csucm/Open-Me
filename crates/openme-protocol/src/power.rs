//! Paired preview only. The UI receives just the current plan's policies.
use super::*;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all_fields = "PascalCase", deny_unknown_fields)]
pub enum PowerCommand {
    ReadPower,
    MockSingle(bool),
    SelectPowerPlan {
        scheme: String,
        expected: String,
    },
    SetPowerPolicy {
        key: PolicyKey,
        enabled: bool,
        expected: String,
    },
}
impl PowerCommand {
    pub fn allowed(&self, p: &PowerSnapshot) -> bool {
        match *self {
            Self::ReadPower | Self::MockSingle(_) => true,
            Self::SelectPowerPlan {
                ref scheme,
                ref expected,
            } => {
                p.plans.len() > 1
                    && &p.active_plan == expected
                    && p.plans.iter().any(|v| &v.id == scheme)
            }
            Self::SetPowerPolicy {
                key, ref expected, ..
            } => &p.active_plan == expected && p.policy(key).is_some_and(|v| v.supported),
        }
    }

    /// A successful write is a delta from the original support set, not
    /// merely a statement about the remaining readable settings.
    #[cfg(any(test, feature = "candidate"))]
    pub fn confirmed_delta(&self, before: &PowerSnapshot, after: &PowerSnapshot) -> bool {
        if !self.allowed(before) || !after.valid_system() || !self.confirmed(after) {
            return false;
        }
        match *self {
            Self::ReadPower => before.supply[2..] == after.supply[2..],
            Self::SelectPowerPlan { .. } => before.supply == after.supply,
            Self::MockSingle(_) => false,
            Self::SetPowerPolicy { key, enabled, .. } => {
                let mut expected = before.clone();
                if matches!(
                    key,
                    PolicyKey::Usb | PolicyKey::Recovery | PolicyKey::Link | PolicyKey::Office
                ) {
                    let Some(row) = expected.supply.iter_mut().find(|v| v.key == key) else {
                        return false;
                    };
                    if matches!(key, PolicyKey::Usb | PolicyKey::Recovery)
                        && row.enabled != Some(!enabled)
                    {
                        return false;
                    }
                    row.enabled = Some(enabled);
                } else if key == PolicyKey::Master || PolicyKey::SLEEP.contains(&key) {
                    for item in &mut expected.sleep {
                        if item.supported && (key == PolicyKey::Master || key == item.key) {
                            item.enabled = Some(enabled);
                        }
                    }
                } else {
                    return false;
                }
                *after == expected
            }
        }
    }

    pub fn confirmed(&self, p: &PowerSnapshot) -> bool {
        match *self {
            Self::ReadPower => true,
            Self::MockSingle(single) => (p.plans.len() == 1) == single,
            Self::SelectPowerPlan { ref scheme, .. } => &p.active_plan == scheme,
            Self::SetPowerPolicy {
                key,
                enabled,
                ref expected,
            } => {
                &p.active_plan == expected
                    && if key == PolicyKey::Master {
                        p.master().supported
                            && p.sleep
                                .iter()
                                .filter(|v| v.supported)
                                .all(|v| v.enabled == Some(enabled))
                    } else {
                        p.policy(key)
                            .is_some_and(|v| v.supported && v.enabled == Some(enabled))
                    }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openme_model::power::{PolicyKey, PowerSnapshot};

    fn command(key: PolicyKey, enabled: bool) -> PowerCommand {
        PowerCommand::SetPowerPolicy {
            key,
            enabled,
            expected: "balanced".into(),
        }
    }

    #[test]
    fn q68_supply_policy_delta_only_changes_requested_usb_or_recovery_bit() {
        let before = PowerSnapshot::default();
        for key in [PolicyKey::Usb, PolicyKey::Recovery] {
            let op = command(key, true);
            let mut after = before.clone();
            let index = PolicyKey::SUPPLY.iter().position(|v| *v == key).unwrap();
            after.supply[index].enabled = Some(true);
            assert!(op.confirmed_delta(&before, &after));
            assert!(!op.confirmed_delta(&after, &after));
            assert!(command(key, false).confirmed_delta(&after, &before));
            let mut bad = after.clone();
            bad.supply[1 - index].enabled = Some(true);
            assert!(!op.confirmed_delta(&before, &bad));
            bad = after.clone();
            bad.plans[0].name.push('x');
            assert!(!op.confirmed_delta(&before, &bad));
            after.sleep[0].supported = true;
            assert!(!op.confirmed_delta(&before, &after));
        }
    }

    #[test]
    fn q68_read_power_may_refresh_only_usb_and_recovery_supply_rows() {
        let before = PowerSnapshot::default();
        let mut after = before.clone();
        after.supply[0].enabled = Some(!after.supply[0].enabled.unwrap());
        after.supply[1].enabled = Some(!after.supply[1].enabled.unwrap());
        assert!(PowerCommand::ReadPower.confirmed_delta(&before, &after));
        let select = PowerCommand::SelectPowerPlan {
            expected: before.active_plan.clone(),
            scheme: "performance".into(),
        };
        after.active_plan = "performance".into();
        assert!(!select.confirmed_delta(&before, &after));
        after.supply[0].supported = false;
        after.supply[0].enabled = None;
        assert!(PowerCommand::ReadPower.confirmed_delta(&before, &after));
        assert!(!command(PolicyKey::Usb, true).allowed(&after));
        after.supply[2].enabled = Some(!after.supply[2].enabled.unwrap());
        assert!(!PowerCommand::ReadPower.confirmed_delta(&before, &after));
    }
}

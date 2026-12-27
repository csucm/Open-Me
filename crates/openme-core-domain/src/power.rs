use super::*;
use openme_model::power::Policy;
#[derive(Clone)]
pub(crate) struct PowerStore {
    active: Scheme,
    supply: [bool; 4],
    plans: [(Scheme, [Policy; 6]); 5],
    fail_once: bool,
    single: bool,
}
impl Default for PowerStore {
    fn default() -> Self {
        let plans = Scheme::ALL.map(|id| {
            let sleep = PolicyKey::SLEEP.map(|key| {
                use PolicyKey::*;
                let (ac, dc) = match (id, key) {
                    (Scheme::Limited, _) | (Scheme::Travel, DeepSleep) => (None, None),
                    (Scheme::Travel, IgnoreSysreq) => (Some(1), Some(0)),
                    (_, Hibernate30m) => (None, Some(if id == Scheme::Travel { 1800 } else { 0 })),
                    (_, DeepSleep) => (Some(0), Some(0)),
                    (Scheme::Travel, DisconnectNet) => (Some(0), Some(0)),
                    (_, _) => (Some(1), Some(1)),
                };
                Policy::sleep(key, ac, dc)
            });
            (id, sleep)
        });
        Self {
            active: Scheme::Balanced,
            supply: [false; 4],
            plans,
            fail_once: true,
            single: false,
        }
    }
}
impl PowerStore {
    pub(crate) fn read(&self, profile: usize) -> PowerSnapshot {
        let plans = if self.single {
            vec![self.active.plan()]
        } else {
            self.plans.map(|(id, _)| id.plan()).to_vec()
        };
        let sleep = self
            .plans
            .iter()
            .find(|(id, _)| *id == self.active)
            .expect("fixed isolated plan")
            .1;
        PowerSnapshot {
            plans,
            active_plan: self.active.id().into(),
            sleep,
            supply: std::array::from_fn(|i| {
                Policy::supply(PolicyKey::SUPPLY[i], profile, self.supply[i])
            }),
        }
    }

    // Retain the confirmed prefix on partial failure. Never replay an operation.
    pub(crate) fn execute(&mut self, cmd: &PowerCommand, profile: usize) -> bool {
        if !cmd.allowed(&self.read(profile)) {
            return false;
        }
        match *cmd {
            PowerCommand::ReadPower => (),
            PowerCommand::MockSingle(single) => self.single = single,
            PowerCommand::SelectPowerPlan { ref scheme, .. } => {
                let Some(id) = Scheme::ALL.into_iter().find(|id| id.id() == scheme) else {
                    return false;
                };
                self.active = id;
            }
            PowerCommand::SetPowerPolicy {
                key,
                enabled,
                ref expected,
            } => {
                if let Some(i) = PolicyKey::SUPPLY.iter().position(|k| *k == key) {
                    self.supply[i] = enabled;
                } else {
                    let Some((_, sleep)) =
                        self.plans.iter_mut().find(|(id, _)| id.id() == expected)
                    else {
                        return false;
                    };
                    for p in sleep
                        .iter_mut()
                        .filter(|p| p.supported && (key == PolicyKey::Master || p.key == key))
                    {
                        if self.active.id() != expected {
                            return false;
                        }
                        if key == PolicyKey::Master
                            && expected == Scheme::Partial.id()
                            && self.fail_once
                            && p.key == PolicyKey::IgnoreSysreq
                        {
                            self.fail_once = false;
                            return false;
                        }
                        p.enabled = Some(enabled);
                    }
                }
            }
        }
        cmd.confirmed(&self.read(profile))
    }
}

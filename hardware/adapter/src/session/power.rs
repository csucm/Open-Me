use super::{reject, Engine, Settlement};
use openme_protocol::{Checked, Outcome::*, PolicyKey, PowerCommand, Receipt, Request, Snapshot};

impl Engine {
    pub(super) fn power(
        &mut self,
        r: &Request,
        s: &Snapshot,
        op: &PowerCommand,
    ) -> Checked<Receipt> {
        let mut next = r.command.apply(s)?;
        match op {
            PowerCommand::ReadPower | PowerCommand::SelectPowerPlan { .. } => {
                match self.io.plans(op, s.power.supply[2].enabled == Some(true)) {
                    Ok(mut power) => {
                        if matches!(op, PowerCommand::SelectPowerPlan { .. }) {
                            power.supply[..2].copy_from_slice(&s.power.supply[..2]);
                        }
                        power.supply[3] = s.power.supply[3];
                        if !op.confirmed_delta(&s.power, &power) {
                            return Settlement::new(Unknown).finish(r, None);
                        }
                        next.power = power;
                    }
                    Err(e) => {
                        let mut fail = Settlement::new(Unknown);
                        fail.message = Some(e);
                        return fail.finish(r, None);
                    }
                }
            }
            PowerCommand::SetPowerPolicy {
                key: key @ (PolicyKey::Link | PolicyKey::Office),
                enabled,
                ..
            } => {
                let index = if *key == PolicyKey::Link { 2 } else { 3 };
                next.power.supply[index].enabled = Some(*enabled);
                if self.io.save(&r.command, &next) != crate::driver::Save::Saved {
                    return reject(r, "电源联动设置未保存");
                }
            }
            PowerCommand::SetPowerPolicy {
                key: key @ (PolicyKey::Usb | PolicyKey::Recovery),
                enabled,
                ..
            } => {
                let index = if *key == PolicyKey::Usb { 0 } else { 1 };
                if s.declarative || s.power.supply[index].enabled != Some(!enabled) {
                    return reject(r, "供电策略不可用或状态已变化");
                }
                next.power.supply[index].enabled = self.io.set_supply(*key, *enabled);
                if !op.confirmed_delta(&s.power, &next.power) {
                    return Settlement::new(Unknown).finish(r, None);
                }
            }
            PowerCommand::SetPowerPolicy { key, .. }
                if *key == PolicyKey::Master || PolicyKey::SLEEP.contains(key) =>
            {
                use crate::driver::SleepError;
                match self.io.sleep_policy(op, &s.power) {
                    Ok(power) if op.confirmed_delta(&s.power, &power) => next.power = power,
                    Err(SleepError::Rejected) => return reject(r, "sleep policy changed"),
                    _ => return Settlement::new(Unknown).finish(r, None),
                }
            }
            _ => return reject(r, "unsupported policy"),
        }
        return Settlement::new(Applied).finish(r, Some(next));
    }
}

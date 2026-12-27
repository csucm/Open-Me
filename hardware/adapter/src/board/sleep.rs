//! Current-scheme operations only. A DC/AC pair is not atomic, so after any
//! attempt a failure requires a fresh read, never a compensating write.
use super::Switches;
use crate::driver::{
    SleepError::{Rejected, Unknown},
    SleepResult,
};
use openme_model::power::{Policy, PolicyKey, PowerSnapshot};
use openme_protocol::PowerCommand;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Indices {
    ac: Option<u32>,
    dc: Option<u32>,
}

fn indices(os: &dyn Switches, id: &str, key: PolicyKey) -> Indices {
    Indices {
        dc: os.index(id, key, false),
        ac: if key == PolicyKey::Hibernate30m {
            None
        } else {
            os.index(id, key, true)
        },
    }
}

fn observe(os: &dyn Switches, link: bool) -> Option<(PowerSnapshot, [Indices; 6])> {
    let mut p = os.power(link)?;
    let id = &p.active_plan;
    if id.is_empty() || !os.active_is(id) {
        return None;
    }
    let raw = PolicyKey::SLEEP.map(|key| indices(os, id, key));
    for ((item, key), pair) in p.sleep.iter_mut().zip(PolicyKey::SLEEP).zip(raw) {
        *item = Policy::sleep(key, pair.ac, pair.dc);
    }
    (os.active_is(id) && p.valid_system()).then_some((p, raw))
}

pub(super) fn read(os: &dyn Switches, link: bool) -> Option<PowerSnapshot> {
    observe(os, link).map(|(p, _)| p)
}

fn value(key: PolicyKey, on: bool) -> u32 {
    match key {
        PolicyKey::DeepSleep => u32::from(on),
        PolicyKey::Hibernate30m => {
            if on {
                1800
            } else {
                0
            }
        }
        _ => u32::from(!on),
    }
}

pub(super) fn apply(os: &dyn Switches, op: &PowerCommand, base: &PowerSnapshot) -> SleepResult {
    let PowerCommand::SetPowerPolicy {
        key,
        enabled,
        expected: id,
    } = op
    else {
        return Err(Rejected);
    };
    if !base.valid_system()
        || !op.allowed(base)
        || (*key != PolicyKey::Master && !PolicyKey::SLEEP.contains(key))
    {
        return Err(Rejected);
    }
    let link = base.supply[2].enabled == Some(true);
    let (mut current, mut raw) = observe(os, link).ok_or(Rejected)?;
    // Retain EC observations and the resident Office preference across scheme reads.
    current.supply[..2].copy_from_slice(&base.supply[..2]);
    current.supply[3] = base.supply[3];
    if &current != base {
        return Err(Rejected);
    }
    let mut failure = Rejected;
    for (i, item) in base.sleep.iter().enumerate() {
        if !item.supported || (*key != PolicyKey::Master && item.key != *key) {
            continue;
        }
        let k = item.key;
        let target = value(k, *enabled);
        for ac in [false, true] {
            if ac && k == PolicyKey::Hibernate30m {
                continue;
            }
            if !os.active_is(id) || indices(os, id, k) != raw[i] || !os.active_is(id) {
                return Err(failure);
            }
            failure = Unknown;
            if !os.write_index(id, k, ac, target) {
                return Err(Unknown);
            }
            if ac {
                raw[i].ac = Some(target);
            } else {
                raw[i].dc = Some(target);
            }
        }
        if !os.active_is(id) || !os.activate(id, id) {
            return Err(Unknown);
        }
        let (mut after, actual) = observe(os, link).ok_or(Unknown)?;
        after.supply[..2].copy_from_slice(&base.supply[..2]);
        after.supply[3] = base.supply[3];
        // Check raw indices, including non-default values that also project
        // to false. Earlier targets and later capabilities must stay stable.
        if after.active_plan != *id
            || after.plans != base.plans
            || after.supply != base.supply
            || actual != raw
        {
            return Err(Unknown);
        }
        current = after;
    }
    if !op.confirmed_delta(base, &current) || !os.active_is(id) {
        return Err(Unknown);
    }
    Ok(current)
}

#[cfg(test)]
mod tests;

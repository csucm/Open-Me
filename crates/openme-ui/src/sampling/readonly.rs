//! UI-side read boundary. Only the in-memory source is compiled for this host.
//! No registry, driver, COM, PDH, or vendor library entry points.
#![forbid(unsafe_code)]
use super::fixture;
use openme_protocol::{Demand, OperationLease, PlanAck, Snapshot, Target};
use openme_ui_core::view::{FactoryTargets, Readings};
use std::time::{Duration, Instant};

const REFRESH: Duration = Duration::from_secs(6);
const EXPIRY: Duration = Duration::from_secs(14);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Scope {
    lease: OperationLease,
    grant: PlanAck,
    profile: usize,
    running_gpu: usize,
    epoch: u64,
    mode: usize,
}

impl Scope {
    fn discrete(self) -> bool {
        self.profile != 2 && self.running_gpu != 0 && self.grant.allow_gpu && self.grant.sample_gpu
    }
}

// Equivalent to the pure wattage calculation in Readonly::Capabilities::from_limits.
// Inputs are whole watts. A model name alone never grants permission to read.
fn limits(model: &str, default: u16, max: u16) -> Option<(u16, u16)> {
    if !["RTX 30", "RTX 40", "RTX 50"]
        .iter()
        .any(|family| model.contains(family))
        || default == 0
        || max > 255
    {
        return None;
    }
    let boost = match max.checked_sub(default)? {
        d @ 1..=25 => d,
        _ if max <= 115 => 15,
        _ => 25,
    };
    (boost >= 5 && boost < max).then(|| (max - boost, boost))
}

#[derive(Clone, Copy)]
struct Fact {
    scope: Scope,
    at: Instant,
    // The source uses 1/2/3 for office/balanced/turbo. UI indices start at zero.
    source_mode: usize,
    pl1: Option<u16>,
    gpu: Option<(u16, u16)>,
}
impl Fact {
    fn project(self, current: Scope, now: Instant) -> FactoryTargets {
        if self.scope != current
            || current.mode >= 3
            || self.source_mode != current.mode + 1
            || now < self.at
            || !now
                .checked_duration_since(self.at)
                .is_some_and(|age| age < EXPIRY)
        {
            return FactoryTargets::default();
        }
        let tgp = self.gpu.and_then(|(base, boost)| {
            if !current.discrete() || base == 0 || boost == 0 || base.checked_add(boost)? > 255 {
                return None;
            }
            Some(if current.mode == 0 {
                base
            } else {
                base + boost
            })
        });
        FactoryTargets {
            pl1: self.pl1.filter(|v| (1..=254).contains(v)),
            tgp,
        }
    }
}

fn synthetic_power(scope: Scope, at: Instant) -> Option<Fact> {
    let model = super::models::power(scope.profile);
    let pl1 = model.pl1(scope.mode);
    let gpu = if scope.discrete() {
        model
            .gpu
            .and_then(|(name, default, max)| limits(name, default, max))
    } else {
        None
    };
    Some(Fact {
        scope,
        at,
        source_mode: scope.mode + 1,
        pl1,
        gpu,
    })
}

#[derive(Default, Clone, Copy)]
pub(super) struct Adapter {
    last: Option<Fact>,
}

impl Adapter {
    #[allow(dead_code)]
    pub(super) fn read(
        &mut self,
        s: &Snapshot,
        lease: OperationLease,
        target: Target,
        grant: PlanAck,
        tick: u64,
        now: Instant,
        tag: Option<&str>,
    ) -> Option<Readings> {
        self.read_with_board(s, lease, target, grant, tick, now, tag, true)
    }

    pub(super) fn read_with_board(
        &mut self,
        s: &Snapshot,
        lease: OperationLease,
        target: Target,
        grant: PlanAck,
        tick: u64,
        now: Instant,
        tag: Option<&str>,
        _fresh_board: bool,
    ) -> Option<Readings> {
        if grant.id == 0
            || grant.fields.0 == 0
            || lease.serial == 0
            || lease.generation.0 == 0
            || s.permission(target, grant.fields, grant.id) != grant
        {
            self.last = None;
            return None;
        }
        let mut data = fixture::sample(s, grant, tick, tag);
        if target == Target::Full && grant.fields.has(Demand::FACTORY) {
            let scope = Scope {
                lease,
                grant,
                profile: s.profile,
                running_gpu: s.prefs.running_gpu,
                epoch: s.switching.epoch,
                mode: s.mode,
            };
            data.factory = self.targets(scope, now, synthetic_power);
        } else {
            self.last = None;
        }
        Some(data)
    }

    fn targets(
        &mut self,
        scope: Scope,
        now: Instant,
        source: impl FnOnce(Scope, Instant) -> Option<Fact>,
    ) -> FactoryTargets {
        if !self.last.is_some_and(|f| {
            f.scope == scope
                && now >= f.at
                && now
                    .checked_duration_since(f.at)
                    .is_some_and(|age| age < REFRESH)
        }) {
            self.last = source(scope, now).filter(|f| f.scope == scope && f.at <= now);
        }
        self.last.map(|f| f.project(scope, now)).unwrap_or_default()
    }

    // The UI can rebuild a structural frame before the timer runs after a long pause.
    pub(super) fn current(
        &self,
        s: &Snapshot,
        lease: OperationLease,
        grant: PlanAck,
        now: Instant,
    ) -> FactoryTargets {
        let scope = Scope {
            lease,
            grant,
            profile: s.profile,
            running_gpu: s.prefs.running_gpu,
            epoch: s.switching.epoch,
            mode: s.mode,
        };
        self.last.map(|f| f.project(scope, now)).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests;

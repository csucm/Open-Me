//! One-shot startup and paired wake recovery under the resident lease.
use super::*;
use crate::storage::CustomRestore;

#[derive(Clone, Copy)]
enum CustomStart {
    Startup { matched: bool },
    Wake { matched: bool },
    Prepared,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CustomResult {
    ReadFailed,
    NotEligible,
    AlreadyActive,
    ClocksConfirmed,
    PrepareFailed,
    BaselineChanged,
    Confirmed,
    Rejected,
    Unknown,
    Unconfirmed,
}
impl CustomResult {
    fn label(self) -> &'static str {
        match self {
            Self::ReadFailed => "read_failed",
            Self::NotEligible => "not_eligible",
            Self::AlreadyActive => "already_active",
            Self::ClocksConfirmed => "clocks_confirmed",
            Self::PrepareFailed => "prepare_failed",
            Self::BaselineChanged => "baseline_changed",
            Self::Confirmed => "confirmed",
            Self::Rejected => "rejected",
            Self::Unknown => "unknown",
            Self::Unconfirmed => "unconfirmed",
        }
    }
    fn wake_mode(self) -> Checked<usize> {
        match self {
            Self::AlreadyActive | Self::ClocksConfirmed | Self::Confirmed => Ok(3),
            Self::ReadFailed
            | Self::NotEligible
            | Self::PrepareFailed
            | Self::BaselineChanged
            | Self::Rejected
            | Self::Unknown
            | Self::Unconfirmed => Err(self.label()),
        }
    }
}

#[test]
fn q59_custom_wake_requires_positive_confirmation() {
    use CustomResult::*;
    for observed in [AlreadyActive, ClocksConfirmed, Confirmed] {
        assert_eq!(observed.wake_mode(), Ok(3));
    }
    for other in [
        ReadFailed,
        NotEligible,
        PrepareFailed,
        BaselineChanged,
        Rejected,
        Unknown,
        Unconfirmed,
    ] {
        assert!(other.wake_mode().is_err());
    }
}

impl CustomRestore {
    pub(crate) fn permits_preparation(&self, s: &Snapshot, b: TuningBaseline) -> bool {
        b.valid()
            && b.id == 1
            && s.valid()
            && self.owner.is_none()
            && s.custom.choice == Choice::Selected(self.id.clone())
            && b.sample.is_ok_and(|obs| {
                obs.custom_active == Some(false)
                    && obs.isolated == Some(false)
                    && obs.forced != Some(true)
            })
            && self.plan(s, b).is_some()
    }
    fn plan(&self, s: &Snapshot, b: TuningBaseline) -> Option<Command> {
        let sample = b.sample.ok()?;
        let t = &s.book.saved;
        if self.running != s.prefs.running_gpu
            || !s.switching.status.confirmed()
            || self.id != s.book.active
            || *t != self.tuning
            || s.custom.blocked(&s.book, s.tuning_access()).is_some()
            || sample
                .check_scope(
                    self.thermal != CpuThermal::Keep,
                    self.curve,
                    true,
                    s.options.battery_performance,
                )
                .is_some()
            || (self.curve && (s.toggles[6] || sample.missing_factory_tables() || !t.custom_fans))
            || sample.gpu_request(t) != Some(self.gpu)
            || (self.gpu != GpuPower::Keep && b.clock_khz != Some([0, 0]) && !b.clock_managed)
            || (self.gpu == GpuPower::Keep && t.offsets().is_some())
        {
            return None;
        }
        let thermal = if self.thermal == CpuThermal::Keep {
            CpuThermal::Keep
        } else if t.temp_limit {
            CpuThermal::Target(t.values[3].try_into().ok()?)
        } else {
            CpuThermal::Factory
        };
        if thermal != self.thermal {
            return None;
        }
        Some(Command::ApplyCpuFans {
            active: s.book.active.clone(),
            baseline_id: b.id,
            pl1: t.values[0].try_into().ok()?,
            pl2: t.values[1].try_into().ok()?,
            pl4: t.values[2].try_into().ok()?,
            thermal,
            fans: if self.curve {
                CpuFans::Curve(t.fans)
            } else {
                CpuFans::KeepFactory
            },
            gpu_power: self.gpu,
            offsets: self.gpu.clock_target(t),
            ramp_smooth: t.smooth,
            ramp_ms: t.values[8].try_into().ok()?,
        })
    }
}

impl HardwareAdapter {
    pub(crate) fn remember_active(&mut self, row: Option<CustomRestore>) {
        if let Some(engine) = self.session.as_mut() {
            engine.last_custom = row;
        }
    }
    pub(crate) fn enter_sleep_office(&mut self, s: &Snapshot) -> Checked<()> {
        let engine = self.session.as_mut().ok_or("missing session")?;
        let row = engine.last_custom.as_ref();
        if s.mode == 0
            || s.power.supply[3].enabled != Some(true)
            || s.mode_pending
            || (s.mode == 3
                && !row.is_some_and(|r| {
                    s.custom.choice == Choice::Selected(r.id.clone())
                        && s.book.active == r.id
                        && s.book.saved == r.tuning
                        && (!r.curve || !s.toggles[6])
                        && s.switching.status.confirmed()
                        && s.prefs.running_gpu == r.running
                }))
        {
            return Err("no recoverable sleep target");
        }
        boundary(AssertUnwindSafe(|| {
            self.owner.with_lease(|_| engine.io.sleep_office(s, row))
        }))
    }
    pub(crate) fn restore_wake(&mut self, s: &Snapshot) -> Checked<usize> {
        if s.mode_unknown() {
            return Err("no verified wake target");
        }
        let engine = self.session.as_mut().ok_or("missing session")?;
        let row = engine.last_custom.clone();
        let check = boundary(AssertUnwindSafe(|| {
            self.owner.with_lease(|_| {
                engine.clear_tuning();
                engine.io.wake_check(s, row.as_ref())
            })
        }))?;
        match check {
            WakeCheck::Standard(n) if n == s.mode || (n == 1 && s.mode >= 2) => Ok(n),
            WakeCheck::Custom { .. } | WakeCheck::PreparedCustom
                if s.mode == 3 && !s.mode_pending =>
            {
                let matched = matches!(check, WakeCheck::Custom { matched: true });
                let prepared = matches!(check, WakeCheck::PreparedCustom);
                let row = row.ok_or("no applied profile")?;
                if s.custom.choice != Choice::Selected(row.id.clone())
                    || s.book.active != row.id
                    || !s.switching.status.confirmed()
                    || s.prefs.running_gpu != row.running
                {
                    return Err("wake selection changed");
                }
                let mut live = s.clone();
                if prepared {
                    live.mode = 2;
                    live.custom.applied = None;
                    live.custom_targets = Default::default();
                }
                let start = if prepared {
                    CustomStart::Prepared
                } else {
                    CustomStart::Wake { matched }
                };
                let result = self.run_custom(&mut live, &row, start)?;
                eprintln!("mode.wake custom={}", result.label());
                result.wake_mode()
            }
            _ => Err("unexpected wake target"),
        }
    }
    #[cfg(test)]
    pub(crate) fn restore_custom(
        &mut self,
        s: &mut Snapshot,
        row: &CustomRestore,
        matched: bool,
    ) -> Checked<()> {
        self.restore_startup_custom(s, row, matched, false)
    }
    pub(crate) fn restore_startup_custom(
        &mut self,
        s: &mut Snapshot,
        row: &CustomRestore,
        matched: bool,
        prepared: bool,
    ) -> Checked<()> {
        if !s.options.restore_mode
            || s.mode_unknown()
            || !s.switching.status.confirmed()
            || s.book.active != row.id
            || s.custom.choice != Choice::Selected(row.id.clone())
            || row.running != s.prefs.running_gpu
        {
            return Ok(());
        }
        let start = if prepared {
            CustomStart::Prepared
        } else {
            CustomStart::Startup { matched }
        };
        let result = self.run_custom(s, row, start);
        eprintln!(
            "mode.restore custom={:?} projected={}",
            result.map(CustomResult::label),
            s.mode
        );
        result.map(|_| ())
    }
    fn run_custom(
        &mut self,
        s: &mut Snapshot,
        row: &CustomRestore,
        start: CustomStart,
    ) -> Checked<CustomResult> {
        let engine = self.session.as_mut().ok_or("missing session")?;
        engine.startup_restore = true;
        let result = self.try_custom(s, row, start);
        let engine = self.session.as_mut().ok_or("startup owner lost")?;
        engine.clear_tuning();
        engine.startup_restore = false;
        if matches!(
            result,
            Ok(CustomResult::AlreadyActive | CustomResult::ClocksConfirmed)
        ) {
            engine.last_custom = Some(row.clone());
        }
        result
    }
    fn try_custom(
        &mut self,
        s: &mut Snapshot,
        row: &CustomRestore,
        start: CustomStart,
    ) -> Checked<CustomResult> {
        let matched = matches!(
            start,
            CustomStart::Wake { matched: true } | CustomStart::Startup { matched: true }
        );
        let wake = matches!(start, CustomStart::Wake { .. });
        let mut serial = 0;
        let mut send = |owner: &mut Self, s: &mut Snapshot, command| {
            serial += 1;
            owner.execute_at(
                Request {
                    request_id: RequestId(serial),
                    revision: s.revision,
                    command,
                },
                s,
                Instant::now(),
            )
        };
        let Some(first) = send(self, s, Command::ReadTuning)?.tuning else {
            return Ok(CustomResult::ReadFailed);
        };
        let Ok(obs) = first.sample else {
            return Ok(CustomResult::ReadFailed);
        };
        let initial = row.plan(s, first);
        if matches!(start, CustomStart::Prepared)
            && (!obs.classic_turbo || initial.is_none() || s.mode != 2)
        {
            return Ok(CustomResult::BaselineChanged);
        }
        if initial.is_none() {
            // An unlatched GM6 with empty RAM cannot grant a curve write.
            // Permit only standard preparation, then require a completely
            // new baseline and the original full plan including its curve.
            if !wake
                || matched
                || !row.curve
                || s.mode != 3
                || obs.classic_turbo
                || obs.forced != Some(false)
                || s.toggles[6]
                || obs.missing_factory_tables()
                || obs.isolated != Some(false)
                || !row.tuning.custom_fans
                || !self
                    .session
                    .as_ref()
                    .is_some_and(|e| e.io.wake_curve_reset())
            {
                return Ok(CustomResult::NotEligible);
            }
            let mut check = row.clone();
            check.curve = false;
            if check.plan(s, first).is_none() {
                return Ok(CustomResult::NotEligible);
            }
        }
        if matched
            && s.mode == 3
            && obs.custom_active == Some(true)
            && (row.gpu == GpuPower::Keep
                || first.clock_khz
                    == Some(row.tuning.offsets().unwrap_or_default().map(|v| v * 1000)))
        {
            return Ok(CustomResult::AlreadyActive);
        }
        if wake
            && matched
            && obs.custom_active == Some(true)
            && obs.gpu_power_ready
            && row.gpu == GpuPower::Super
            && first.clock_khz == Some([0, 0])
        {
            let offsets = row.tuning.offsets().ok_or("missing wake offsets")?;
            let engine = self.session.as_mut().ok_or("missing session")?;
            boundary(AssertUnwindSafe(|| {
                self.owner.with_lease(|_| engine.io.wake_clocks(offsets))
            }))?;
            return Ok(CustomResult::ClocksConfirmed);
        }
        let prior = s.mode;
        let prepare = prior != 2 || !obs.classic_turbo;
        let apply = if prepare {
            if send(self, s, Command::Mode(2))?.outcome != Outcome::ReadbackConfirmed {
                return Ok(CustomResult::PrepareFailed);
            }
            // Turbo invalidates the first grant. An automatic editor read
            // can only return cached limits on a cache hit. Re-probe for a
            // GPU transaction, retaining the cheap path for CPU-only work.
            let read = if row.gpu == GpuPower::Keep {
                Command::ReadTuningAuto
            } else {
                Command::ReadTuning
            };
            let next = send(self, s, read)?.tuning.and_then(|b| row.plan(s, b));
            let Some(next) = next else {
                if prior != 2 {
                    send(self, s, Command::Mode(prior.min(1)))?;
                }
                return Ok(CustomResult::BaselineChanged);
            };
            next
        } else {
            initial.ok_or("missing confirmed plan")?
        };
        let result = send(self, s, apply)?;
        match result.outcome {
            Outcome::ReadbackConfirmed if s.custom.applied.is_some() => Ok(CustomResult::Confirmed),
            Outcome::Rejected => {
                if prepare && prior != 2 {
                    send(self, s, Command::Mode(prior.min(1)))?;
                }
                Ok(CustomResult::Rejected)
            }
            Outcome::Unknown => {
                if let Some(engine) = self.session.as_mut() {
                    engine.startup_uncertain = true;
                }
                Ok(CustomResult::Unknown)
            }
            _ => Ok(CustomResult::Unconfirmed),
        }
    }
}

//! Validate device readback separately from configuration persistence.
use super::*;
impl Snapshot {
    pub fn withdraw_panel_telemetry(&mut self) -> Checked<bool> {
        if self.switching.status != GpuStatus::PanelOnly {
            return Ok(false);
        }
        self.switching = GpuSwitch {
            epoch: self
                .switching
                .epoch
                .checked_add(1)
                .ok_or("GPU epoch exhausted")?,
            status: GpuStatus::Unconfirmed,
            ..Default::default()
        };
        Ok(true)
    }
    // The resident may restore monitoring only. This is a closed transition:
    // no route, target, unlock, policy, configuration or write bits change.
    pub fn renewed_panel(&self) -> Option<Self> {
        if !cfg!(feature = "candidate")
            || self.switching.status != GpuStatus::Unconfirmed
            || self.switching.epoch < 2
            || self.switching.writable != 0
        {
            return None;
        }
        let mut next = self.clone();
        next.switching.status = GpuStatus::PanelOnly;
        next.switching.epoch = next.switching.epoch.checked_add(1)?;
        next.revision.0 = next.revision.0.checked_add(1)?;
        next.valid().then_some(next)
    }
    pub fn select_gpu(&self, target: usize) -> Command {
        Command::Gpu {
            target,
            expected: self.gpu,
            running: self.prefs.running_gpu,
            epoch: self.switching.epoch,
        }
    }
    pub fn failed_gpu(&self, cmd: &Command, status: GpuStatus) -> Checked<Self> {
        let Command::Gpu { .. } = cmd else {
            return Err("not GPU");
        };
        let mut expected = cmd.apply(self)?;
        match status {
            GpuStatus::Unconfirmed => {
                if cfg!(feature = "candidate") {
                    expected.switching.revoke();
                }
                expected.gpu = self.gpu;
                expected.prefs.running_gpu = self.prefs.running_gpu;
                expected.mode = self.mode;
            }
            GpuStatus::BalanceFailed if expected.switching.status == GpuStatus::Balanced => {
                expected.mode = self.mode;
            }
            _ => return Err("invalid failure transition"),
        }
        expected.switching.status = status;
        Ok(expected)
    }
    #[cfg(feature = "candidate")]
    pub fn gpu_observation(&self, routes: Option<(usize, usize)>) -> Checked<Self> {
        self.gpu_evidence(routes, GpuSwitch::default())
    }
    #[cfg(feature = "candidate")]
    pub fn gpu_evidence(&self, routes: Option<(usize, usize)>, caps: GpuSwitch) -> Checked<Self> {
        if routes.is_none() && caps != GpuSwitch::default()
            || (self.switching.writable != 0
                && caps.writable != 0
                && self.switching.grants() != caps
                && !(self.switching.igpu_lock == IgpuLock::SoftUnlocked
                    && caps.igpu_lock == IgpuLock::SoftLocked))
            || caps != caps.grants()
        {
            return Err("unconfirmed GPU capability");
        }
        let mut s = Command::ReadGpu.apply(self)?;
        s.switching = GpuSwitch {
            epoch: s.switching.epoch,
            ..caps
        };
        if let Some((selected, running)) = routes {
            s.gpu = selected;
            s.prefs.running_gpu = running;
            s.switching.status = caps.status;
        } else {
            s.switching.status = GpuStatus::Unconfirmed;
        }
        (s.valid() && s.switching.candidate_valid(s.gpu, s.prefs.running_gpu))
            .then_some(s)
            .ok_or("invalid GPU evidence")
    }
    pub(crate) fn verify_gpu(&self, cmd: &Command, reply: &Receipt) -> Checked<()> {
        #[cfg(feature = "candidate")]
        if matches!(cmd, Command::ReadGpu) {
            let f = reply.result_facts.as_ref().ok_or("missing GPU facts")?;
            let expected = match (reply.outcome, f.device, f.gpu_readback) {
                (Outcome::Busy | Outcome::Rejected, 1, None) if reply.snapshot.is_none() => {
                    return Ok(())
                }
                (Outcome::ReadbackConfirmed, 4, Some(1)) => {
                    let s = reply.snapshot.as_ref().ok_or("missing GPU state")?;
                    self.gpu_evidence(Some((s.gpu, s.prefs.running_gpu)), s.switching.grants())?
                }
                (Outcome::Unknown, 6, None) => self.gpu_observation(None)?,
                _ => return Err("invalid GPU observation"),
            };
            return (reply.snapshot.as_ref() == Some(&expected))
                .then_some(())
                .ok_or("GPU observation changed unrelated state");
        }
        #[cfg(not(feature = "candidate"))]
        if matches!(cmd, Command::ReadGpu)
            && reply.outcome.accepted()
            && !reply
                .result_facts
                .as_ref()
                .is_some_and(|f| f.device == 4 && f.gpu_readback == Some(1))
        {
            return Err("missing refresh readback");
        }
        let Command::Gpu {
            target, running, ..
        } = cmd
        else {
            return Ok(());
        };
        let facts = reply.result_facts.as_ref().ok_or("missing GPU facts")?;
        #[cfg(feature = "candidate")]
        if !cmd.candidate_for(self)
            || facts.persistence.target.is_some()
            || !matches!(
                (reply.outcome, facts.device, facts.gpu_readback),
                (Outcome::ReadbackConfirmed, 4, Some(1 | 2))
                    | (Outcome::Unknown, 6, None)
                    | (Outcome::Rejected | Outcome::Busy, 1, None)
                    | (Outcome::Rejected, 5, None)
            )
        {
            return Err("unauthorized GPU switch or settlement");
        }
        if facts.device == 2
            || matches!(
                reply.outcome,
                Outcome::Rejected | Outcome::Busy | Outcome::CommandSent
            )
        {
            if reply.snapshot.as_ref().is_some_and(|s| s != self) {
                return Err("unconfirmed GPU mutation");
            }
            return Ok(());
        }
        let Some(actual) = reply.snapshot.as_ref() else {
            return Err("missing GPU state");
        };
        let hot = self.switching.hot(*running, *target);
        let (expected, readback) = match actual.switching.status {
            status @ (GpuStatus::BalanceFailed | GpuStatus::Unconfirmed) => {
                if reply.outcome != Outcome::Unknown || facts.device != 6 {
                    return Err("GPU failure claimed success");
                }
                (
                    self.failed_gpu(cmd, status)?,
                    (status == GpuStatus::BalanceFailed).then_some(2),
                )
            }
            _ => {
                if facts.device != 4
                    || !(reply.outcome == Outcome::ReadbackConfirmed
                        || (reply.outcome == Outcome::Unknown
                            && facts.persistence.state == 4
                            && facts.persistence.target == Some(3)))
                {
                    return Err("GPU readback missing");
                }
                (cmd.apply(self)?, Some(if hot { 2 } else { 1 }))
            }
        };
        if *actual != expected || facts.gpu_readback != readback {
            return Err("GPU result mismatch");
        }
        Ok(())
    }
}

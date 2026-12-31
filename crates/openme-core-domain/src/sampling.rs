use super::*;
#[derive(Default)]
pub(crate) struct Registration {
    pub last: u64,
    pub active: Option<u64>,
    // Last legal field sets immediately before an asynchronous panel withdrawal.
    pub withdrawn: Option<(Revision, [Demand; 2])>,
}
impl<B: Backend> Core<B> {
    /// Resident-only read, independent of the UI registration and plan IDs.
    pub fn tray_board(&mut self) -> Checked<BoardValues> {
        if !self.snapshot.tray_cpu_available() {
            return Err("tray telemetry unavailable");
        }
        self.backend.board(&self.snapshot, Demand(Demand::CPU_TEMP))
    }
    pub fn sampling(&self) -> Option<(SessionGeneration, u64)> {
        self.plans.active.map(|id| (self.lease.generation, id))
    }
    pub fn plan_board(&mut self, lease: OperationLease, p: SamplingPlan) -> DomainResult<Wire> {
        let ack = self.plan(lease, p)?;
        if ack.fields.0 == 0 {
            return Ok(Wire::PlanAck(ack));
        }
        let values = self.backend.board(&self.snapshot, ack.fields)?;
        Ok(Wire::Board(BoardFrame::project(
            &self.snapshot,
            ack,
            values,
        )))
    }
    pub fn plan(&mut self, lease: OperationLease, p: SamplingPlan) -> DomainResult<PlanAck> {
        let s = self.current();
        let mut ack = s.permission(p.target, p.fields, p.id);
        // A plan already in the pipe may cross a display notification. Retire
        // that registration without reading any sensors. Never trim or accept
        // an overbroad request against the current snapshot.
        let crossed = ack.fields != p.fields
            && self.display_race(p.revision)
            && s.switching.status == openme_protocol::GpuStatus::Unconfirmed
            && self.plans.withdrawn.is_some_and(|(last, allowed)| {
                p.revision <= last
                    && p.fields.0 & !allowed[usize::from(p.target == Target::Full)].0 == 0
            });
        if self.barrier.closed
            || self.barrier.draining.is_some()
            || lease != self.lease
            || p.id <= self.plans.last
            || p.previous != self.plans.active
            || !self.plan_revision(p.revision)
            || p.profile != s.profile
            || (ack.fields != p.fields && !crossed)
            || (p.fields.0 == 0 && p.previous.is_none())
        {
            return Err(DomainError::Peer("invalid sampling transition"));
        }
        if crossed {
            ack = s.permission(p.target, Demand::default(), p.id);
        }
        self.plans.withdrawn = None;
        self.plans.last = p.id;
        self.plans.active = (ack.fields.0 != 0).then_some(p.id);
        Ok(ack)
    }
    pub fn drain_sampling(
        &mut self,
        lease: OperationLease,
        stopped: Option<(SessionGeneration, u64)>,
    ) -> Checked<()> {
        if lease != self.lease || self.sampling() != stopped {
            return Err("sampling release mismatch");
        }
        self.plans.active = None;
        Ok(())
    }
}

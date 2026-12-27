use super::*;
#[derive(Default)]
pub(crate) struct Registration {
    pub last: u64,
    pub active: Option<u64>,
}
impl<B: Backend> Core<B> {
    /// Resident-only read, independent of the UI registration and plan IDs.
    pub fn tray_board(&mut self, fans: bool) -> Checked<BoardValues> {
        if !self.snapshot.options.resident.live
            || (!self.snapshot.switching.status.confirmed()
                && !self.snapshot.panel_route.is_some_and(|r| r.wmi()))
        {
            return Err("tray telemetry unavailable");
        }
        let fields = Demand(Demand::CPU_TEMP | if fans { Demand::SECOND_FAN } else { 0 });
        self.backend.board(&self.snapshot, fields)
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
        let ack = s.permission(p.target, p.fields, p.id);
        if self.barrier.closed
            || self.barrier.draining.is_some()
            || lease != self.lease
            || p.id <= self.plans.last
            || p.previous != self.plans.active
            || !self.plan_revision(p.revision)
            || p.profile != s.profile
            || ack.fields != p.fields
            || (p.fields.0 == 0 && p.previous.is_none())
        {
            return Err(DomainError::Peer("invalid sampling transition"));
        }
        self.plans.last = p.id;
        self.plans.active = (p.fields.0 != 0).then_some(p.id);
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

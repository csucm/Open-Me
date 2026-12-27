use super::*;
#[derive(Default)]
pub(super) struct Deadlines {
    pub(super) display_floor: Option<Revision>,
    pub(super) live: Option<(Trial, Instant)>,
    pub(super) expired: Option<Trial>,
    pub(super) fixture: bool,
    pub(super) plugin: Option<u64>,
    pub(super) serial: u64,
    pub(super) returns: u64,
}
impl<B: Backend> Core<B> {
    pub fn boundary(&mut self, tag: &str) {
        if tag == BATTERY_TAG {
            self.snapshot.percent = None;
        }
        if tag == RESOURCES_TAG {
            self.deadlines.fixture = true;
            self.deadlines.plugin = Some(1);
        }
    }
    pub fn renew_plugin(&mut self) -> Checked<Option<u64>> {
        if self.deadlines.plugin.is_some() {
            return Err("plugin not returned");
        }
        if self.deadlines.fixture {
            self.deadlines.plugin = Some(
                self.deadlines
                    .returns
                    .checked_add(1)
                    .ok_or("token overflow")?,
            );
        }
        Ok(self.deadlines.plugin)
    }
    pub(super) fn ticket(&self) -> Option<&Trial> {
        self.deadlines
            .live
            .as_ref()
            .map(|p| &p.0)
            .or(self.deadlines.expired.as_ref())
    }
    pub fn wait_ms(&self) -> Option<u32> {
        self.deadlines.live.as_ref().map(|(_, due)| {
            due.saturating_duration_since(Instant::now())
                .as_nanos()
                .div_ceil(1_000_000) as u32
        })
    }
    fn restore_live(&mut self, reason: TrialEnd, now: Instant) -> Checked<Option<Trial>> {
        let Some((t, due)) = self.deadlines.live.clone() else {
            return Ok(None);
        };
        if self.snapshot.display != t.display || self.snapshot.trial.as_ref() != Some(&t) {
            return Err("display changed");
        }
        let reason = if now >= due {
            TrialEnd::Expired
        } else {
            reason
        };
        let restore = Request {
            request_id: RequestId(self.last.0.max(1)),
            revision: self.snapshot.revision,
            command: t.finish(false),
        };
        let mut next = self.snapshot.clone();
        if let Some(result) = self.backend.display_trial(&restore, &mut next, now) {
            let receipt = result?;
            if !matches!(
                receipt.outcome,
                Outcome::ReadbackConfirmed | Outcome::Rejected
            ) || next.trial.is_some()
                || next.refresh != t.previous_hz
                || next.rates != self.snapshot.rates
                || next.display != t.display
                || next.last_trial != Some((t.id, reason))
                || !next.valid()
            {
                return Err("physical restore unconfirmed");
            }
            self.snapshot = next;
            self.deadlines.live = None;
            return Ok(Some(t));
        }
        self.deadlines.live = None;
        self.snapshot.trial = None;
        self.snapshot.last_trial = Some((t.id, reason));
        self.snapshot.refresh = t.previous_hz;
        self.snapshot.revision.0 = self
            .snapshot
            .revision
            .0
            .checked_add(1)
            .ok_or("revision overflow")?;
        Ok(Some(t))
    }
    pub fn interrupt_trial(&mut self, now: Instant) -> Checked<bool> {
        if let Some((_, deadline)) = &mut self.deadlines.live {
            *deadline = now;
            self.backend.end_trial_early(now);
        }
        self.expire_at(now)
    }
    pub fn expire_at(&mut self, now: Instant) -> Checked<bool> {
        if self
            .deadlines
            .live
            .as_ref()
            .is_some_and(|(_, end)| now >= *end)
        {
            self.deadlines.expired = self.restore_live(TrialEnd::Expired, now)?;
            return Ok(true);
        }
        Ok(false)
    }
    pub(crate) fn plan_revision(&self, r: Revision) -> bool {
        r == self.snapshot.revision
            || self.display_race(r)
            || self.deadlines.expired.is_some()
                && r.0.checked_add(1) == Some(self.snapshot.revision.0)
    }
    pub(super) fn client_revision(&self) -> Revision {
        Revision(self.snapshot.revision.0 - u64::from(self.deadlines.expired.is_some()))
    }
    pub(super) fn exchange_trial(&mut self, r: Request) -> Checked<Receipt> {
        if r.revision != self.client_revision() || !r.command.matches_trial(self.ticket()) {
            return Err("stale trial");
        }
        let now = Instant::now();
        if self.deadlines.expired.is_none() {
            let mut next = self.snapshot.clone();
            if let Some(result) = self.backend.display_trial(&r, &mut next, now) {
                let receipt = result?;
                if receipt.request_id != r.request_id
                    || next.rates != self.snapshot.rates
                    || !next.valid()
                    || receipt.snapshot.as_ref().is_some_and(|s| s != &next)
                {
                    return Err("invalid physical trial reply");
                }
                if receipt.outcome == Outcome::TrialStarted {
                    let t = receipt.trial.clone().ok_or("missing display ticket")?;
                    if next.trial.as_ref() != Some(&t)
                        || t.display != self.snapshot.display
                        || t.previous_hz != self.snapshot.refresh
                        || t.target_hz != next.refresh
                    {
                        return Err("display identity changed");
                    }
                    let due = self
                        .backend
                        .trial_deadline()
                        .unwrap_or(now + Duration::from_millis(TRIAL_MS));
                    self.deadlines.live = Some((t, due));
                } else if r.command.finish_trial() {
                    if next.trial.is_some() || next.last_trial.is_none() {
                        return Err("unresolved display trial");
                    }
                    self.deadlines.live = None;
                }
                self.snapshot = next;
                return Ok(receipt);
            }
        }
        let (outcome, trial) = if let Command::BeginRefresh { .. } = r.command {
            let mut next = r.command.apply(&self.snapshot)?;
            self.deadlines.serial = self
                .deadlines
                .serial
                .checked_add(1)
                .ok_or("trial overflow")?;
            let ticket = Trial {
                id: self.deadlines.serial,
                display: PANEL.into(),
                previous_hz: self.snapshot.refresh,
                target_hz: next.refresh,
                deadline_unix_ms: unix_ms() + TRIAL_MS,
            };
            next.trial = Some(ticket.clone());
            if !next.valid() {
                return Err("wrong screen or ticket");
            }
            self.deadlines.live = Some((
                ticket.clone(),
                Instant::now() + Duration::from_millis(TRIAL_MS),
            ));
            self.snapshot = next;
            (Outcome::TrialStarted, Some(ticket))
        } else {
            self.expire_at(Instant::now())?;
            if self.deadlines.expired.take().is_some() {
                (Outcome::Rejected, None)
            } else {
                if matches!(r.command, Command::ConfirmRefresh { .. }) {
                    self.snapshot = r.command.apply(&self.snapshot)?;
                    let t = self.snapshot.trial.take().ok_or("no ticket")?;
                    self.snapshot.last_trial = Some((t.id, TrialEnd::Kept));
                    self.deadlines.live = None;
                } else {
                    self.restore_live(TrialEnd::Restored, Instant::now())?;
                }
                (Outcome::ReadbackConfirmed, None)
            }
        };
        Ok(Receipt {
            tuning: None,
            icc_catalog: None,
            request_id: r.request_id,
            outcome,
            trial,
            message: (outcome == Outcome::Rejected).then(|| "试用已超时，已恢复".into()),
            snapshot: Some(self.snapshot.clone()),
            result_facts: None,
        })
    }
    pub fn accept_return(
        &mut self,
        lease: OperationLease,
        r: Return,
        exit: bool,
    ) -> DomainResult<ReturnAck> {
        self.expire_at(Instant::now())?;
        let next = self
            .deadlines
            .returns
            .checked_add(1)
            .ok_or("page exhausted")?;
        let a = &r.release;
        if self.barrier.closed
            || self.barrier.draining.is_some()
            || lease != self.lease
            || r.sequence.0 == 0
            || next != r.id
            || r.last != self.last
            || (r.revision != self.client_revision() && !self.display_race(r.revision))
            || a.draft
                .as_ref()
                .is_some_and(|t| !self.snapshot.plugins.valid(t))
            || !a.valid(lease)
            || a.stopped_sampling != (if exit { self.sampling() } else { None })
            || a.return_trial.as_ref() != self.ticket()
            || a.revoke_plugin != self.deadlines.plugin
        {
            return Err(DomainError::Peer("release mismatch"));
        }
        // A draft is discarded, never applied. Echo its validated full order, including Some([]).
        self.return_resources(exit)?;
        self.deadlines.returns = r.id;
        self.deadlines.display_floor = None;
        Ok(ReturnAck {
            returned: r,
            revision: self.snapshot.revision,
            restored_hz: self.snapshot.refresh,
            last_trial: self.snapshot.last_trial,
        })
    }
    pub fn revoke(&mut self) -> Checked<Release> {
        self.admission.stop();
        self.barrier.closed = true;
        self.backend.revoke_panel(&mut self.snapshot);
        self.return_resources(true)
    }
    fn return_resources(&mut self, exit: bool) -> Checked<Release> {
        let release = Release {
            stopped_sampling: if exit { self.sampling() } else { None },
            return_trial: self.ticket().cloned(),
            revoke_plugin: self.deadlines.plugin.take(),
            draft: None,
            unknown: None,
        };
        if exit {
            self.plans.active = None;
        }
        self.restore_live(TrialEnd::Restored, Instant::now())?;
        self.deadlines.expired = None;
        Ok(release)
    }
}

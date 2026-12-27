use openme_core_domain::admission::{Accepted, Admission, Ticket};
use openme_protocol::{Checked, Release, Resources};
#[derive(Default)]
pub struct Drain {
    gate: Admission,
    running: Option<Accepted>,
    returning: Option<Release>,
    stopping: bool,
    updating: bool,
}
impl Drain {
    pub fn reserve(&self) -> Checked<Ticket> {
        self.gate.reserve()
    }
    pub fn accept(&mut self, ticket: Ticket) -> Checked<()> {
        let accepted = self.gate.enter(ticket)?;
        self.running = Some(accepted);
        Ok(())
    }
    pub fn settled(&mut self) -> Checked<()> {
        drop(self.running.take().ok_or("nothing accepted")?);
        Ok(())
    }
    pub fn close_panel(&mut self, r: Resources) -> Checked<()> {
        if self.returning.is_some() {
            return Err("return pending");
        }
        self.returning = Some(Release {
            stopped_sampling: r.sampling,
            return_trial: r.trial,
            revoke_plugin: r.plugin,
            draft: r.draft,
            unknown: r.tail,
        });
        Ok(())
    }
    pub fn returned(&mut self, ack: &Release) -> Checked<()> {
        if self.running.is_some() || self.returning.as_ref() != Some(ack) {
            return Err("unsettled resources");
        }
        self.returning = None;
        Ok(())
    }
    pub fn start_update(&mut self) -> Checked<()> {
        if self.stopping || self.updating {
            return Err("not accepting updates");
        }
        self.updating = true;
        Ok(())
    }
    pub fn finish_update(&mut self) {
        self.updating = false;
    }
    pub fn stop(&mut self) {
        self.gate.stop();
        self.stopping = true;
    }
    pub(crate) fn panel_settled(&self) -> bool {
        self.running.is_none() && self.returning.is_none()
    }
    pub fn drained(&self) -> bool {
        self.stopping && self.panel_settled() && !self.updating
    }
}
#[test]
fn accepted_work_and_all_resources_precede_exit() {
    use openme_protocol::*;
    let mut d = Drain::default();
    d.start_update().unwrap();
    d.accept(d.reserve().unwrap()).unwrap();
    let pending = d.reserve().unwrap();
    d.close_panel(Resources {
        sampling: Some((SessionGeneration(1), 2)),
        trial: Some(Trial {
            id: 3,
            display: PANEL.into(),
            previous_hz: 60,
            target_hz: 165,
            deadline_unix_ms: TRIAL_MS,
        }),
        plugin: Some(4),
        draft: Some(Default::default()),
        tail: Some(RequestId(5)),
    })
    .unwrap();
    let r = d.returning.clone().unwrap();
    d.stop();
    assert!(d.reserve().is_err() && d.accept(pending).is_err() && !d.drained());
    assert!(d.returned(&r).is_err());
    d.settled().unwrap();
    for i in 0..5 {
        let mut bad = r.clone();
        match i {
            0 => bad.stopped_sampling = None,
            1 => bad.return_trial = None,
            2 => bad.revoke_plugin = None,
            3 => bad.draft = None,
            _ => bad.unknown = None,
        }
        assert!(d.returned(&bad).is_err());
    }
    d.returned(&r).unwrap();
    assert!(!d.drained());
    d.finish_update();
    assert!(d.drained());
}

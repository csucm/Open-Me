//! Processes require independent verification beyond the four pinned files.
//! No process launcher is registered by this offline candidate.
use crate::auxiliary::{
    entry, plugin,
    tools::{self, Decision, Handoff, Operation},
};
use openme_protocol::Checked;

#[derive(Default)]
pub struct Coordinator {
    workers: plugin::Workers,
    handoff: Handoff,
    stopping: bool,
    installer: Option<fn() -> bool>,
}
impl Coordinator {
    pub fn start(&self, args: &[&str], admin: bool, interactive: bool) -> Checked<()> {
        if self.stopping {
            return Err("draining");
        }
        match entry::start(args, admin, interactive) {
            Ok(entry::Start::Open) => Ok(()),
            _ => Err("separate maintenance admission required"),
        }
    }
    pub fn tools(
        &self,
        args: &[&str],
        e: &tools::Evidence<'_>,
        frame: &[u8],
        token: tools::Token,
        elapsed: u64,
    ) -> Checked<Decision> {
        let d = tools::admit(args, e, frame, token, elapsed).map_err(|_| "tools denied")?;
        match d {
            Decision::Admitted(Operation::Install)
                if self.handoff != Handoff::AwaitingInstaller =>
            {
                Err("no installer ticket")
            }
            Decision::Admitted(Operation::Install | Operation::Cleanup) => Ok(d),
            _ if self.stopping => Err("draining"),
            _ => Ok(d),
        }
    }
    pub fn worker(
        &mut self,
        approval: &plugin::Approval,
        files: plugin::Files<'_>,
        proof: plugin::Launch<'_>,
    ) -> Checked<plugin::Lease> {
        if self.stopping {
            return Err("draining");
        }
        self.workers
            .admit(approval, files, proof)
            .map_err(|_| "sandbox admission failed")
    }
    pub fn finished(&mut self, lease: &plugin::Lease, ok: bool) -> u8 {
        self.workers.finish(lease, ok)
    }
    pub(super) fn panel_closed(&mut self) {
        self.handoff.on_exit(tools::Exit::Panel)
    }
    pub(super) fn stop(&mut self) {
        self.stopping = true;
        self.workers = Default::default();
        self.handoff.on_exit(tools::Exit::Core)
    }
    pub(super) fn install(&mut self) -> bool {
        if !self.stopping || self.handoff.settle(true, true) != Some(Operation::Install) {
            return false;
        }
        let ok = self.installer.take().is_some_and(|launch| launch());
        self.handoff.finish(ok);
        ok
    }
    pub(super) fn cleanup(&mut self) {
        self.handoff.settle(false, false);
        self.installer = None;
    }
}
#[test]
fn panel_dismissal_is_not_install_admission() {
    let mut c = Coordinator::default();
    assert!(c.start(&[], false, true).is_ok());
    c.panel_closed();
    assert_eq!(c.handoff, Handoff::Background);
    assert!(!c.install());
    c.stop();
    assert!(c.start(&[], false, true).is_err());
    assert!(!c.install());
    assert_eq!(c.handoff, Handoff::CleanupRequired);
}

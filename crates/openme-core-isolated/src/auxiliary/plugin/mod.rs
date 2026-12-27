//! All inputs are observations or immutable in-memory snapshots. No CLR or IPC.
mod models;
mod package;
pub use models::Approval;
pub use package::{Files, Package};
use serde::Deserialize;
use std::{collections::HashMap, path::Path, sync::Arc};

#[derive(PartialEq, Debug, Clone, Copy)]
pub struct Job {
    pub active_processes: u32,
    pub memory_limit: usize,
    pub kill_on_close: bool,
    pub die_on_exception: bool,
}
pub const JOB: Job = Job {
    active_processes: 1,
    memory_limit: 256 << 20,
    kill_on_close: true,
    die_on_exception: true,
};

pub struct Launch<'a> {
    pub args: &'a [&'a str],
    pub base: &'a str,
    pub app_container: Option<u32>,
    pub job: Job,
    pub inherited_pipe: Option<isize>,
    pub hello: &'a [u8],
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Hello {
    api_major: u8,
    kind: String,
    request_id: i64,
    method: String,
    payload: serde_json::Value,
}

impl Launch<'_> {
    fn validate(&self, package: &Package) -> Result<(), u8> {
        let token = self.app_container.ok_or(10u8)?;
        if token != 1 || self.job != JOB || !super::absolute(self.base) {
            return Err(2);
        }
        let ["--pipe-handle", h, "--entry", entry, "--type", ty] = self.args else {
            return Err(2);
        };
        let handle = h.parse::<isize>().ok().filter(|v| *v > 0).ok_or(2u8)?;
        let manifest = &package.manifest;
        let expected = Path::new(self.base)
            .join("plugin")
            .join(&manifest.entry_assembly);
        if manifest.entry_assembly.is_empty()
            || !super::absolute(entry)
            || !expected
                .as_os_str()
                .eq_ignore_ascii_case(std::ffi::OsStr::new(entry))
            || *ty != manifest.entry_type
        {
            return Err(2);
        }
        if self.inherited_pipe != Some(handle) {
            return Err(11);
        }
        let msg: Hello = super::json::parse(self.hello, 65536, 16).map_err(|_| 12u8)?;
        if msg.api_major != 1
            || msg.kind != "Event"
            || msg.request_id != 0
            || msg.method != "worker.ready"
            || !msg.payload.as_object().is_some_and(|o| o.is_empty())
        {
            return Err(12);
        }
        Ok(())
    }
}

// An opaque identity prevents replay across restarts, even with identical grants.
#[derive(Clone)]
pub struct Lease {
    id: String,
    identity: Arc<()>,
}
pub struct Pending {
    lease: Lease,
    permission: String,
}
struct Worker {
    identity: Arc<()>,
    approval: Approval,
    outbound: usize,
}
#[derive(Default)]
pub struct Workers {
    live: HashMap<String, Worker>,
}
impl Workers {
    pub fn admit(
        &mut self,
        approved: &Approval,
        stage: Files<'_>,
        launch: Launch<'_>,
    ) -> Result<Lease, u8> {
        let package = Package::read(stage).map_err(|_| 2u8)?;
        let id = &package.manifest.id;
        if !approved.validate()
            || approved.plugin_id != *id
            || approved.package_digest != package.digest
            || self.live.len() >= 4
            || self.live.contains_key(id)
        {
            return Err(2);
        }
        let approval = package.approve(&approved.permissions).map_err(|_| 2u8)?;
        launch.validate(&package)?;
        let identity = Arc::new(());
        self.live.insert(
            id.clone(),
            Worker {
                identity: identity.clone(),
                approval,
                outbound: 0,
            },
        );
        Ok(Lease {
            id: id.clone(),
            identity,
        })
    }
    fn current(&self, lease: &Lease) -> Option<&Worker> {
        self.live
            .get(&lease.id)
            .filter(|w| Arc::ptr_eq(&w.identity, &lease.identity))
    }
    pub fn revoke(&mut self, id: &str) {
        self.live.remove(id);
    }
    pub fn refresh(&mut self, id: &str, files: Files<'_>) {
        if let Some(w) = self.live.get(id) {
            if !Package::read(files)
                .is_ok_and(|p| p.manifest.id == id && p.digest == w.approval.package_digest)
            {
                self.revoke(id)
            }
        }
    }
    fn allows(&self, lease: &Lease, permission: &str, available: bool) -> bool {
        available
            && self
                .current(lease)
                .is_some_and(|w| w.approval.permissions.iter().any(|p| p == permission))
    }
    // available is the host's current visibility / capability verdict, not a plugin field.
    pub fn enqueue(&self, lease: &Lease, permission: &str, available: bool) -> Option<Pending> {
        self.allows(lease, permission, available).then(|| Pending {
            lease: lease.clone(),
            permission: permission.into(),
        })
    }
    pub fn execute(&self, command: Pending, available: bool) -> bool {
        self.allows(&command.lease, &command.permission, available)
    }
    pub fn outbound(&mut self, lease: &Lease) -> Result<(), &'static str> {
        let w = self
            .live
            .get_mut(&lease.id)
            .filter(|w| Arc::ptr_eq(&w.identity, &lease.identity))
            .ok_or("revoked")?;
        if w.outbound >= 16 {
            self.revoke(&lease.id);
            return Err("outbound_queue_full");
        }
        w.outbound += 1;
        Ok(())
    }
    pub fn delivered(&mut self, lease: &Lease) {
        if let Some(w) = self
            .live
            .get_mut(&lease.id)
            .filter(|w| Arc::ptr_eq(&w.identity, &lease.identity))
        {
            w.outbound = w.outbound.saturating_sub(1)
        }
    }
    pub fn finish(&mut self, lease: &Lease, success: bool) -> u8 {
        if self.current(lease).is_none() {
            return 1;
        }
        self.revoke(&lease.id);
        u8::from(!success)
    }
}
#[cfg(test)]
mod tests;

//! Confirmed plan maintenance is independent of the EC actor. The owner
//! waits for custom-plan recovery even if the panel disconnects mid-reset.
use super::switches;
use openme_protocol::{
    wire::{CustomRecovery, OemRecovery, RepairResult, RepairState as State},
    PowerSnapshot, Revision,
};
use std::{path::PathBuf, thread::JoinHandle};

mod windows;
const BALANCED: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";
const BUILTINS: [&str; 4] = [
    BALANCED,
    "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c",
    "a1841308-3541-4fab-bc81-f71556f20b4a",
    "e9a42b02-d5df-448d-aa00-03f14749eb61",
];

pub(super) struct Manager {
    root: PathBuf,
    last: Option<Revision>,
    job: Option<JoinHandle<State>>,
}
impl Manager {
    pub(super) fn new(root: PathBuf) -> Self {
        Self {
            root,
            last: None,
            job: None,
        }
    }
    pub(super) fn running(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !j.is_finished())
    }
    // The resident calls this before giving up the hardware lease, even
    // when the panel left without polling or shutdown follows a fatal error.
    pub(super) fn join(&mut self) -> Option<State> {
        self.job.take().map(|job| {
            job.join().unwrap_or_else(|_| State::Finished {
                result: RepairResult::default(),
                backup: self.root.join("maintenance").display().to_string(),
            })
        })
    }
    pub(super) fn request(&mut self, start: Option<(Revision, PowerSnapshot)>) -> State {
        if self.running() {
            return State::Running;
        }
        if let Some(done) = self.join() {
            return done;
        }
        let Some((revision, expected)) = start else {
            return State::Idle;
        };
        if self.last == Some(revision) {
            return State::Stale;
        }
        let root = self.root.clone();
        let job = std::thread::Builder::new()
            .name("plan-repair".into())
            .spawn(move || {
                let mut os = windows::Windows::new(root);
                repair(&mut os, &expected)
            });
        match job {
            Ok(handle) => {
                self.last = Some(revision);
                self.job = Some(handle);
                State::Running
            }
            Err(_) => State::Busy,
        }
    }
}
impl Drop for Manager {
    fn drop(&mut self) {
        if let Some(handle) = self.job.take() {
            let _ = handle.join();
        }
    }
}

#[derive(Default)]
struct ResetReport {
    windows_confirmed: bool,
    oem: OemRecovery,
}
trait Operations {
    fn read(&self) -> Option<PowerSnapshot>;
    fn backup(&mut self, expected: &PowerSnapshot) -> Option<String>;
    fn reset(&self) -> ResetReport;
    fn import(&self, id: &str) -> bool;
}
fn same(a: &PowerSnapshot, b: &PowerSnapshot) -> bool {
    a.active_plan == b.active_plan && a.plans == b.plans
}
fn guid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit() && !c.is_ascii_uppercase()
            }
        })
}
fn repair(os: &mut impl Operations, expected: &PowerSnapshot) -> State {
    if !expected.valid_system()
        || expected.plans.is_empty()
        || !expected.plans.iter().all(|p| guid(&p.id))
        || !os.read().is_some_and(|p| same(&p, expected))
    {
        return State::Stale;
    }
    let Some(backup) = os.backup(expected) else {
        return State::BackupFailed;
    };
    if !os.read().is_some_and(|p| same(&p, expected)) {
        return State::Stale;
    }
    // Never short-circuit custom recovery on a failed or partial reset.
    let reset =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| os.reset())).unwrap_or_default();
    let mut result = RepairResult {
        windows_confirmed: reset.windows_confirmed,
        oem: reset.oem,
        custom: CustomRecovery::Confirmed,
    };
    let custom = || {
        expected
            .plans
            .iter()
            .filter(|p| !BUILTINS.contains(&p.id.as_str()))
    };
    let present = |p: &PowerSnapshot, id: &str| p.plans.iter().any(|entry| entry.id == id);
    for plan in custom() {
        // Never overwrite an existing GUID, including externally recreated plans.
        let Some(after) = os.read() else {
            result.custom = CustomRecovery::Unconfirmed;
            continue;
        };
        if !present(&after, &plan.id) && !os.import(&plan.id) {
            result.custom = CustomRecovery::Unconfirmed;
        }
    }
    match os.read() {
        Some(p) => {
            result.windows_confirmed &= p.active_plan == BALANCED && present(&p, BALANCED);
            if !custom().all(|v| p.plans.contains(v)) {
                result.custom = CustomRecovery::Missing;
            }
        }
        None => {
            result.windows_confirmed = false;
            result.custom = CustomRecovery::Unconfirmed;
        }
    }
    State::Finished { result, backup }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openme_protocol::PowerPlan;
    use std::cell::{Cell, RefCell};
    const CUSTOM: &str = "a1234567-a123-1234-1234-123456789012";
    const OTHER: &str = "a1234567-a123-1234-1234-123456789013";
    fn plans() -> PowerSnapshot {
        PowerSnapshot::system(
            [BALANCED, CUSTOM, OTHER]
                .map(|s| PowerPlan {
                    id: s.into(),
                    name: s.into(),
                })
                .to_vec(),
            CUSTOM.into(),
            false,
        )
    }
    #[derive(Default)]
    struct Fake {
        fault: &'static str,
        resets: Cell<usize>,
        saved: bool,
        imports: RefCell<Vec<String>>,
    }
    impl Operations for Fake {
        fn read(&self) -> Option<PowerSnapshot> {
            let mut p = plans();
            if self.resets.get() > 0 {
                p.plans.retain(|v| {
                    v.id == BALANCED
                        || self.imports.borrow().contains(&v.id)
                        || (v.id == OTHER && self.fault == "retained")
                });
                if !matches!(self.fault, "active" | "combined") {
                    p.active_plan = BALANCED.into();
                }
            } else if self.saved && self.fault == "changed" {
                p.active_plan = BALANCED.into();
            }
            Some(p)
        }
        fn backup(&mut self, _: &PowerSnapshot) -> Option<String> {
            self.saved = true;
            (self.fault != "export").then(|| "backup".into())
        }
        fn reset(&self) -> ResetReport {
            assert!(self.saved);
            self.resets.set(self.resets.get() + 1);
            ResetReport {
                windows_confirmed: self.fault != "reset",
                oem: match self.fault {
                    "reset" => OemRecovery::NotAttempted,
                    "oem" | "oem-lost" => OemRecovery::Failed,
                    "missing" | "combined" => OemRecovery::NoPackage,
                    _ => OemRecovery::PackageApplied,
                },
            }
        }
        fn import(&self, id: &str) -> bool {
            if matches!(self.fault, "lost" | "combined" | "oem-lost") && id == CUSTOM {
                return false;
            }
            self.imports.borrow_mut().push(id.into());
            true
        }
    }
    #[test]
    fn q57_blocked_repair_survives_poll_and_is_joined_once() {
        let mut manager = Manager::new(PathBuf::new());
        let (tx, rx) = std::sync::mpsc::channel();
        manager.job = Some(std::thread::spawn(move || {
            rx.recv().unwrap();
            State::BackupFailed
        }));
        assert!(manager.running());
        assert_eq!(manager.request(None), State::Running);
        assert_eq!(
            manager.request(Some((Revision(1), plans()))),
            State::Running
        );
        tx.send(()).unwrap();
        assert_eq!(manager.join(), Some(State::BackupFailed));
        assert!(!manager.running());
        assert_eq!(manager.request(None), State::Idle);
    }
    #[test]
    fn q53_no_reset_on_stale_invalid_or_incomplete_backup() {
        for fault in ["export", "changed", "invalid"] {
            let mut f = Fake {
                fault,
                ..Default::default()
            };
            let mut p = plans();
            if fault == "invalid" {
                p.plans[0].id = "../plan".into();
            }
            assert_eq!(
                repair(&mut f, &p),
                if fault == "export" {
                    State::BackupFailed
                } else {
                    State::Stale
                }
            );
            assert_eq!(f.resets.get(), 0);
        }
    }
    #[test]
    fn q53_custom_recovery_even_on_partial_reset_and_oem_failure() {
        use CustomRecovery::{Confirmed, Missing};
        use OemRecovery::*;
        for (fault, windows_confirmed, custom, oem) in [
            ("", true, Confirmed, PackageApplied),
            ("lost", true, Missing, PackageApplied),
            ("retained", true, Confirmed, PackageApplied),
            ("active", false, Confirmed, PackageApplied),
            ("reset", false, Confirmed, NotAttempted),
            ("missing", true, Confirmed, NoPackage),
            ("oem", true, Confirmed, Failed),
            ("combined", false, Missing, NoPackage),
            ("oem-lost", true, Missing, Failed),
        ] {
            let outcome = RepairResult {
                windows_confirmed,
                custom,
                oem,
            };
            assert_eq!(outcome.complete(), matches!(fault, "" | "retained"));
            let mut f = Fake {
                fault,
                ..Default::default()
            };
            assert_eq!(
                repair(&mut f, &plans()),
                State::Finished {
                    result: outcome,
                    backup: "backup".into()
                }
            );
            assert_eq!(f.resets.get(), 1);
            let imported = f.imports.borrow();
            assert_eq!(imported.iter().any(|v| v == OTHER), fault != "retained");
            assert!(!imported.iter().any(|v| v == BALANCED));
        }
    }
}

//! The pinned resident_entry module owns the three handles as one lease.
//! This module consumes its result and never invokes enter or wakes a window.
use super::{boundary, HardwareAdapter};
use openme_protocol::Checked;
use openrevo_core::system::resident_entry::{ResidentEntry, ResidentKind, ResidentLease};

pub fn names(kind: ResidentKind) -> [&'static str; 3] {
    let _: fn(ResidentKind, bool) -> Result<ResidentEntry, _> = ResidentKind::enter;
    [
        match kind {
            ResidentKind::Candidate => r"Local\OpenRevo.RevoCore.ResidentCandidate",
            ResidentKind::Installed => r"Local\OpenRevo.RevoCore.Resident",
        },
        r"Local\OpenRevo.Native.InstalledPreview",
        r"Global\OpenRevo.RevoCore.HardwareOwner",
    ]
}

pub(super) struct Token {
    _lease: Option<ResidentLease>,
}
pub(super) type Owner = Gate<Token>;
#[cfg(test)]
pub(super) fn simulated() -> Owner {
    Gate(Some(Token { _lease: None }))
}
pub(super) struct Gate<T>(Option<T>);

impl<T> :efault for Gate<T> {
    fn default() -> Self {
        Self(None)
    }
}

enum Entry<T> {
    Acquired(T),
    AlreadyRunning,
    Blocked,
}

impl<T> Gate<T> {
    fn admit(result: Result<Entry<T>, i32>) -> Checked<Self> {
        match result {
            Ok(Entry::Acquired(lease)) => Ok(Self(Some(lease))),
            Ok(Entry::AlreadyRunning) => Err("already running"),
            Ok(Entry::Blocked) => Err("ownership blocked"),
            Err(_) => Err("ownership unavailable"),
        }
    }

    pub(super) fn with_lease<R>(&self, run: impl FnOnce(&T) -> Checked<R>) -> Checked<R> {
        run(self.0.as_ref().ok_or("device session not authorized")?)
    }

    fn release(&mut self) {
        drop(self.0.take());
    }
}

impl HardwareAdapter {
    // Preserve upstream errors as denial. No public token constructor.
    pub fn from_entry(result: Result<ResidentEntry, i32>) -> Checked<Self> {
        boundary(move || {
            let owner = Gate::admit(result.map(|entry| match entry {
                ResidentEntry::Acquired(lease) => Entry::Acquired(Token {
                    _lease: Some(lease),
                }),
                ResidentEntry::AlreadyRunning => Entry::AlreadyRunning,
                ResidentEntry::Blocked => Entry::Blocked,
            }))?;
            Ok(Self {
                owner,
                session: None,
            })
        })
    }

    /// A caller cannot substitute an unadmitted default adapter for the lease.
    pub fn while_owned<T>(&self, read: impl FnOnce() -> Checked<T>) -> Checked<T> {
        self.owner
            .with_lease(|_| boundary(std::panic::AssertUnwindSafe(read)))
    }
    pub fn release(&mut self) {
        // Also cover panic containment before dropping the only copy of the preimage.
        if self.owns_clocks() && self.restore_clocks(false).is_err() {
            eprintln!("频偏恢复未确认");
        }
        self.session = None;
        self.owner.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_live_lease_can_run() {
        let mut calls = 0;
        let mut state = 10;
        let mut run = |gate: &Gate<()>| {
            gate.with_lease(|_| {
                calls += 1;
                state += 1;
                Ok(())
            })
        };
        for result in [
            Ok(Entry::AlreadyRunning),
            Ok(Entry::Blocked),
            Err(5),
            Err(6),
            Err(-1),
        ] {
            assert!(Gate::admit(result).and_then(|g| run(&g)).is_err());
        }
        assert!(run(&Gate::default()).is_err());
        let mut gate = Gate::admit(Ok(Entry::Acquired(()))).unwrap();
        run(&gate).unwrap();
        gate.release();
        assert!(run(&gate).is_err());
        assert_eq!((calls, state), (1, 11));
    }

    #[test]
    fn upstream_denials_and_names_are_closed() {
        for result in [
            Ok(ResidentEntry::AlreadyRunning),
            Ok(ResidentEntry::Blocked),
            Err(5),
            Err(6),
        ] {
            assert!(HardwareAdapter::from_entry(result).is_err());
        }
        let a = names(ResidentKind::Candidate);
        let b = names(ResidentKind::Installed);
        assert_ne!(a[0], b[0]);
        assert_eq!(a[1..], b[1..]);
        // The input guard separately pins the complete source file by hash.
        let source = include_str!("../../../upstream/OpenRevo.Upstream/crates/openrevo-core/src/system/resident_entry.rs");
        for name in a.into_iter().chain(b) {
            assert!(source.contains(&format!("w!(r\"{name}\")")));
        }
    }
}

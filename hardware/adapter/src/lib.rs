//! Hardware host boundary. No ABI export or automatic device discovery.
#![forbid(unsafe_code)]
#[cfg(not(panic = "unwind"))]
compile_error!("the hardware boundary requires panic=unwind");

use openme_core_domain::Backend;
use openme_protocol::{strict_json as strict, Checked, Receipt, Request, Snapshot};
use openrevo_core::hal::HardwarePowerMode;
use std::panic::{catch_unwind, UnwindSafe};

// An upstream fallback vault must never pass the adapter build.
const _: () = assert!(openrevo_core::hal::vault::IS_PROPRIETARY_VAULT_LOADED);

pub mod board;
pub mod commands;
pub mod control;
pub mod driver;
pub mod ownership;
pub mod projection;
mod session;
pub mod storage;
pub use session::HardwareCore;

#[derive(Default)]
pub struct HardwareAdapter {
    // Drain per-session work before the resident lease is dropped, including unwind.
    session: Option<session::Engine>,
    owner: ownership::Owner,
}

fn power_mode(index: usize) -> Checked<HardwarePowerMode> {
    use HardwarePowerMode::*;
    match index {
        0 => Ok(Office),
        1 => Ok(Balance),
        2 => Ok(Turbo),
        3 => Ok(Custom),
        _ => Err("invalid mode"),
    }
}

// Rust-side containment only. Never rely on unwinding across a foreign frame.
// A future exported trampoline must map errors to a status inside that trampoline.
fn boundary<T>(f: impl FnOnce() -> Checked<T> + UnwindSafe) -> Checked<T> {
    match catch_unwind(f) {
        Ok(result) => result,
        Err(payload) => {
            // A foreign panic payload can itself panic in Drop.
            std::mem::forget(payload);
            Err("hardware boundary panic")
        }
    }
}

impl Backend for HardwareAdapter {
    fn refresh_turbo(&mut self, s: &mut Snapshot) -> Checked<()> {
        self.refresh_native_turbo(s)
    }
    fn sleep_office(&mut self, s: &Snapshot) -> Checked<()> {
        self.enter_sleep_office(s)
    }
    fn wake_mode(&mut self, s: &Snapshot) -> Checked<usize> {
        self.restore_wake(s)
    }
    fn return_mode_key(&mut self) {
        if let Some(engine) = self.session.as_mut() {
            let _ = self.owner.with_lease(|_| {
                boundary(std::panic::AssertUnwindSafe(|| {
                    engine.return_key();
                    Ok(())
                }))
            });
        }
    }
    fn owns_clocks(&self) -> bool {
        HardwareAdapter::owns_clocks(self)
    }
    fn storage(
        &mut self,
        op: openme_protocol::wire::StorageOp,
    ) -> openme_protocol::wire::StorageState {
        self.manage_storage(op)
    }
    fn native_plugins(
        &mut self,
        op: openme_protocol::wire::NativePluginOp,
    ) -> openme_protocol::wire::NativePluginState {
        self.manage_native_plugins(op)
    }
    fn restore_clocks(&mut self, allow_wake: bool) -> Checked<()> {
        HardwareAdapter::restore_clocks(self, allow_wake)
    }
    fn invalidate_color(&mut self) {
        self.invalidate_filter();
    }
    fn charge_deadline(&self) -> Option<std::time::Instant> {
        self.effect_deadline()
    }
    fn cancel_charge_effect(&mut self) {
        self.cancel_effect()
    }
    fn charge_state(&self) -> Option<openme_protocol::ChargeState> {
        self.observed_charge()
    }
    fn poll_charge_effect(
        &mut self,
        now: std::time::Instant,
    ) -> Checked<Option<openme_protocol::ChargeObservation>> {
        self.poll_effect(now)
    }
    fn sync_charge(&mut self) -> Checked<Option<u8>> {
        HardwareAdapter::sync_charge(self)
    }
    fn trial_deadline(&self) -> Option<std::time::Instant> {
        self.physical_deadline()
    }
    fn end_trial_early(&mut self, now: std::time::Instant) {
        self.shorten_trial(now)
    }
    fn evaluate_display(&mut self, low: bool) -> Checked<openme_core_domain::DisplayUpdate> {
        self.evaluate_rates(low)
    }
    fn authorize_gpu_read(&mut self) -> Checked<()> {
        self.while_owned(|| Ok(()))
    }
    fn authorize_display(&mut self) -> Checked<()> {
        self.display_ready()
    }
    fn revoke_panel(&mut self, s: &mut Snapshot) {
        if let Some(engine) = self.session.as_mut() {
            engine.clear_rgb(s);
        }
    }
    fn invalidate_tuning(&mut self, _s: &mut Snapshot) {
        if let Some(engine) = self.session.as_mut() {
            engine.clear_tuning();
        }
    }
    fn unplug_protect(&mut self) -> Checked<bool> {
        HardwareAdapter::unplug_protect(self)
    }
    fn brightness(&mut self) -> Checked<Option<i32>> {
        self.read_brightness().map(Some)
    }
    fn update_view(&mut self) -> Checked<Option<openme_protocol::UpdateView>> {
        use openme_protocol::{Scenario, Stage, UpdateView};
        Ok(Some(UpdateView {
            scenario: Scenario::Offline,
            sources: Scenario::Offline.sources(),
            stage: Stage::Unavailable,
            percent: 0,
        }))
    }
    fn display_trial(
        &mut self,
        r: &Request,
        s: &mut Snapshot,
        now: std::time::Instant,
    ) -> Option<Checked<Receipt>> {
        Some(self.execute_at(
            Request {
                command: r.command.clone(),
                revision: r.revision,
                request_id: r.request_id,
            },
            s,
            now,
        ))
    }
    fn board(
        &mut self,
        s: &Snapshot,
        fields: openme_protocol::Demand,
    ) -> Checked<openme_protocol::BoardValues> {
        self.sample_board(s, fields)
    }
    fn execute(&mut self, request: Request, snapshot: &mut Snapshot) -> Checked<Receipt> {
        self.execute_at(request, snapshot, std::time::Instant::now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openme_core_domain::SimHost;
    use openme_protocol::{Command, OperationLease, RequestId, Revision, SessionGeneration};

    #[test]
    fn mapping_is_explicit_and_out_of_range_is_rejected() {
        for i in 0..4 {
            assert_eq!(power_mode(i).unwrap() as usize, i + 1);
        }
        assert!(power_mode(4).is_err());
    }

    #[test]
    fn no_session_means_no_commit_or_receipt() {
        let lease = OperationLease {
            generation: SessionGeneration(1),
            serial: 1,
        };
        let mut s = SimHost::isolated(0, lease).unwrap().current().clone();
        let before = s.clone();
        for (revision, error) in [
            (Revision(0), "stale hardware request"),
            (s.revision, "device session not authorized"),
        ] {
            let req = Request {
                revision,
                request_id: RequestId(1),
                command: Command::Mode(2),
            };
            assert_eq!(
                HardwareAdapter::default().execute(req, &mut s).err(),
                Some(error)
            );
            assert_eq!(s, before);
        }
    }

    #[test]
    fn unwind_is_converted_inside_the_rust_frame() {
        assert_eq!(boundary(|| Ok(7)), Ok(7));
        assert_eq!(boundary::<()>(|| Err("denied")), Err("denied"));
        assert_eq!(
            boundary::<()>(|| panic!("test panic")),
            Err("hardware boundary panic")
        );
    }
}

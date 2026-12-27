//! The caller supplies monotonic milliseconds and simulated events only.
use super::*;
/// A tray page request survives attachment or an in-flight tray command.
/// Each host supplies its own readiness proof (paired frame or isolated pipe).
#[derive(Default)]
pub struct SettingsNavigation {
    pending: bool,
}
impl SettingsNavigation {
    pub fn request(&mut self, connecting: bool) -> Option<Activation> {
        if self.pending {
            return None;
        }
        self.pending = true;
        (!connecting).then_some(Activation::Full)
    }
    pub fn cancel(&mut self) {
        self.pending = false;
    }
    pub fn take(&mut self, ready: bool, tray_busy: bool) -> Option<Desktop> {
        if !ready || tray_busy || !self.pending {
            return None;
        }
        self.pending = false;
        Some(Desktop::Settings)
    }
}

#[test]
fn q59_settings_uses_one_wake_and_one_delivery_per_request() {
    for connecting in [true, false] {
        let mut nav = SettingsNavigation::default();
        assert_eq!(
            nav.request(connecting),
            (!connecting).then_some(Activation::Full)
        );
        assert!(nav.request(false).is_none());
        assert!(nav.take(false, false).is_none());
        assert!(nav.take(true, true).is_none());
        assert!(matches!(nav.take(true, false), Some(Desktop::Settings)));
        assert!(nav.take(true, false).is_none());
        assert_eq!(nav.request(false), Some(Activation::Full));
        nav.cancel();
        assert!(nav.take(true, false).is_none());
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Press {
    Queued,
    Coalesced,
    Debounced,
    Obsolete,
}
#[derive(Default)]
pub struct ModeKey {
    generation: u64,
    pending: Option<u64>,
    last: Option<u64>,
    recovered: bool,
    stopped: bool,
}
impl ModeKey {
    pub fn clear_pending(&mut self) {
        self.pending = None;
        self.last = None;
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn listener_failed(&mut self, generation: u64) -> bool {
        if generation != self.generation || self.stopped {
            return false;
        }
        self.pending = None;
        self.generation += 1;
        self.last = None;
        self.stopped = self.recovered;
        self.recovered = true;
        !self.stopped
    }
    pub fn press(&mut self, generation: u64, now: u64) -> Press {
        if generation != self.generation || self.stopped {
            return Press::Obsolete;
        }
        if self.pending.is_some_and(|at| now.saturating_sub(at) < 2000) {
            return Press::Coalesced;
        }
        if self.last.is_some_and(|at| now.saturating_sub(at) < 500) {
            return Press::Debounced;
        }
        self.last = Some(now);
        self.pending = Some(now);
        Press::Queued
    }
    pub fn take(
        &mut self,
        generation: u64,
        now: u64,
        current: usize,
        available: [bool; 3],
    ) -> Option<Quick> {
        if generation != self.generation || now.checked_sub(self.pending.take()?)? >= 2000 {
            return None;
        }
        if current == openme_model::MODE_UNKNOWN {
            return None;
        }
        let first = if current >= 3 { 0 } else { (current + 1) % 3 };
        (0..3)
            .map(|i| (i + first) % 3)
            .find(|&i| available[i] && i != current)
            .map(Quick::Mode)
    }
}
#[derive(Clone, Copy, Debug)]
pub enum PowerEvent {
    Sleep,
    Resume,
    Unplug,
    Plug,
}
#[derive(Default)]
pub struct Policy {
    pub sleep_office: bool,
    pub allow_high: bool,
    pub restore_ac: bool,
    restore: Option<usize>,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Settlement {
    Unchanged,
    Confirmed(usize),
    SaveFailed(usize),
    Unconfirmed,
}
impl Policy {
    // Record a restore point only for a confirmed protective transition.
    // Never overwrite a subsequent manual mode choice or infer a successful readback.
    pub fn handle(
        &mut self,
        event: PowerEvent,
        current: usize,
        apply: impl FnOnce(usize) -> (Option<usize>, bool),
    ) -> Settlement {
        if current == openme_model::MODE_UNKNOWN {
            self.restore = None;
            return Settlement::Unchanged;
        }
        let target = match event {
            PowerEvent::Sleep if self.sleep_office && current != 0 => 0,
            // A confirmed custom mode is never replayed on battery. It must
            // return to balanced mode even when the general high-power
            // preference is enabled.
            PowerEvent::Unplug if current == 3 || (current >= 2 && !self.allow_high) => 1,
            PowerEvent::Plug if current == 1 && self.restore_ac && self.restore.is_some() => {
                self.restore.unwrap()
            }
            PowerEvent::Plug => {
                self.restore = None;
                return Settlement::Unchanged;
            }
            _ => return Settlement::Unchanged,
        };
        let (observed, saved) = apply(target);
        if observed != Some(target) {
            return Settlement::Unconfirmed;
        }
        self.restore = if matches!(event, PowerEvent::Unplug) && self.restore_ac && current != 3 {
            Some(current)
        } else {
            None
        };
        if saved {
            Settlement::Confirmed(target)
        } else {
            Settlement::SaveFailed(target)
        }
    }
}
impl SimHost {
    // No panel lease: use the same admission lane and backend without consuming UI request IDs.
    pub fn idle_action(&mut self, action: Quick) -> Checked<Receipt> {
        if self.last.0 != 0
            || self.sampling().is_some()
            || self.ticket().is_some()
            || self.barrier.closed
            || self.barrier.draining.is_some()
        {
            return Err("panel not idle");
        }
        let command = action.command(&self.snapshot)?;
        let _guard = self.admission.enter(self.admission.reserve()?)?;
        let result = self.backend.execute(
            Request {
                request_id: RequestId(1),
                revision: self.snapshot.revision,
                command,
            },
            &mut self.snapshot,
        )?;
        if !self.snapshot.valid() || !self.snapshot.book.valid() {
            return Err("invalid resident result");
        }
        Ok(result)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn single_slot_debounce_expiry_and_generation() {
        let mut k = ModeKey::default();
        assert_eq!(k.press(0, 0), Press::Queued);
        assert_eq!(k.press(0, 499), Press::Coalesced);
        assert!(matches!(
            k.take(0, 499, 0, [true, false, true]),
            Some(Quick::Mode(2))
        ));
        assert_eq!(k.press(0, 499), Press::Debounced);
        assert_eq!(k.press(0, 500), Press::Queued);
        assert!(k.take(0, 2500, 0, [true; 3]).is_none());
        k.press(0, 2500);
        assert!(k.listener_failed(0));
        assert!(k.take(1, 2501, 0, [true; 3]).is_none());
        assert_eq!(k.press(0, 3000), Press::Obsolete);
        k.press(1, 3000);
        assert!(matches!(
            k.take(1, 4999, 2, [true; 3]),
            Some(Quick::Mode(0))
        ));
        assert!(!k.listener_failed(1));
        assert_eq!(k.press(2, 5000), Press::Obsolete);
    }
    #[test]
    fn simulated_ac_policy_requires_readback_and_separates_save() {
        use PowerEvent::*;
        use Settlement::*;
        let mut p = Policy::default();
        let yes = |n| (Some(n), true);
        assert_eq!(p.handle(Sleep, 2, yes), Unchanged);
        p.sleep_office = true;
        assert_eq!(p.handle(Sleep, 2, yes), Confirmed(0));
        assert_eq!(p.handle(Unplug, 2, yes), Confirmed(1));
        assert_eq!(p.handle(Plug, 1, yes), Unchanged);
        p.allow_high = true;
        assert_eq!(p.handle(Unplug, 2, yes), Unchanged);
        p.allow_high = false;
        p.restore_ac = true;
        assert_eq!(p.handle(Unplug, 2, |_| (None, false)), Unconfirmed);
        assert_eq!(p.handle(Plug, 1, yes), Unchanged);
        assert_eq!(p.handle(Unplug, 2, |n| (Some(n), false)), SaveFailed(1));
        assert_eq!(p.handle(Plug, 1, |_| (Some(1), true)), Unconfirmed);
        assert_eq!(p.handle(Plug, 1, yes), Confirmed(2));
        assert_eq!(p.handle(Unplug, 3, yes), Confirmed(1));
        assert_eq!(p.handle(Plug, 0, yes), Unchanged);
        assert_eq!(p.handle(Plug, 1, yes), Unchanged);
    }
    #[test]
    fn tray_uses_current_readback_and_rejects_stale_actions() {
        let mut h = SimHost::hot_switch(
            OperationLease {
                generation: SessionGeneration(1),
                serial: 1,
            },
            true,
        )
        .unwrap();
        let s = h.current();
        let gpu = Quick::Gpu {
            target: 0,
            expected: s.gpu,
            running: s.prefs.running_gpu,
            epoch: s.switching.epoch,
        };
        assert!(h.idle_action(gpu).unwrap().outcome.accepted());
        assert!(h.idle_action(gpu).is_err());
        h.idle_action(Quick::Toggle(6, false)).unwrap();
        assert!(h.idle_action(Quick::Toggle(6, false)).is_err());
        assert!(h.idle_action(Quick::Mode(3)).is_err());
        assert_eq!(h.last_id(), RequestId(0));
    }
}

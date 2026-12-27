//! A reservation can be abandoned. Entry transfers responsibility to the actor.
use openme_protocol::Checked;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard},
};

pub const CAPACITY: usize = 64;
#[derive(Default)]
struct State {
    next: u64,
    waiting: VecDeque<u64>,
    closing: bool,
    running: bool,
}
#[derive(Clone, Default)]
pub struct Admission(Arc<Mutex<State>>);
#[must_use]
pub struct Ticket {
    gate: Admission,
    id: u64,
}
#[must_use]
pub struct Accepted(Admission);
impl Admission {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn reserve(&self) -> Checked<Ticket> {
        let mut state = self.state();
        if state.closing || state.waiting.len() >= CAPACITY {
            return Err("admission closed or full");
        }
        let id = state.next.checked_add(1).ok_or("ticket exhausted")?;
        state.next = id;
        state.waiting.push_back(id);
        Ok(Ticket {
            gate: self.clone(),
            id,
        })
    }
    pub fn enter(&self, ticket: Ticket) -> Checked<Accepted> {
        if !Arc::ptr_eq(&self.0, &ticket.gate.0) {
            return Err("foreign ticket");
        }
        let mut state = self.state();
        if state.closing || state.running || state.waiting.front() != Some(&ticket.id) {
            return Err("ticket expired or out of order");
        }
        state.waiting.pop_front();
        state.running = true;
        Ok(Accepted(self.clone()))
    }
    pub fn stop(&self) {
        let mut state = self.state();
        state.closing = true;
        // The high-water mark never resets. A late drop cannot retire a new reservation.
        state.waiting.clear();
    }
    pub fn resume(&self) -> Checked<()> {
        let mut state = self.state();
        if state.running {
            return Err("settlement still active");
        }
        state.closing = false;
        Ok(())
    }
}
impl Drop for Ticket {
    fn drop(&mut self) {
        self.gate.state().waiting.retain(|id| *id != self.id);
    }
}
impl Drop for Accepted {
    fn drop(&mut self) {
        self.0.state().running = false;
    }
}
#[test]
fn capacity_fifo_cancellation_and_reopen() {
    let gate = Admission::default();
    let mut tickets: VecDeque<_> = (0..64).map(|_| gate.reserve().unwrap()).collect();
    assert!(gate.reserve().is_err());
    drop(tickets.pop_front());
    let stale = gate.reserve().unwrap();
    assert!(gate.enter(tickets.pop_back().unwrap()).is_err());
    let active = gate.enter(tickets.pop_front().unwrap()).unwrap();
    gate.stop();
    assert!(gate.reserve().is_err());
    assert!(gate.resume().is_err());
    drop(active);
    gate.resume().unwrap();
    let fresh = gate.reserve().unwrap();
    assert!(gate.enter(stale).is_err());
    drop(tickets);
    assert!(gate.enter(fresh).is_ok());
}

#[test]
fn ticket_counter_exhaustion_and_active_settlement_fail_closed() {
    use openme_protocol::DomainError;
    let gate = Admission::default();
    let active = gate.enter(gate.reserve().unwrap()).unwrap();
    gate.stop();
    assert_eq!(
        gate.resume().map_err(DomainError::from),
        Err(DomainError::Fatal("settlement still active"))
    );
    drop(active);
    gate.resume().unwrap();
    gate.state().next = u64::MAX;
    assert!(matches!(
        gate.reserve().map_err(DomainError::from),
        Err(DomainError::Fatal("ticket exhausted"))
    ));
}

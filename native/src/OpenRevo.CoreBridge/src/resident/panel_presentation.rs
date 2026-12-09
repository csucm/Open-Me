//! UI-only ownership. No device state, transport or command queue lives here.
use std::collections::BTreeMap;

pub const FULL_KEEP_ALIVE_MS: u64 = 15_000;
const PREPARE_TIMEOUT_MS: u64 = 15_000;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Role { Mini = 1, Full = 2 }
impl Role {
    pub fn for_target(target: u32, compact: bool) -> Self {
        if target == 1 || target == 0 && compact { Self::Mini } else { Self::Full }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Phase { Preparing = 1, Active, Yielding, Parked, Retiring }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub role: Role, pub phase: Phase, pub epoch: i64, pub lease: i64, pub target: u32,
}
#[derive(Clone)]
struct Peer { view: View, ready: bool, deadline: Option<u64> }
#[derive(Clone)]
struct Transfer { epoch: i64, destination: u32, deadline: u64, source_target: Option<u32> }
#[derive(Clone, Default)]
pub struct Presentation {
    peers: BTreeMap<u32, Peer>, active: Option<u32>, transfer: Option<Transfer>, sequence: i64, lease: i64,
}
impl Presentation {
    pub fn view(&self, pid: u32) -> Option<View> { self.peers.get(&pid).map(|p| p.view) }
    pub fn active(&self) -> Option<u32> { self.active }
    pub fn reusable(&self, role: Role) -> Option<u32> {
        self.peers.iter().find(|(_, p)| p.view.role == role && p.view.phase != Phase::Retiring).map(|(id, _)| *id)
    }
    pub fn accepts(&self, pid: u32, lease: i64) -> bool {
        self.active == Some(pid) && self.view(pid).is_some_and(|v|
            matches!(v.phase, Phase::Active | Phase::Yielding) && v.lease == lease && lease > 0)
    }
    fn next_epoch(&mut self) -> Result<i64, &'static str> {
        self.sequence = self.sequence.checked_add(1).ok_or("UI交接序号耗尽")?;
        Ok(self.sequence)
    }
    fn cancel_transfer(&mut self, now: u64) {
        if let Some(old) = self.transfer.take() {
            if let Some(source) = self.active.and_then(|pid|self.peers.get_mut(&pid)) {
                if let Some(target) = old.source_target { source.view.target = target; }
            }
            if let Some(peer) = self.peers.get_mut(&old.destination) {
                peer.view.lease = 0;
                peer.view.phase = if peer.ready && peer.view.role == Role::Full { Phase::Parked } else { Phase::Retiring };
                peer.deadline = (peer.view.phase == Phase::Parked).then_some(now.saturating_add(FULL_KEEP_ALIVE_MS));
            }
        }
        if let Some(peer) = self.active.and_then(|pid| self.peers.get_mut(&pid)) {
            peer.view.phase = Phase::Active;
        }
    }
    pub fn request(&mut self, pid: u32, role: Role, target: u32, now: u64) -> Result<(), &'static str> {
        if target > 4 || self.view(pid).is_some_and(|v| v.role != role || v.phase == Phase::Retiring) {
            return Err("UI交接目标无效");
        }
        let epoch = self.next_epoch()?;
        self.cancel_transfer(now);
        if self.active == Some(pid) {
            let peer = self.peers.get_mut(&pid).ok_or("缺少活动UI")?;
            peer.view.epoch = epoch; peer.view.target = target;
            return Ok(());
        }
        let peer = self.peers.entry(pid).or_insert(Peer {
            view: View { role, phase: Phase::Preparing, epoch, lease: 0, target }, ready: false, deadline: None,
        });
        peer.view = View { role, phase: Phase::Preparing, epoch, lease: 0, target };
        peer.ready = false; peer.deadline = None;
        self.transfer = Some(Transfer { epoch, destination: pid, deadline: now.saturating_add(PREPARE_TIMEOUT_MS),
            source_target: self.active.and_then(|id|self.view(id)).map(|v|v.target) });
        Ok(())
    }
    fn grant(&mut self, now: u64) -> Result<Option<u32>, &'static str> {
        let next_lease = self.lease.checked_add(1).ok_or("UI活动租约耗尽")?;
        let transfer = self.transfer.take().ok_or("没有待交接UI")?;
        let old = self.active;
        if let Some(source) = old.and_then(|pid| self.peers.get_mut(&pid)) {
            source.view.phase = if source.view.role == Role::Full { Phase::Parked } else { Phase::Retiring };
            source.view.lease = 0;
            source.deadline = (source.view.role == Role::Full).then_some(now.saturating_add(FULL_KEEP_ALIVE_MS));
        }
        let target = self.peers.get_mut(&transfer.destination).ok_or("目标UI已退出")?;
        target.view.phase = Phase::Active; target.view.epoch = transfer.epoch; target.view.lease = next_lease;
        target.deadline = None;
        self.lease = next_lease; self.active = Some(transfer.destination);
        Ok(old)
    }
    // Caller holds the ownership lock through resource release before publishing
    // the new grant, so old teardown cannot clear a destination's demand.
    pub fn ready(&mut self, pid: u32, epoch: i64, now: u64) -> Result<Option<u32>, &'static str> {
        let transfer = self.transfer.as_ref().ok_or("没有待准备UI")?;
        if transfer.destination != pid || transfer.epoch != epoch || now >= transfer.deadline { return Err("UI首帧确认已过期"); }
        self.peers.get_mut(&pid).ok_or("目标UI不存在")?.ready = true;
        let target = self.view(pid).ok_or("目标UI不存在")?.target;
        if let Some(source) = self.active.and_then(|id| self.peers.get_mut(&id)) {
            source.view.phase = Phase::Yielding; source.view.epoch = epoch; source.view.target = target;
            Ok(None)
        } else { self.grant(now) }
    }
    pub fn yielded(&mut self, pid: u32, epoch: i64, now: u64) -> Result<Option<u32>, &'static str> {
        let transfer = self.transfer.as_ref().ok_or("没有待完成交接")?;
        if self.active != Some(pid) || transfer.epoch != epoch || now >= transfer.deadline ||
            !self.view(pid).is_some_and(|v| v.phase == Phase::Yielding && v.epoch == epoch) ||
            !self.peers.get(&transfer.destination).is_some_and(|p| p.ready) { return Err("UI交接确认已过期"); }
        self.grant(now)
    }
    pub fn remove(&mut self, pid: u32, now: u64) -> bool {
        let was_active = self.active == Some(pid);
        self.peers.remove(&pid);
        if was_active { self.active = None; }
        if self.transfer.as_ref().is_some_and(|t| t.destination == pid) {
            self.cancel_transfer(now);
        } else if was_active && self.transfer.as_ref().is_some_and(|t| self.peers.get(&t.destination).is_some_and(|p| p.ready)) {
            let _ = self.grant(now);
        }
        was_active
    }
    pub fn expire(&mut self, now: u64) {
        if self.transfer.as_ref().is_some_and(|t| now >= t.deadline) { self.cancel_transfer(now); }
        for peer in self.peers.values_mut() {
            if peer.view.phase == Phase::Parked && peer.deadline.is_some_and(|d| now >= d) {
                peer.view.phase = Phase::Retiring; peer.deadline = None;
            }
        }
    }
    pub fn next_deadline(&self) -> Option<u64> {
        self.transfer.iter().map(|t| t.deadline).chain(self.peers.values().filter_map(|p| p.deadline)).min()
    }
    pub fn stop(&mut self) {
        self.transfer = None; self.active = None;
        for peer in self.peers.values_mut() { peer.view.phase = Phase::Retiring; peer.view.lease = 0; peer.deadline = None; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn active_full() -> Presentation {
        let mut state = Presentation::default(); state.request(10, Role::Full, 2, 0).unwrap();
        state.ready(10, 1, 1).unwrap(); assert!(state.accepts(10, 1)); state
    }
    #[test]
    fn full_survives_exactly_fifteen_seconds_after_grant_and_reopen_cancels_retirement() {
        let mut s = active_full(); s.request(20, Role::Mini, 1, 5).unwrap();
        s.ready(20, 2, 6).unwrap(); assert!(s.accepts(10, 1)); assert!(!s.accepts(20, 1));
        assert_eq!(s.yielded(10, 2, 10).unwrap(), Some(10)); assert!(s.accepts(20, 2));
        assert!(!s.accepts(10, 1)); s.expire(15_009); assert_eq!(s.view(10).unwrap().phase, Phase::Parked);
        s.request(10, Role::Full, 2, 15_009).unwrap(); s.ready(10, 3, 15_009).unwrap();
        s.yielded(20, 3, 15_009).unwrap(); s.expire(15_010); assert!(s.accepts(10, 3));
        assert_eq!(s.view(20).unwrap().phase, Phase::Retiring);
    }
    #[test]
    fn expiry_is_measured_from_completed_handoff() {
        let mut s = active_full(); s.request(20, Role::Mini, 1, 0).unwrap(); s.ready(20, 2, 1).unwrap();
        s.yielded(10, 2, 500).unwrap(); s.expire(15_499); assert_eq!(s.view(10).unwrap().phase, Phase::Parked);
        s.expire(15_500); assert_eq!(s.view(10).unwrap().phase, Phase::Retiring); assert!(s.accepts(20, 2));
    }
    #[test]
    fn reversal_and_late_ready_never_transfer_ownership() {
        let mut s = active_full(); s.request(20, Role::Mini, 1, 2).unwrap(); s.ready(20, 2, 3).unwrap();
        s.request(10, Role::Full, 2, 4).unwrap(); assert!(s.yielded(10, 2, 5).is_err());
        assert!(s.ready(20, 2, 5).is_err()); assert!(s.accepts(10, 1)); assert!(!s.accepts(20, 2));
    }
    #[test]
    fn failed_destination_and_late_reader_cleanup_preserve_active_owner() {
        let mut s = active_full(); s.request(20, Role::Mini, 1, 2).unwrap(); s.remove(20, 3);
        assert!(s.accepts(10, 1)); s.request(30, Role::Mini, 1, 4).unwrap(); s.ready(30, 3, 5).unwrap();
        s.yielded(10, 3, 6).unwrap(); assert!(!s.remove(10, 7)); assert!(s.accepts(30, 2));
    }
    #[test]
    fn preparation_timeout_restores_source_and_stale_ack_is_rejected() {
        let mut s = active_full(); s.request(20, Role::Mini, 1, 2).unwrap(); s.ready(20, 2, 3).unwrap();
        s.expire(15_002); assert!(s.accepts(10, 1)); assert!(s.yielded(10, 2, 15_003).is_err());
        assert_eq!(s.view(10).unwrap().target,2);
    }
    #[test]
    fn tray_detach_retires_all_frontends_and_invalidates_every_lease() {
        let mut s=active_full(); s.request(20,Role::Mini,1,1).unwrap(); s.ready(20,2,2).unwrap();
        s.yielded(10,2,3).unwrap(); s.stop();
        assert!(!s.accepts(20,2)); assert_eq!(s.view(10).unwrap().phase,Phase::Retiring);
        assert_eq!(s.view(20).unwrap().phase,Phase::Retiring); assert_eq!(s.next_deadline(),None);
    }
}

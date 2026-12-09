//! Opt-in VisualBoundary1 presentation owner. Pure short steps only: no pipe,
//! process/window calls, actor dispatch, close_views, waits or thread joins.
use super::visual_transition_math as math;
use crate::{transport_contract as contract, visual_contract as vc};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex},
};

pub const FULL_KEEP_ALIVE_MS: u64 = 15_000;
pub const PREPARE_TIMEOUT_MS: u64 = 15_000;
pub const CONTROL_CAPACITY: usize = 8;
pub type Error = &'static str;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Role {
    Mini = 1,
    Full = 2,
}
impl Role {
    pub fn for_target(target: u32, compact: bool) -> Self {
        if target == 1 || target == 0 && compact {
            Self::Mini
        } else {
            Self::Full
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Phase {
    Preparing = 1,
    Active,
    Yielding,
    Parked,
    Retiring,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub role: Role,
    pub phase: Phase,
    pub epoch: i64,
    pub lease: i64,
    pub target: u32,
}
#[derive(Clone)]
pub struct Bounded<T>(VecDeque<T>);
impl<T> Default for Bounded<T> {
    fn default() -> Self {
        Self(VecDeque::new())
    }
}
impl<T> Bounded<T> {
    pub fn push(&mut self, item: T) -> Result<(), Error> {
        if self.0.len() >= CONTROL_CAPACITY {
            return Err("视觉边界队列已满");
        }
        self.0.push_back(item);
        Ok(())
    }
    pub fn pop(&mut self) -> Option<T> {
        self.0.pop_front()
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn room(&self, count: usize) -> bool {
        self.0.len().saturating_add(count) <= CONTROL_CAPACITY
    }
}
#[derive(Clone)]
pub struct Context {
    pub seq: i64,
    pub epoch: i64,
    pub snapshot: Arc<Value>,
    pub draft: Arc<contract::PanelDraft>,
    draft_bytes: Arc<[u8]>,
    key: Arc<[u8]>,
}
impl Context {
    pub fn new(
        seq: i64,
        epoch: i64,
        target: u32,
        snapshot: Arc<Value>,
        draft: Arc<contract::PanelDraft>,
    ) -> Result<Arc<Self>, Error> {
        let draft_bytes: Arc<[u8]> = serde_json::to_vec(&*draft)
            .map_err(|_| "草稿序列化失败")?
            .into();
        // Only the finite static preparation dependencies from frozen N2.2.
        // Telemetry, Hertz/Rates/Brightness and Motion alone do not replace C2.
        let display = &snapshot["Display"];
        let osd = &snapshot["Osd"]["Appearance"];
        let key = json!({
            "Target":target, "Theme":snapshot["Theme"], "PreferenceTheme":snapshot["Preferences"]["Theme"],
            "Layouts":snapshot["Layouts"], "Ready":snapshot["Ready"], "Active":snapshot["Active"],
            "Display":[&display["Active"],&display["Width"],&display["Height"],&display["Device"],&display["Panel"]],
            "Osd":if !draft.compact&&target!=3&&target!=4&&draft.view.as_ref().is_some_and(|v|v.page=="osdsettings"){
                json!([&osd["Theme"],&osd["Scale"],&osd["Position"]])
            }else{Value::Null}
        });
        let key = serde_json::to_vec(&key)
            .map_err(|_| "准备键序列化失败")?
            .into();
        Ok(Arc::new(Self {
            seq,
            epoch,
            snapshot,
            draft,
            draft_bytes,
            key,
        }))
    }
    fn same_key(&self, other: &Self) -> bool {
        self.key == other.key && self.draft_bytes == other.draft_bytes
    }
    pub fn revision(&self) -> u64 {
        self.snapshot["Revision"].as_u64().unwrap_or(0)
    }
}
#[derive(Clone)]
pub enum Outbound {
    Atomic(Arc<Value>),
    PreparationEcho(Arc<Value>),
    Context(Arc<Context>),
    Snapshot(Arc<Value>),
    Result(Arc<Value>),
    Other(Arc<Value>),
}
impl Bounded<Outbound> {
    fn push_preparation_echo(&mut self, frame: Arc<Value>) -> Result<(), Error> {
        if let Some(Outbound::PreparationEcho(previous)) = self.0.back_mut() {
            // The latest binding subsumes an older unsent geometry or prepared
            // echo. Context, Result and transition frames are ordering barriers.
            let old_reason = previous["Visual"]["Reason"].as_i64();
            let new_reason = frame["Visual"]["Reason"].as_i64();
            if previous["Presentation"] == frame["Presentation"]
                && previous["RegistrationId"] == frame["RegistrationId"]
                && (old_reason == new_reason || matches!((old_reason, new_reason),
                    (Some(1 | 10), Some(1 | 10))))
            {
                *previous = frame;
                return Ok(());
            }
        }
        self.push(Outbound::PreparationEcho(frame))
    }
}
#[derive(Clone)]
struct Registration {
    id: i64,
    initial: Arc<vc::RegisterWindowBody>,
    geometry: vc::Geometry,
    motion: bool,
    clock_ok: bool,
    clock_reason: i32,
    prepared_geometry: i64,
    prepared_context: i64,
}
#[derive(Clone)]
struct Peer {
    view: View,
    generation: i64,
    connected: bool,
    closing: bool,
    state_seq: i64,
    context: Option<Arc<Context>>,
    registration: Option<Registration>,
    ready_once: bool,
    source_settled: bool,
    deadline: Option<u64>,
    keep_alive: Option<u64>,
    last_control: i64,
    last_body: Arc<[u8]>,
    inbox: Bounded<(vc::VisualControl, Arc<[u8]>)>,
    outbox: Bounded<Outbound>,
    terminal: Option<(i64, i64)>,
    last_render: i64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    InitialPrepared,
    SourceYielded,
    FinalPrepared,
    Reserved,
    Admitting,
    Committed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdmissionKey {
    pub epoch: i64,
    pub source: Option<(u32, i64)>,
    pub destination: (u32, i64),
}
#[derive(Clone)]
struct Transfer {
    key: AdmissionKey,
    stage: Stage,
    deadline: u64,
    deadline_fired: bool,
    staged: Option<Arc<contract::PanelDraft>>,
    release_argument: Option<Option<bool>>,
    release_done: bool,
    source_lost: bool,
    yielded_result: Option<i64>,
    result_written: bool,
}
#[derive(Clone, Copy)]
struct RestoredSource {
    pid: u32,
    generation: i64,
    state_seq: i64,
}
#[derive(Clone)]
struct Motion {
    edge: Arc<Value>,
    epoch: i64,
    full: u32,
    mini: u32,
    deadline: i64,
    ended_full: bool,
    ended_mini: bool,
}
#[derive(Clone, Copy)]
pub struct DrainingMini {
    pub pid: u32,
    pub generation: i64,
    pub epoch: i64,
    pub render: i64,
    pub deadline: i64,
    pub terminal_reported: bool,
    pub deadline_fired: bool,
}
#[derive(Clone, Copy)]
pub struct Intent {
    pub target: u32,
    pub accepted_business: bool,
    pub qpc: i64,
}
#[derive(Clone, Default)]
pub struct Presentation {
    peers: BTreeMap<u32, Peer>,
    active: Option<u32>,
    transfer: Option<Transfer>,
    sequence: i64,
    lease: i64,
    generation: i64,
    registration: i64,
    render: i64,
    qpc: i64,
    frequency: i64,
    motion: Option<Motion>,
    draining: Option<DrainingMini>,
    pending: Option<Intent>,
    stopping: bool,
    pivot: Option<f64>,
    clock_ms: u64,
    cleanup: Option<(u32, i64)>,
    restored_draft: Option<Arc<contract::PanelDraft>>,
    intent_result: Option<(u32, i64)>,
    detaching: bool,
}
fn increment(value: &mut i64) -> Result<i64, Error> {
    *value = value.checked_add(1).ok_or("视觉序号耗尽")?;
    Ok(*value)
}
fn same_geometry(a: &vc::Geometry, b: &vc::Geometry) -> bool {
    let mut a = a.clone();
    a.geometry_seq = b.geometry_seq;
    serde_json::to_vec(&a).ok() == serde_json::to_vec(b).ok()
}
fn clock_reason(observed: i64, now: i64, frequency: i64) -> i32 {
    match math::clock(observed, now, frequency, i64::MAX) {
        "Valid" => 0,
        "ClockFuture" => 12,
        "ClockStale" => 13,
        _ => 11,
    }
}
fn motion_progress(m: &Motion, now: i64, frequency: i64) -> Option<f64> {
    let start = m.edge["StartProgress"].as_f64()?;
    if m.edge["Mode"] == 2 {
        Some(start)
    } else {
        math::progress(
            start,
            m.edge["TargetMini"].as_bool()?,
            m.edge["QpcStart"].as_i64()?,
            now,
            frequency,
            m.edge["Rate"].as_f64()?,
        )
    }
}
impl Presentation {
    pub fn stamp(&mut self, qpc: i64, frequency: i64) -> Result<(), Error> {
        if qpc < 0 || frequency <= 0 {
            return Err("机器QPC无效");
        }
        self.qpc = qpc;
        self.frequency = frequency;
        Ok(())
    }
    pub fn view(&self, pid: u32) -> Option<View> {
        self.peers.get(&pid).map(|p| p.view)
    }
    #[cfg(test)]
    pub fn pre_t1_probe(&self, pid: u32) -> Value {
        let p = self.peers.get(&pid).unwrap();
        json!({"deadline":p.deadline,"keep_alive":p.keep_alive,"source_settled":p.source_settled,
            "prepared_context":p.registration.as_ref().map(|r|r.prepared_context),
            "prepared_geometry":p.registration.as_ref().map(|r|r.prepared_geometry),
            "transfer":self.transfer.as_ref().map(|t|json!({"epoch":t.key.epoch,"deadline":t.deadline,
                "stage":format!("{:?}",t.stage),"result_written":t.result_written}))})
    }
    pub fn active(&self) -> Option<u32> {
        self.active
    }
    pub fn generation(&self, pid: u32) -> Option<i64> {
        self.peers.get(&pid).map(|p| p.generation)
    }
    pub fn accepts(&self, pid: u32, lease: i64) -> bool {
        self.active == Some(pid)
            && self.peers.get(&pid).is_some_and(|p| {
                !p.closing
                    && !p.source_settled
                    && p.view.lease == lease
                    && lease > 0
                    && matches!(p.view.phase, Phase::Active | Phase::Yielding)
            })
    }
    pub fn reusable(&self, role: Role) -> Option<u32> {
        self.peers
            .iter()
            .find(|(_, p)| !p.closing && p.view.role == role && p.view.phase != Phase::Retiring)
            .map(|(id, _)| *id)
    }
    pub fn is_admitting(&self) -> bool {
        self.detaching
            || self.cleanup.is_some()
            || self
                .transfer
                .as_ref()
                .is_some_and(|t| t.stage == Stage::Admitting || t.release_done)
    }
    pub fn queue_intent(&mut self, target: u32, business: bool) -> Result<(), Error> {
        if target > 4 {
            return Err("UI目标无效");
        }
        if self.pending.is_some_and(|p| p.accepted_business) {
            return Err("已受理UI目标尚待完成");
        }
        if let Some(m) = self.motion.as_ref() {
            if self.qpc < m.deadline {
                self.pivot = motion_progress(m, self.qpc, self.frequency);
            }
        }
        self.pending = Some(Intent {
            target,
            accepted_business: business,
            qpc: self.qpc,
        });
        Ok(())
    }
    pub fn take_intent(&mut self) -> Option<Intent> {
        if self.is_admitting() || self.intent_result.is_some() {
            None
        } else {
            self.pending.take()
        }
    }
    pub fn bind_intent_result(&mut self, pid: u32, id: i64) {
        self.intent_result = Some((pid, id));
    }
    pub fn endpoint(&self) -> i32 {
        if self
            .active
            .and_then(|id| self.view(id))
            .is_some_and(|v| v.role == Role::Mini)
        {
            1
        } else {
            0
        }
    }
    pub fn transfer_target_compact(&self) -> Option<bool> {
        Some(self.view(self.transfer.as_ref()?.key.destination.0)?.role == Role::Mini)
    }
    pub fn request(&mut self, pid: u32, role: Role, target: u32, now: u64) -> Result<(), Error> {
        if self.stopping
            || target > 4
            || self
                .view(pid)
                .is_some_and(|v| v.role != role || v.phase == Phase::Retiring)
        {
            return Err("UI交接目标无效");
        }
        if self.is_admitting() {
            return self.queue_intent(target, false);
        }
        let replacing = self.generation(pid).map(|generation| (pid, generation));
        let (restored, cancelled) = self.cancel_reserved_replacing(now, replacing);
        let result = cancelled.and_then(|()| self.request_target(pid, role, target, now));
        self.publish_restored_source(restored);
        result
    }
    fn request_target(&mut self, pid: u32, role: Role, target: u32, now: u64) -> Result<(), Error> {
        let epoch = increment(&mut self.sequence)?;
        let held = self.hold(epoch, role == Role::Mini)?;
        if self.active == Some(pid) {
            let p = self.peers.get_mut(&pid).ok_or("活动UI缺失")?;
            p.view.epoch = epoch;
            p.view.target = target;
            let edge = held.map(|edge| {
                let mut begin = (*edge).clone();
                begin["Mode"] = json!(1);
                begin.as_object_mut().unwrap().remove("Reason");
                Arc::new(begin)
            });
            if let (Some(m), Some(edge)) = (&mut self.motion, &edge) {
                m.edge = edge.clone();
            }
            // hold() advances both participant epochs. Both must receive that
            // same atomic edge, even when the active target does not change.
            if let Some(m) = self.motion.as_ref().filter(|_| edge.is_some()) {
                let participants = [m.full, m.mini];
                self.pivot = None; // This Begin already consumes the Hold pivot.
                for participant in participants {
                    self.authority(participant, edge.clone(), 4)?;
                }
                return Ok(());
            }
            return self.authority(pid, edge, 4);
        }
        if !self.peers.contains_key(&pid) {
            if self
                .peers
                .values()
                .filter(|p| p.view.phase == Phase::Preparing && p.view.role == role)
                .count()
                != 0
            {
                return Err("该角色已有准备窗口");
            }
            let generation = increment(&mut self.generation)?;
            self.peers.insert(
                pid,
                Peer {
                    view: View {
                        role,
                        phase: Phase::Preparing,
                        epoch,
                        lease: 0,
                        target,
                    },
                    generation,
                    connected: false,
                    closing: false,
                    state_seq: 0,
                    context: None,
                    registration: None,
                    ready_once: false,
                    source_settled: false,
                    deadline: None,
                    keep_alive: None,
                    last_control: 0,
                    last_body: Arc::from([]),
                    inbox: Bounded::default(),
                    outbox: Bounded::default(),
                    terminal: None,
                    last_render: 0,
                },
            );
        }
        let p = self.peers.get_mut(&pid).ok_or("目的UI缺失")?;
        p.view = View {
            role,
            phase: Phase::Preparing,
            epoch,
            lease: 0,
            target,
        };
        p.ready_once = false;
        p.source_settled = false;
        p.deadline = Some(now.saturating_add(PREPARE_TIMEOUT_MS));
        if let Some(r) = &mut p.registration {
            r.prepared_context = 0;
            r.prepared_geometry = 0;
        }
        let destination_generation = p.generation;
        let prepare_deadline = p.deadline.ok_or("准备截止缺失")?;
        let key = AdmissionKey {
            epoch,
            source: self
                .active
                .and_then(|id| self.generation(id).map(|g| (id, g))),
            destination: (pid, destination_generation),
        };
        self.transfer = Some(Transfer {
            key,
            stage: Stage::InitialPrepared,
            deadline: prepare_deadline,
            deadline_fired: false,
            staged: None,
            release_argument: None,
            release_done: false,
            source_lost: false,
            yielded_result: None,
            result_written: self.active.is_none(),
        });
        if let Some(source) = self.active {
            self.authority(source, held.clone(), 1)?;
        }
        self.authority(pid, held, 1)
    }
    pub fn attach(
        &mut self,
        pid: u32,
        snapshot: Arc<Value>,
        draft: Arc<contract::PanelDraft>,
    ) -> Result<(), Error> {
        let p = self.peers.get_mut(&pid).ok_or("未请求该UI")?;
        p.context = Some(Context::new(
            1,
            p.view.epoch,
            p.view.target,
            snapshot,
            draft,
        )?);
        p.connected = true;
        Ok(())
    }
    pub fn context(&self, pid: u32) -> Option<Arc<Context>> {
        self.peers.get(&pid)?.context.clone()
    }
    pub fn pop(&mut self, pid: u32) -> Option<Outbound> {
        self.peers.get_mut(&pid)?.outbox.pop()
    }
    pub fn push(&mut self, pid: u32, frame: Outbound) -> Result<(), Error> {
        let p = self.peers.get_mut(&pid).ok_or("连接不存在")?;
        if let Err(e) = p.outbox.push(frame) {
            p.closing = true;
            return Err(e);
        }
        Ok(())
    }
    pub fn registration_body(&self, pid: u32) -> Option<Arc<vc::RegisterWindowBody>> {
        self.peers
            .get(&pid)?
            .registration
            .as_ref()
            .map(|r| r.initial.clone())
    }
    pub fn draining(&self) -> Option<DrainingMini> {
        self.draining
    }
    pub fn confirm_hidden(&mut self, pid: u32, generation: i64, hidden: bool) -> bool {
        if !hidden
            || !self
                .draining
                .is_some_and(|d| d.pid == pid && d.generation == generation)
        {
            return false;
        }
        self.draining = None;
        true
    }
    pub fn closing(&self, pid: u32) -> bool {
        self.peers.get(&pid).is_none_or(|p| p.closing)
    }
    fn authority(&mut self, pid: u32, edge: Option<Arc<Value>>, reason: i32) -> Result<(), Error> {
        self.queue_authority(pid, edge, reason, false)
    }
    fn queue_authority(&mut self, pid: u32, edge: Option<Arc<Value>>, reason: i32, preparation_echo: bool) -> Result<(), Error> {
        let fallback_render = if edge.is_none() {
            Some(increment(&mut self.render)?)
        } else {
            None
        };
        let active_role = self
            .active
            .and_then(|id| self.view(id))
            .map_or(Role::Full, |v| v.role);
        let p = self.peers.get_mut(&pid).ok_or("连接不存在")?;
        if !p.connected || p.closing {
            return Ok(());
        }
        let seq = increment(&mut p.state_seq)?;
        let visual = edge.unwrap_or_else(||Arc::new(json!({"Mode":3,"RenderSequence":fallback_render.unwrap(),"Endpoint":if active_role==Role::Mini{1}else{0},"Reason":reason})));
        p.last_render = visual["RenderSequence"]
            .as_i64()
            .ok_or("缺少RenderSequence")?;
        let r = p.registration.as_ref();
        let prepared = r.is_some_and(|r| {
            r.prepared_geometry == r.geometry.geometry_seq
                && r.prepared_context > 0
                && p.context
                    .as_ref()
                    .is_some_and(|c| c.seq == r.prepared_context)
        });
        let tail = matches!(visual["Mode"].as_i64(), Some(1 | 2))
            && matches!(p.view.phase, Phase::Parked | Phase::Retiring);
        let mut frame = json!({"Version":15,"Kind":7,"StateSeq":seq,"ConnectionGeneration":p.generation,
            "Presentation":{"Contract":2,"Role":p.view.role as u32,"Phase":p.view.phase as u32,"Epoch":p.view.epoch,"Lease":p.view.lease,"Target":p.view.target},
            "WindowStatus":if r.is_none(){0}else if prepared{2}else{1},
            "RegistrationId":r.map_or(0,|r|r.id),"GeometrySeq":r.map_or(0,|r|r.geometry.geometry_seq),
            "PreparedContextSeq":if prepared{r.unwrap().prepared_context}else{0},
            "RetireMode":if p.view.phase==Phase::Retiring{if tail && p.view.role==Role::Mini{2}else{1}}else{0},"Visual":&*visual});
        if tail {
            frame["TailDeadlineQpc"] = visual["DeadlineQpc"].clone();
        }
        let frame = Arc::new(frame);
        let queued = if preparation_echo && p.view.phase == Phase::Active && p.view.lease > 0 {
            p.outbox.push_preparation_echo(frame)
        } else {
            p.outbox.push(Outbound::Atomic(frame))
        };
        if let Err(e) = queued {
            p.closing = true;
            return Err(e);
        }
        Ok(())
    }
    pub fn register_window_needs_validation(
        &self,
        pid: u32,
        control: &vc::VisualControl,
        raw: &[u8],
    ) -> Result<bool, Error> {
        let vc::VisualControl::RegisterWindowControl(c) = control else {
            return Ok(false);
        };
        let p = self.peers.get(&pid).ok_or("连接已退出")?;
        if p.closing || c.connection_generation != p.generation || !control.valid() {
            return Err("视觉连接身份无效");
        }
        if c.control_seq == p.last_control {
            return if &*p.last_body == raw {
                Ok(false)
            } else {
                Err("重复ControlSeq正文冲突")
            };
        }
        if c.control_seq < p.last_control {
            return Ok(false);
        }
        if p.last_control.checked_add(1) != Some(c.control_seq) {
            return Err("ControlSeq跳号");
        }
        match vc::classify_control(
            control,
            p.view.phase as i32,
            p.view.epoch,
            true,
            p.registration.is_some(),
            false,
        ) {
            vc::Admission::IgnoreStale => Ok(false),
            vc::Admission::Reject => Err("视觉phase或epoch无效"),
            _ => Ok(true),
        }
    }
    pub fn control(
        &mut self,
        pid: u32,
        control: vc::VisualControl,
        raw: Arc<[u8]>,
        root_valid: bool,
        now: u64,
    ) -> Result<(), Error> {
        let encoded = serde_json::to_value(&control).map_err(|_| "视觉控制序列化失败")?;
        let generation = encoded["ConnectionGeneration"]
            .as_i64()
            .ok_or("连接代缺失")?;
        let epoch = encoded["Epoch"].as_i64().ok_or("Epoch缺失")?;
        let seq = encoded["ControlSeq"].as_i64().ok_or("ControlSeq缺失")?;
        let action = encoded["Action"].as_i64().ok_or("Action缺失")?;
        let p = self.peers.get_mut(&pid).ok_or("连接已退出")?;
        if p.closing || generation != p.generation || !control.valid() {
            return Err("视觉连接身份无效");
        }
        let registration = encoded["Body"]["RegistrationId"].as_i64().unwrap_or(0);
        let unregistered_abort = action == 6
            && encoded["Body"]["RenderSequence"] == 0
            && registration == 0
            && p.registration.is_none();
        if action != 1
            && !unregistered_abort
            && p.registration.as_ref().is_none_or(|r| r.id != registration)
        {
            return Err("视觉注册归属无效");
        }
        if seq == p.last_control {
            return if *p.last_body == *raw {
                Ok(())
            } else {
                Err("重复ControlSeq正文冲突")
            };
        }
        if seq < p.last_control {
            return Ok(());
        }
        if p.last_control.checked_add(1) != Some(seq) {
            return Err("ControlSeq跳号");
        }
        p.last_control = seq;
        p.last_body = raw.clone();
        p.inbox.push((control, raw))?;
        let (control, _) = p.inbox.pop().ok_or("视觉inbox异常")?;
        let terminal_seq = encoded["Body"]["RenderSequence"].as_i64().unwrap_or(0);
        let known_terminal = p.terminal == Some((epoch, terminal_seq));
        let admission = vc::classify_control(
            &control,
            p.view.phase as i32,
            p.view.epoch,
            true,
            p.registration.is_some(),
            known_terminal,
        );
        if admission == vc::Admission::IgnoreStale {
            return Ok(());
        }
        if admission == vc::Admission::Reject {
            return Err("视觉phase或epoch无效");
        }
        let mut reason = 10;
        match control {
            vc::VisualControl::RegisterWindowControl(c) => {
                if !root_valid {
                    return Err("窗口thread或desktop身份不匹配");
                }
                if let Some(r) = &p.registration {
                    if serde_json::to_vec(&*r.initial).ok() != serde_json::to_vec(&c.body).ok() {
                        return Err("注册窗口不能变更");
                    }
                } else {
                    let id = increment(&mut self.registration)?;
                    let clock_reason = if c.body.qpc_frequency != self.frequency {
                        11
                    } else {
                        clock_reason(c.observed_qpc, self.qpc, self.frequency)
                    };
                    let clock_ok = clock_reason == 0;
                    reason = if !c.body.motion_enabled {
                        2
                    } else if clock_reason != 0 {
                        clock_reason
                    } else {
                        1
                    };
                    p.registration = Some(Registration {
                        id,
                        geometry: c.body.geometry.clone(),
                        motion: c.body.motion_enabled,
                        clock_ok,
                        clock_reason,
                        prepared_geometry: 0,
                        prepared_context: 0,
                        initial: Arc::new(c.body),
                    });
                }
            }
            vc::VisualControl::GeometryControl(c) => {
                let r = p.registration.as_mut().ok_or("窗口未注册")?;
                if c.body.geometry.geometry_seq < r.geometry.geometry_seq {
                    return Ok(());
                }
                if c.body.geometry.geometry_seq == r.geometry.geometry_seq {
                    return if same_geometry(&c.body.geometry, &r.geometry)
                        && c.body.motion_enabled == r.motion
                    {
                        Ok(())
                    } else {
                        Err("同GeometrySeq内容冲突")
                    };
                }
                r.geometry = c.body.geometry;
                r.motion = c.body.motion_enabled;
                r.prepared_geometry = 0;
                r.prepared_context = 0;
                if !r.motion {
                    reason = 2;
                }
                let observed_clock = clock_reason(c.observed_qpc, self.qpc, self.frequency);
                if observed_clock != 0 {
                    r.clock_ok = false;
                    r.clock_reason = observed_clock;
                    reason = observed_clock;
                }
                // Geometry never carries Prepared. Real context changes are
                // reconciled against the one retained context before admission.
                // Initial Ready is never replayed by geometry reconfirmation.
                let already_echoed = self
                    .motion
                    .as_ref()
                    .is_some_and(|m| [m.full, m.mini].contains(&pid));
                self.abort_motion(reason)?;
                if already_echoed {
                    return Ok(());
                }
                return self.queue_authority(pid, None, reason, true);
            }
            vc::VisualControl::ContentPreparedControl(c) => {
                let r = p.registration.as_mut().ok_or("窗口未注册")?;
                let context = p.context.as_ref().ok_or("没有本代内容")?;
                if c.body.context_seq < context.seq || c.body.geometry_seq < r.geometry.geometry_seq
                {
                    return Ok(());
                }
                if c.body.context_seq != context.seq
                    || c.body.geometry_seq != r.geometry.geometry_seq
                {
                    return Err("内容或几何版本未来值");
                }
                r.motion = c.body.motion_enabled;
                r.prepared_context = context.seq;
                r.prepared_geometry = r.geometry.geometry_seq;
                let observed_clock = clock_reason(c.observed_qpc, self.qpc, self.frequency);
                if observed_clock != 0 {
                    r.clock_ok = false;
                    r.clock_reason = observed_clock;
                }
                reason = if !r.motion {
                    2
                } else if r.clock_reason != 0 {
                    r.clock_reason
                } else {
                    1
                };
                if p.view.phase == Phase::Preparing {
                    if let Some(t) = self
                        .transfer
                        .as_mut()
                        .filter(|t| t.key.destination == (pid, generation) && t.key.epoch == epoch)
                    {
                        if now >= t.deadline {
                            return Err("准备已超时");
                        }
                        let first = t.stage == Stage::InitialPrepared && !p.ready_once;
                        p.ready_once = true;
                        if t.stage != Stage::Admitting {
                            t.stage =
                                if t.source_lost || t.key.source.is_none() || t.staged.is_some() {
                                    Stage::Reserved
                                } else {
                                    Stage::SourceYielded
                                };
                        }
                        if let Some((source, _)) = t.key.source.filter(|_| first) {
                            if let Some(source) = self.peers.get_mut(&source).filter(|p| !p.closing)
                            {
                                source.view.phase = Phase::Yielding;
                                source.view.epoch = epoch;
                            }
                            self.authority(source, None, 1)?;
                        }
                    }
                }
                if reason != 1 {
                    let already_echoed = self
                        .motion
                        .as_ref()
                        .is_some_and(|m| [m.full, m.mini].contains(&pid));
                    self.abort_motion(reason)?;
                    if already_echoed {
                        return Ok(());
                    }
                } else if let Some(edge) = self
                    .motion
                    .as_ref()
                    .filter(|m| [m.full, m.mini].contains(&pid))
                    .map(|m| m.edge.clone())
                {
                    // Readonly preparation confirmation updates its echo only;
                    // it never replaces a live Begin/Hold with NoMotion.
                    return self.authority(pid, Some(edge), reason);
                }
                return self.queue_authority(pid, None, reason, true);
            }
            vc::VisualControl::ReverseIntentControl(c) => {
                if known_terminal {
                    return Ok(());
                }
                let m = self.motion.as_ref().ok_or("没有可反向视觉代")?;
                if m.epoch != epoch
                    || m.edge["RenderSequence"] != c.body.render_sequence
                    || ![m.full, m.mini].contains(&pid)
                {
                    return Err("反向tuple身份不符");
                }
                if math::clock(c.observed_qpc, self.qpc, self.frequency, m.deadline) != "Valid" {
                    self.abort_motion(13)?;
                    return Ok(());
                }
                self.pivot = motion_progress(m, self.qpc, self.frequency);
                self.queue_intent(if c.body.target_mini { 1 } else { 2 }, false)?;
                return Ok(());
            }
            vc::VisualControl::EndControl(c) => {
                self.terminal(
                    pid,
                    generation,
                    epoch,
                    c.body.render_sequence,
                    c.body.hidden,
                    false,
                )?;
                return Ok(());
            }
            vc::VisualControl::AbortControl(c) => {
                if c.body.render_sequence == 0 {
                    if let Some(p) = self.peers.get_mut(&pid) {
                        p.registration = None;
                    }
                    let already_echoed = self
                        .motion
                        .as_ref()
                        .is_some_and(|m| [m.full, m.mini].contains(&pid));
                    self.abort_motion(c.body.reason.0)?;
                    if !already_echoed {
                        self.authority(pid, None, c.body.reason.0)?;
                    }
                } else {
                    self.terminal(
                        pid,
                        generation,
                        epoch,
                        c.body.render_sequence,
                        c.body.hidden,
                        true,
                    )?;
                }
                return Ok(());
            }
        }
        self.authority(pid, None, reason)
    }
    fn terminal(
        &mut self,
        pid: u32,
        generation: i64,
        epoch: i64,
        render: i64,
        hidden: bool,
        abort: bool,
    ) -> Result<(), Error> {
        // A matching old draining terminal is independent of current epoch and
        // of QPC age/future checks. Hidden is still verified at the held root.
        let known = self
            .peers
            .get(&pid)
            .is_some_and(|p| p.terminal == Some((epoch, render)));
        let draining = self.draining.is_some_and(|d| {
            d.pid == pid && d.generation == generation && d.epoch == epoch && d.render == render
        });
        let current = self.motion.as_ref().is_some_and(|m| {
            m.epoch == epoch
                && m.edge["RenderSequence"] == render
                && [m.full, m.mini].contains(&pid)
        });
        if !known && !draining && !current {
            return Err("终结tuple未知或未来");
        }
        if let Some(d) = self.draining.as_mut().filter(|d| {
            d.pid == pid && d.generation == generation && d.epoch == epoch && d.render == render
        }) {
            d.terminal_reported = hidden;
        }
        if current && !draining && !abort {
            let m = self.motion.as_ref().unwrap();
            let progress = math::progress(
                m.edge["StartProgress"].as_f64().ok_or("起点无效")?,
                m.edge["TargetMini"].as_bool().ok_or("方向无效")?,
                m.edge["QpcStart"].as_i64().ok_or("QPC无效")?,
                self.qpc,
                self.frequency,
                m.edge["Rate"].as_f64().ok_or("视觉速率无效")?,
            )
            .ok_or("视觉进度无效")?;
            let endpoint = if m.edge["TargetMini"] == true {
                1.0
            } else {
                0.0
            };
            if progress != endpoint {
                return self.abort_motion(16);
            }
        }
        if let Some(p) = self.peers.get_mut(&pid) {
            p.terminal = Some((epoch, render));
        }
        if let Some(m) = self
            .motion
            .as_mut()
            .filter(|m| m.epoch == epoch && m.edge["RenderSequence"] == render)
        {
            if pid == m.full {
                m.ended_full = true;
            } else if pid == m.mini {
                m.ended_mini = true;
            } else {
                return Err("终结参与者错误");
            }
            if abort || m.ended_full && m.ended_mini {
                self.abort_motion(if abort { 8 } else { 3 })?;
            }
        }
        Ok(())
    }
    pub fn yielded(
        &mut self,
        pid: u32,
        epoch: i64,
        request_id: i64,
        draft: Arc<contract::PanelDraft>,
        snapshot: Arc<Value>,
    ) -> Result<(), Error> {
        let identity = self.generation(pid).map(|g| (pid, g));
        let t = self.transfer.as_mut().ok_or("没有交接ticket")?;
        if t.key.source != identity || t.key.epoch != epoch || t.stage != Stage::SourceYielded {
            return Err("Yielded身份或顺序无效");
        }
        let dest = t.key.destination.0;
        t.staged = Some(draft.clone());
        t.yielded_result = Some(request_id);
        t.result_written = false;
        self.peers.get_mut(&pid).ok_or("源已退出")?.source_settled = true;
        self.replace_context_if_needed(dest, snapshot, draft)?;
        let prepared = self.prepared(dest);
        let t = self.transfer.as_mut().ok_or("ticket已撤")?;
        t.stage = if prepared {
            Stage::Reserved
        } else {
            Stage::FinalPrepared
        };
        Ok(())
    }
    fn prepared(&self, pid: u32) -> bool {
        self.peers.get(&pid).is_some_and(|p| {
            p.registration.as_ref().is_some_and(|r| {
                r.prepared_geometry == r.geometry.geometry_seq
                    && p.context
                        .as_ref()
                        .is_some_and(|c| c.seq == r.prepared_context)
            })
        })
    }
    fn replace_context_if_needed(
        &mut self,
        pid: u32,
        snapshot: Arc<Value>,
        draft: Arc<contract::PanelDraft>,
    ) -> Result<bool, Error> {
        let p = self.peers.get_mut(&pid).ok_or("目的不存在")?;
        let old = p.context.as_ref().ok_or("目的未Attached")?;
        let next = Context::new(
            old.seq.checked_add(1).ok_or("ContextSeq耗尽")?,
            p.view.epoch,
            p.view.target,
            snapshot,
            draft,
        )?;
        if old.same_key(&next) {
            return Ok(false);
        }
        p.context = Some(next.clone());
        if let Some(r) = p.registration.as_mut() {
            r.prepared_geometry = 0;
            r.prepared_context = 0;
        }
        p.outbox.push(Outbound::Context(next))?;
        self.authority(pid, None, 10)?;
        Ok(true)
    }
    pub fn reserve_admission(
        &mut self,
        snapshot: Arc<Value>,
    ) -> Result<Option<(AdmissionKey, Option<bool>, bool)>, Error> {
        if self.detaching || self.cleanup.is_some() {
            return Ok(None);
        }
        let Some(t) = self.transfer.as_ref() else {
            return Ok(None);
        };
        if t.stage != Stage::Reserved {
            return Ok(None);
        }
        if !t.result_written && !t.source_lost {
            return Ok(None);
        }
        let dest = t.key.destination.0;
        let Some(draft) = t
            .staged
            .clone()
            .or_else(|| self.context(dest).map(|c| c.draft.clone()))
        else {
            return Ok(None);
        };
        if self.replace_context_if_needed(dest, snapshot, draft)? || !self.prepared(dest) {
            return Ok(None);
        }
        let t = self.transfer.as_mut().ok_or("ticket丢失")?;
        if t.stage == Stage::Admitting {
            return Ok(None);
        }
        t.stage = Stage::Admitting;
        let argument = *t.release_argument.get_or_insert(if t.source_lost {
            None
        } else {
            Some(self.peers[&dest].view.role == Role::Mini)
        });
        Ok(Some((t.key, argument, !t.release_done)))
    }
    pub fn finish_admission(
        &mut self,
        key: AdmissionKey,
        accepted: bool,
        snapshot: Arc<Value>,
        now: u64,
    ) -> Result<Option<Arc<contract::PanelDraft>>, Error> {
        let (staged, deadline) = {
            let t = self.transfer.as_mut().ok_or("没有受理ticket")?;
            if t.key != key || t.stage != Stage::Admitting {
                return Err("旧worker不能结算新ticket");
            }
            t.release_done = true;
            (t.staged.clone(), t.deadline)
        };
        if !accepted || self.stopping || now >= deadline {
            self.cancel_failed(if now >= deadline { 6 } else { 8 })?;
            return Ok(None);
        }
        let dest = key.destination.0;
        let draft = staged
            .or_else(|| self.context(dest).map(|c| c.draft.clone()))
            .ok_or("缺少目的草稿")?;
        if self.replace_context_if_needed(dest, snapshot.clone(), draft.clone())?
            || !self.prepared(dest)
        {
            self.transfer.as_mut().unwrap().stage = Stage::FinalPrepared;
            return Ok(None);
        }
        if self.peers[&dest].view.role == Role::Mini && self.draining.is_some() {
            self.transfer.as_mut().unwrap().stage = Stage::Reserved;
            return Ok(None);
        }
        if !self.peers[&dest].outbox.room(2) {
            self.peers.get_mut(&dest).unwrap().closing = true;
            return Err("grant屏障无法入队");
        }
        if let Some(source) = self
            .active
            .filter(|id| !self.peers[id].outbox.room(1) && !self.peers[id].closing)
        {
            self.peers.get_mut(&source).unwrap().closing = true;
            return Err("来源grant屏障无法入队");
        }
        let latest_revision = snapshot["Revision"]
            .as_u64()
            .ok_or("SnapshotRevision缺失")?;
        if latest_revision > self.context(dest).ok_or("缺少已准备Context")?.revision() {
            self.push(dest, Outbound::Snapshot(snapshot.clone()))?;
        }
        let old = self.active;
        let lease = increment(&mut self.lease)?;
        if let Some(source) = old.and_then(|id| self.peers.get_mut(&id)) {
            source.view.lease = 0;
            source.source_settled = false;
            source.view.phase = if source.view.role == Role::Full {
                Phase::Parked
            } else {
                Phase::Retiring
            };
            source.keep_alive = if source.view.role == Role::Full {
                Some(now.saturating_add(FULL_KEEP_ALIVE_MS))
            } else {
                None
            };
            source.deadline = source.keep_alive;
        }
        let p = self.peers.get_mut(&dest).ok_or("目的丢失")?;
        p.view.phase = Phase::Active;
        p.view.lease = lease;
        p.source_settled = false;
        p.deadline = None;
        p.keep_alive = None;
        self.active = Some(dest);
        let source_lost = self.transfer.as_ref().unwrap().source_lost;
        self.transfer.as_mut().unwrap().stage = Stage::Committed;
        let edge = if source_lost {
            None
        } else {
            self.begin_edge(old, dest, &snapshot)?
        };
        if edge.is_none() {
            self.motion = None;
            self.pivot = None;
        }
        let reason = self.block_reason(old, dest, &snapshot);
        if let Some(source) = old {
            self.authority(source, edge.clone(), reason)?;
            if self.peers[&source].view.role == Role::Mini && self.draining.is_none() {
                self.draining = Some(DrainingMini {
                    pid: source,
                    generation: self.peers[&source].generation,
                    epoch: self.peers[&source].view.epoch,
                    render: self.peers[&source].last_render,
                    deadline: self.qpc,
                    terminal_reported: false,
                    deadline_fired: false,
                });
            }
        }
        self.authority(dest, edge, reason)?;
        self.transfer = None;
        self.peers
            .retain(|pid, p| !p.closing || Some(*pid) == self.active);
        Ok(Some(draft))
    }
    fn participant(&self, pid: u32) -> Option<Value> {
        let p = self.peers.get(&pid)?;
        let r = p.registration.as_ref()?;
        if !r.motion || !r.clock_ok || !self.prepared(pid) {
            return None;
        }
        Some(
            json!({"ConnectionGeneration":p.generation,"RegistrationId":r.id,"GeometrySeq":r.geometry.geometry_seq,
            "ContextSeq":r.prepared_context,"Outer":r.geometry.outer,"Content":r.geometry.content,"Dpi":r.geometry.dpi,"Zoom":r.geometry.zoom}),
        )
    }
    fn begin_edge(
        &mut self,
        source: Option<u32>,
        dest: u32,
        snapshot: &Value,
    ) -> Result<Option<Arc<Value>>, Error> {
        let preference = snapshot["Osd"]["Appearance"]["Motion"].as_str().unwrap_or("normal");
        let Some(configured_rate) = math::configured_rate(preference) else {
            return Ok(None);
        };
        let Some(source) = source else {
            return Ok(None);
        };
        if self.peers[&source].view.role == self.peers[&dest].view.role {
            return Ok(None);
        }
        let full = if self.peers[&source].view.role == Role::Full {
            source
        } else {
            dest
        };
        let mini = if full == source { dest } else { source };
        let (Some(f), Some(m)) = (self.participant(full), self.participant(mini)) else {
            return Ok(None);
        };
        let deadline = i64::try_from((self.qpc as i128) + 3 * (self.frequency as i128) / 2)
            .map_err(|_| "视觉截止溢出")?;
        let (deadline, rate) = match &self.motion {
            Some(old) => (
                old.deadline.min(deadline),
                old.edge["Rate"].as_f64().ok_or("视觉速率无效")?,
            ),
            None => (deadline, configured_rate),
        };
        if self.qpc >= deadline {
            return Ok(None);
        }
        let render = increment(&mut self.render)?;
        let edge = Arc::new(
            json!({"Mode":1,"RenderSequence":render,"StartProgress":self.pivot.take().unwrap_or(if full==source{0.0}else{1.0}),
            "TargetMini":self.peers[&dest].view.role==Role::Mini,"QpcStart":self.qpc,"QpcFrequency":self.frequency,
            "DeadlineQpc":deadline,"Rate":rate,"SourceDpi":self.peers[&source].registration.as_ref().unwrap().geometry.dpi,"Full":f,"Mini":m}),
        );
        if self.peers[&source].view.role == Role::Mini {
            if self.draining.is_some() {
                return Err("不能创建第二drainingMini");
            }
            self.draining = Some(DrainingMini {
                pid: source,
                generation: self.peers[&source].generation,
                epoch: self.peers[&dest].view.epoch,
                render,
                deadline,
                terminal_reported: false,
                deadline_fired: false,
            });
        }
        self.motion = Some(Motion {
            edge: edge.clone(),
            epoch: self.peers[&dest].view.epoch,
            full,
            mini,
            deadline,
            ended_full: false,
            ended_mini: false,
        });
        Ok(Some(edge))
    }
    fn block_reason(&self, source: Option<u32>, dest: u32, snapshot: &Value) -> i32 {
        if snapshot["Osd"]["Appearance"]["Motion"] == "off" {
            return 2;
        }
        for pid in source.into_iter().chain([dest]) {
            if let Some(r) = self.peers.get(&pid).and_then(|p| p.registration.as_ref()) {
                if !r.motion {
                    return 2;
                }
                if r.clock_reason != 0 {
                    return r.clock_reason;
                }
            } else {
                return 10;
            }
        }
        if source
            .into_iter()
            .chain([dest])
            .any(|pid| !self.prepared(pid))
        {
            10
        } else {
            1
        }
    }
    fn hold(&mut self, epoch: i64, target_mini: bool) -> Result<Option<Arc<Value>>, Error> {
        let Some(old) = self.motion.clone() else {
            return Ok(None);
        };
        if self.qpc >= old.deadline {
            self.abort_motion(6)?;
            return Ok(None);
        }
        if [old.full, old.mini]
            .iter()
            .any(|id| self.view(*id).is_none_or(|v| v.phase == Phase::Retiring))
        {
            self.abort_motion(4)?;
            return Ok(None);
        }
        let (Some(full), Some(mini)) = (self.participant(old.full), self.participant(old.mini))
        else {
            self.abort_motion(10)?;
            return Ok(None);
        };
        let progress = self
            .pivot
            .or_else(|| motion_progress(&old, self.qpc, self.frequency));
        let Some(progress) = progress else {
            self.abort_motion(11)?;
            return Ok(None);
        };
        self.pivot = Some(progress);
        let render = increment(&mut self.render)?;
        let mut edge = (*old.edge).clone();
        edge["Mode"] = json!(2);
        edge["RenderSequence"] = json!(render);
        edge["StartProgress"] = json!(progress);
        edge["TargetMini"] = json!(target_mini);
        edge["QpcStart"] = json!(self.qpc);
        edge["Reason"] = json!(4);
        edge["Full"] = full;
        edge["Mini"] = mini;
        let edge = Arc::new(edge);
        for pid in [old.full, old.mini] {
            if let Some(p) = self.peers.get_mut(&pid) {
                p.view.epoch = epoch;
            }
        }
        self.motion = Some(Motion {
            edge: edge.clone(),
            epoch,
            full: old.full,
            mini: old.mini,
            deadline: old.deadline,
            ended_full: false,
            ended_mini: false,
        });
        Ok(Some(edge))
    }
    pub fn observe_snapshot(&mut self, snapshot: &Value) -> Result<(), Error> {
        if snapshot["Osd"]["Appearance"]["Motion"] == "off" {
            self.abort_motion(2)?;
        }
        Ok(())
    }
    pub fn abort_motion(&mut self, reason: i32) -> Result<(), Error> {
        self.pivot = None;
        if let Some(m) = self.motion.take() {
            for pid in [m.full, m.mini] {
                if let Some(p) = self.peers.get_mut(&pid) {
                    p.terminal = Some((m.epoch, m.edge["RenderSequence"].as_i64().unwrap_or(0)));
                    self.authority(pid, None, reason)?;
                }
            }
        }
        Ok(())
    }
    fn cancel_reserved_replacing(
        &mut self,
        now: u64,
        replacing: Option<(u32, i64)>,
    ) -> (Option<RestoredSource>, Result<(), Error>) {
        if self.is_admitting() {
            return (None, Err("不可逆交接已经开始"));
        }
        if self.motion.is_none() {
            self.pivot = None;
        }
        let Some(t) = self.transfer.take() else {
            return (None, Ok(()));
        };
        self.pivot = None;
        let mut restored = None;
        if let Some((pid, generation)) = t.key.source.filter(|(pid, _)| {
            self.active == Some(*pid) && !t.source_lost
        }) {
            if let Some(p) = self.peers.get_mut(&pid).filter(|p| {
                p.generation == generation && p.connected && !p.closing && p.view.lease > 0
                    && (p.view.phase == Phase::Active
                        || p.view.phase == Phase::Yielding && p.view.epoch == t.key.epoch)
            }) {
                if p.view.phase == Phase::Yielding {
                    restored = Some(RestoredSource { pid, generation, state_seq: p.state_seq });
                }
                p.view.phase = Phase::Active;
                p.source_settled = false;
                if let Some(draft) = t.staged.as_ref() {
                    let mut draft = (**draft).clone();
                    draft.compact = p.view.role == Role::Mini;
                    self.restored_draft = Some(Arc::new(draft));
                }
            }
        }

        let (destination, generation) = t.key.destination;
        if replacing == Some(t.key.destination) {
            return (restored, Ok(()));
        }
        let Some(p) = self.peers.get_mut(&destination).filter(|p| p.generation == generation) else {
            return (restored, Ok(()));
        };
        p.view.lease = 0;
        p.view.phase = if p.view.role == Role::Full && p.keep_alive.is_some_and(|d| now < d) {
            Phase::Parked
        } else {
            Phase::Retiring
        };
        p.deadline = if p.view.phase == Phase::Parked {
            p.keep_alive
        } else {
            p.keep_alive = None;
            None
        };
        (restored, self.authority(destination, None, 5))
    }

    fn publish_restored_source(&mut self, restored: Option<RestoredSource>) {
        let Some(restored) = restored.filter(|restored| self.active == Some(restored.pid)) else {
            return;
        };
        let pid = restored.pid;
        // A replacement or a motion abort can already have published the
        // restored Active view in this same state step.
        let Some(p) = self.peers.get(&pid).filter(|p| {
            p.generation == restored.generation && p.connected && !p.closing
                && p.view.phase == Phase::Active && p.state_seq == restored.state_seq
        }) else {
            return;
        };
        let edge = self.motion.as_ref().filter(|m| {
            m.epoch == p.view.epoch && (m.full == pid || m.mini == pid)
                && m.edge["RenderSequence"] == p.last_render
        }).map(|m| m.edge.clone());
        if self.authority(pid, edge, 5).is_err() {
            // Failure closes only this source. Destination cleanup has already
            // run and does not depend on space in the source outbox.
            if let Some(p) = self.peers.get_mut(&pid) {
                p.closing = true;
            }
        }
    }
    fn cancel_failed(&mut self, reason: i32) -> Result<(), Error> {
        self.pivot = None;
        if let Some(t) = self.transfer.take() {
            if let Some((source, generation)) = t.key.source {
                if let Some(p) = self
                    .peers
                    .get_mut(&source)
                    .filter(|p| p.generation == generation && !p.closing)
                {
                    p.view.phase = Phase::Active;
                    p.source_settled = false;
                    if let Some(saved) = t.staged.as_ref() {
                        let mut saved = (**saved).clone();
                        saved.compact = p.view.role == Role::Mini;
                        self.restored_draft = Some(Arc::new(saved));
                    }
                }
                self.authority(source, None, reason)?;
            }
            if let Some(p) = self.peers.get_mut(&t.key.destination.0) {
                p.view.phase = Phase::Retiring;
                p.view.lease = 0;
                p.deadline = None;
                p.keep_alive = None;
            }
            self.authority(t.key.destination.0, None, reason)?;
        }
        Ok(())
    }
    pub fn eof(&mut self, pid: u32, generation: i64) -> Result<(), Error> {
        let p = self.peers.get_mut(&pid).ok_or("连接不存在")?;
        if p.generation != generation {
            return Err("旧worker连接代错误");
        }
        p.closing = true;
        if p.view.role == Role::Mini
            && matches!(
                p.view.phase,
                Phase::Active | Phase::Yielding | Phase::Retiring
            )
            && self.draining.is_none()
        {
            self.draining = Some(DrainingMini {
                pid,
                generation,
                epoch: p.view.epoch,
                render: p.last_render.max(1),
                deadline: self.qpc,
                terminal_reported: false,
                deadline_fired: false,
            });
        }
        p.registration = None;
        if let Some(t) = self
            .transfer
            .as_mut()
            .filter(|t| t.key.source == Some((pid, generation)))
        {
            t.source_lost = true;
            if t.release_argument.is_none() {
                t.release_argument = Some(None);
            }
            // Accepted final editor data remains retained by the same ticket.
        }
        self.abort_motion(8)
    }
    pub fn remove(&mut self, pid: u32, now: u64) -> bool {
        let active = self.active == Some(pid);
        if active {
            self.active = None;
        }
        let restored = if self
            .transfer
            .as_ref()
            .is_some_and(|t| t.key.destination.0 == pid)
            && !self.is_admitting()
        {
            self.cancel_reserved_replacing(now, None).0
        } else {
            None
        };
        // Do not erase a source identity needed by an admitting continuation.
        if !self
            .transfer
            .as_ref()
            .is_some_and(|t| t.key.source.is_some_and(|s| s.0 == pid))
        {
            let removed = self.peers.remove(&pid).is_some();
            // The business worker can remove the peer before its reader handles EOF.
            if removed && self.motion.as_ref().is_some_and(|m| m.full == pid || m.mini == pid) {
                let _ = self.abort_motion(8);
            }
        }
        self.publish_restored_source(restored);
        active
    }
    /// Reports a reserved source recovery so a caller can wake the other writer.
    pub fn expire(&mut self, now: u64) -> bool {
        self.clock_ms = now;
        let mut restored = None;
        if self
            .transfer
            .as_ref()
            .is_some_and(|t| now >= t.deadline && !t.deadline_fired)
        {
            let (admitting, released) = {
                let t = self.transfer.as_mut().unwrap();
                t.deadline_fired = true;
                (t.stage == Stage::Admitting, t.release_done)
            };
            if released {
                let _ = self.cancel_failed(6);
            } else if !admitting {
                restored = self.cancel_reserved_replacing(now, None).0;
            } else {
                let _ = self.abort_motion(6);
            }
        }
        if let Some(d) = self.draining.as_mut().filter(|d| self.qpc >= d.deadline) {
            d.deadline_fired = true;
        }
        let mut retired = Vec::new();
        for (pid, p) in self.peers.iter_mut() {
            if p.view.phase == Phase::Parked && p.deadline.is_some_and(|d| now >= d) {
                p.view.phase = Phase::Retiring;
                p.view.lease = 0;
                p.deadline = None;
                retired.push(*pid);
            }
        }
        for pid in retired {
            let _ = self.authority(pid, None, 6);
        }
        if self.motion.as_ref().is_some_and(|m| self.qpc >= m.deadline) {
            let _ = self.abort_motion(6);
        }
        self.publish_restored_source(restored);
        restored.is_some()
    }
    pub fn next_deadline(&self) -> Option<u64> {
        let tail = self
            .draining
            .filter(|d| !d.deadline_fired)
            .map(|d| d.deadline)
            .or_else(|| self.motion.as_ref().map(|m| m.deadline))
            .and_then(|d| {
                if self.frequency > 0 {
                    u64::try_from(
                        ((d as i128) - (self.qpc as i128)).max(0) * 1000 / (self.frequency as i128),
                    )
                    .ok()
                } else {
                    None
                }
            })
            .map(|delta| self.clock_ms.saturating_add(delta));
        self.transfer
            .iter()
            .filter(|t| !t.deadline_fired)
            .map(|t| t.deadline)
            .chain(self.peers.values().filter_map(|p| p.deadline))
            .filter(|d| *d > self.clock_ms)
            .chain(tail)
            .min()
    }
    pub fn stop(&mut self) {
        self.stopping = true;
        self.active = None;
        for p in self.peers.values_mut() {
            p.view.phase = Phase::Retiring;
            p.view.lease = 0;
            p.closing = true;
        }
        let _ = self.abort_motion(9);
    }
    pub fn take_restored_draft(&mut self) -> Option<Arc<contract::PanelDraft>> {
        self.restored_draft.take()
    }
    pub fn result_committed(&mut self, pid: u32, id: i64) {
        if self.intent_result == Some((pid, id)) {
            self.intent_result = None;
        }
        if let Some(t) = self
            .transfer
            .as_mut()
            .filter(|t| t.key.source.is_some_and(|s| s.0 == pid) && t.yielded_result == Some(id))
        {
            t.result_written = true;
        }
    }
    pub fn context_for_epoch(
        &mut self,
        pid: u32,
        snapshot: Arc<Value>,
        draft: Arc<contract::PanelDraft>,
    ) -> Result<(), Error> {
        let p = self.peers.get_mut(&pid).ok_or("连接不存在")?;
        if p.view.phase != Phase::Preparing {
            return Ok(());
        }
        let Some(old) = p.context.as_ref() else {
            return Ok(());
        };
        if old.epoch == p.view.epoch {
            return Ok(());
        }
        let next = Context::new(
            old.seq.checked_add(1).ok_or("ContextSeq耗尽")?,
            p.view.epoch,
            p.view.target,
            snapshot,
            draft,
        )?;
        p.context = Some(next.clone());
        p.outbox.push(Outbound::Context(next))
    }
    pub fn outbox_len(&self, pid: u32) -> usize {
        self.peers.get(&pid).map_or(0, |p| p.outbox.len())
    }
    pub fn result_before_new(
        &mut self,
        pid: u32,
        index: usize,
        frame: Arc<Value>,
    ) -> Result<(), Error> {
        let q = &mut self.peers.get_mut(&pid).ok_or("连接不存在")?.outbox;
        if !q.room(1) || index > q.len() {
            self.peers.get_mut(&pid).unwrap().closing = true;
            return Err("Result屏障无法保留");
        }
        q.0.insert(index, Outbound::Result(frame));
        Ok(())
    }
    pub fn admission_failed(&mut self, key: AdmissionKey) {
        if self.transfer.as_ref().is_some_and(|t| t.key == key) {
            let _ = self.cancel_failed(8);
        }
    }
    pub fn claim_eof_release(&mut self, pid: u32, generation: i64, argument: Option<bool>) -> bool {
        if self.active != Some(pid) || self.generation(pid) != Some(generation) {
            return false;
        }
        if self.transfer.as_ref().is_some_and(|t| {
            t.key.source == Some((pid, generation))
                && (t.stage == Stage::Admitting || t.release_done)
        }) {
            return false;
        }
        if self.cleanup.is_some() {
            return false;
        }
        self.cleanup = Some((pid, generation));
        if let Some(t) = self
            .transfer
            .as_mut()
            .filter(|t| t.key.source == Some((pid, generation)))
        {
            t.release_argument = Some(argument);
            t.stage = Stage::Admitting;
        }
        true
    }
    pub fn eof_release_finished(&mut self, pid: u32, generation: i64, accepted: bool) {
        if self.cleanup != Some((pid, generation)) {
            return;
        }
        self.cleanup = None;
        if self.active == Some(pid) {
            self.active = None;
        }
        let prepared = self
            .transfer
            .as_ref()
            .map(|t| self.prepared(t.key.destination.0))
            .unwrap_or(false);
        if let Some(t) = self
            .transfer
            .as_mut()
            .filter(|t| t.key.source == Some((pid, generation)))
        {
            t.release_done = true;
            t.source_lost = true;
            t.result_written = true;
            t.stage = if prepared {
                Stage::Reserved
            } else {
                Stage::FinalPrepared
            };
            if !accepted {
                let _ = self.cancel_failed(8);
            }
        }
    }
    pub fn detach_all(&mut self) {
        self.active = None;
        self.transfer = None;
        self.intent_result = None;
        self.detaching = false;
        let ids: Vec<_> = self.peers.keys().copied().collect();
        for pid in ids {
            if let Some(p) = self.peers.get_mut(&pid) {
                p.view.phase = Phase::Retiring;
                p.view.lease = 0;
            }
            let _ = self.authority(pid, None, 8);
        }
    }
    pub fn begin_detach(&mut self) {
        self.detaching = true;
    }
}

pub struct AdmissionGuard {
    state: Arc<Mutex<Presentation>>,
    key: AdmissionKey,
    armed: bool,
}
pub struct EofGuard {
    state: Arc<Mutex<Presentation>>,
    pid: u32,
    generation: i64,
    armed: bool,
}
impl Drop for EofGuard {
    fn drop(&mut self) {
        if self.armed {
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .eof_release_finished(self.pid, self.generation, false);
        }
    }
}
impl Drop for AdmissionGuard {
    fn drop(&mut self) {
        if self.armed {
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .admission_failed(self.key);
        }
    }
}
impl AdmissionGuard {
    pub fn new(state: Arc<Mutex<Presentation>>, key: AdmissionKey) -> Self {
        Self {
            state,
            key,
            armed: true,
        }
    }
    pub fn disarm(&mut self) {
        self.armed = false;
    }
}
impl EofGuard {
    pub fn new(state: Arc<Mutex<Presentation>>, pid: u32, generation: i64) -> Self {
        Self {
            state,
            pid,
            generation,
            armed: true,
        }
    }
    pub fn disarm(&mut self) {
        self.armed = false;
    }
}
// The writer calls this immediately before frame validation and its complete
// nonpreemptive write. Deadline expiry changes only the visual envelope.
pub fn prepare_atomic_delivery(mut frame: Value, qpc: i64, endpoint: i32) -> (Value, bool) {
    if matches!(frame["Visual"]["Mode"].as_i64(), Some(1 | 2))
        && frame["Visual"]["DeadlineQpc"]
            .as_i64()
            .is_some_and(|d| qpc >= d)
    {
        frame["Visual"] = json!({"Mode":3,"RenderSequence":frame["Visual"]["RenderSequence"],"Endpoint":endpoint,"Reason":6});
        frame.as_object_mut().unwrap().remove("TailDeadlineQpc");
        if frame["Presentation"]["Phase"] == 5 {
            frame["RetireMode"] = json!(1);
        }
    }
    let closes = frame["Presentation"]["Phase"] == 5 && frame["RetireMode"] == 1;
    (frame, closes)
}

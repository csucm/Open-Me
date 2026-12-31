use super::{
    boundary,
    commands::{self, Intent},
    driver::*,
    projection::{Battery, Limits},
    HardwareAdapter,
};
use openme_core_domain::admission::{Admission, Ticket};
use openme_protocol::*;
use openrevo_core::hal::HardwarePowerMode;
use std::{
    panic::AssertUnwindSafe,
    time::{Duration, Instant},
};

mod icc;
mod power;
mod startup;
mod tuning;
pub(crate) use tuning::{curve, dual_curve};

/// The shared simulator handles display trials internally. Hardware trials must
/// cross the driver boundary, so use the same FIFO Admission with a dedicated actor.
pub struct HardwareCore {
    lease: OperationLease,
    queue: Admission,
    state: Snapshot,
    adapter: HardwareAdapter,
    last: u64,
}
impl HardwareCore {
    pub fn new(lease: OperationLease, state: Snapshot, adapter: HardwareAdapter) -> Checked<Self> {
        if lease.generation.0 == 0
            || lease.serial == 0
            || !state.valid()
            || !state.book.valid()
            || state.trial.is_some()
        {
            return Err("invalid hardware actor");
        }
        Ok(Self {
            lease,
            queue: Admission::default(),
            state,
            adapter,
            last: 0,
        })
    }
    pub fn reserve(&self) -> Checked<Ticket> {
        self.queue.reserve()
    }
    pub fn stop(&self) {
        self.queue.stop();
    }
    pub fn current(&self) -> &Snapshot {
        &self.state
    }
    pub fn execute(
        &mut self,
        ticket: Ticket,
        lease: OperationLease,
        req: Request,
    ) -> Checked<Receipt> {
        if self.lease != lease || req.request_id.0 <= self.last {
            return Err("stale transaction");
        }
        let _accepted = self.queue.enter(ticket)?;
        self.last = req.request_id.0;
        self.adapter
            .execute_at(req, &mut self.state, Instant::now())
    }
    pub fn expire(&mut self) -> Checked<bool> {
        let Some(trial) = self.state.trial.as_ref() else {
            return Ok(false);
        };
        let now = Instant::now();
        if self
            .adapter
            .session
            .as_ref()
            .and_then(|e| e.trial.as_ref())
            .is_none_or(|t| now < t.due)
        {
            return Ok(false);
        }
        let req = Request {
            command: trial.finish(false),
            request_id: RequestId(self.last.max(1)),
            revision: self.state.revision,
        };
        self.adapter.execute_at(req, &mut self.state, now)?;
        Ok(self.state.trial.is_none())
    }
}

struct TrialGuard {
    target: Panel,
    due: Instant,
    id: u64,
}
#[derive(Clone, Copy)]
struct DragCheck {
    applied: Image,
    at: Instant,
}
struct WriteBaseline {
    clock_observed: bool,
    id: u64,
    book: TuneBook,
    switching: GpuSwitch,
    running: usize,
}
pub(super) struct Engine {
    editor: Option<(Revision, openme_model::baseline::Observation)>,
    write_baseline: Option<WriteBaseline>,
    catalog: Option<IccCatalog>,
    filter_stopped: bool,
    filter_save_pending: bool,
    drag_check: Option<DragCheck>,
    candidate: bool,
    last_custom: Option<crate::storage::CustomRestore>,
    startup_restore: bool,
    startup_uncertain: bool,
    io: Box<dyn Driver>,
    battery: Battery,
    limits: Limits,
    trial: Option<TrialGuard>,
    serial: u64,
    clock: Option<Instant>,
}
impl Engine {
    pub(super) fn return_key(&mut self) {
        self.io.return_key();
    }
    fn new(io: Box<dyn Driver>, battery: Battery, limits: Limits) -> Self {
        Self {
            candidate: true,
            last_custom: None,
            startup_restore: false,
            startup_uncertain: false,
            editor: None,
            write_baseline: None,
            catalog: None,
            filter_stopped: false,
            filter_save_pending: false,
            drag_check: None,
            io,
            battery,
            limits,
            trial: None,
            serial: 0,
            clock: None,
        }
    }
}

impl HardwareAdapter {
    pub(crate) fn owns_clocks(&self) -> bool {
        self.session.as_ref().is_some_and(|e| e.io.owns_clocks())
    }
    pub(crate) fn manage_storage(&mut self, op: wire::StorageOp) -> wire::StorageState {
        boundary(AssertUnwindSafe(|| {
            self.owner.with_lease(|_| {
                let engine = self
                    .session
                    .as_mut()
                    .ok_or("device session not authorized")?;
                Ok(engine.io.storage(op))
            })
        }))
        .unwrap_or(wire::StorageState::Failed)
    }
    pub(crate) fn manage_native_plugins(
        &mut self,
        op: wire::NativePluginOp,
    ) -> wire::NativePluginState {
        boundary(AssertUnwindSafe(|| {
            self.owner.with_lease(|_| {
                let engine = self
                    .session
                    .as_mut()
                    .ok_or("device session not authorized")?;
                Ok(engine.io.native_plugins(op))
            })
        }))
        .unwrap_or(wire::NativePluginState::Failed)
    }
    pub(crate) fn restore_clocks(&mut self, allow_wake: bool) -> Checked<()> {
        boundary(AssertUnwindSafe(|| {
            self.owner.with_lease(|_| {
                self.session
                    .as_mut()
                    .ok_or("device session not authorized")?
                    .io
                    .restore_clocks(allow_wake)
            })
        }))
    }
    pub(crate) fn refresh_native_turbo(&mut self, s: &mut Snapshot) -> Checked<()> {
        self.owner.with_lease(|_| {
            let engine = self
                .session
                .as_mut()
                .ok_or("device session not authorized")?;
            engine.io.refresh_turbo(s);
            Ok(())
        })
    }
    pub(crate) fn unplug_protect(&mut self) -> Checked<bool> {
        boundary(AssertUnwindSafe(|| {
            self.owner.with_lease(|_| {
                let engine = self
                    .session
                    .as_mut()
                    .ok_or("device session not authorized")?;
                engine.clear_tuning();
                engine.io.unplug_protect()
            })
        }))
    }
    pub(super) fn invalidate_filter(&mut self) {
        if let Some(e) = self.session.as_mut() {
            e.catalog = None;
            e.io.invalidate_color();
        }
    }
    pub fn bind(&mut self, live: Live, limits: Limits) -> Checked<()> {
        let battery = live.battery;
        self.bind_driver(Box::new(live), battery, limits)
    }
    pub(crate) fn bind_driver(
        &mut self,
        driver: Box<dyn Driver>,
        battery: Battery,
        limits: Limits,
    ) -> Checked<()> {
        if self.session.is_some() {
            return Err("already bound");
        }
        self.owner.with_lease(|_| {
            self.session = Some(Engine::new(driver, battery, limits));
            Ok(())
        })
    }
    pub(super) fn execute_at(
        &mut self,
        r: Request,
        s: &mut Snapshot,
        now: Instant,
    ) -> Checked<Receipt> {
        if r.request_id.0 == 0 || r.revision != s.revision {
            return Err("stale hardware request");
        }
        let result = boundary(AssertUnwindSafe(|| {
            if r.command.display_edit() || r.command.icc() {
                self.owner.with_lease(|_| Ok(()))?;
                let engine = self
                    .session
                    .as_mut()
                    .ok_or("device session not authorized")?;
                if engine.clock.is_some_and(|last| now < last) {
                    return Err("clock reversed");
                }
                engine.clock = Some(now);
                return engine.perform(&r, s, now);
            }
            self.owner.with_lease(|_| {
                let engine = self
                    .session
                    .as_mut()
                    .ok_or("device session not authorized")?;
                if engine.clock.is_some_and(|last| now < last) {
                    return Err("clock reversed");
                }
                engine.clock = Some(now);
                engine.perform(&r, s, now)
            })
        }));
        if matches!(result, Err("hardware boundary panic")) {
            self.release();
        }
        let receipt = result?;
        if let Some(next) = &receipt.snapshot {
            s.clone_from(next);
        }
        Ok(receipt)
    }
}

struct Settlement {
    outcome: Outcome,
    gpu: Option<u8>,
    observed: Option<u8>,
    saved: Option<(u8, Save)>,
    message: Option<&'static str>,
    tuning: Option<CpuFansFacts>,
}
impl Settlement {
    fn new(outcome: Outcome) -> Self {
        Self {
            outcome,
            gpu: None,
            observed: None,
            saved: None,
            message: None,
            tuning: None,
        }
    }
    fn finish(self, r: &Request, next: Option<Snapshot>) -> Checked<Receipt> {
        use Outcome::*;
        let message = self.message.map(str::to_owned);
        let facts = if r.command.representative() {
            let device = match self.outcome {
                ReadbackConfirmed => 4,
                CommandSent => 3,
                Rejected => 5,
                Unknown => 6,
                _ => return Err("invalid hardware settlement"),
            };
            let persistence = match self.saved {
                None => Persistence {
                    state: 1,
                    target: None,
                    write_attempted: None,
                },
                Some((target, save)) => Persistence {
                    state: if save == Save::Saved { 3 } else { 4 },
                    target: Some(target),
                    write_attempted: (save != Save::Saved).then_some(save == Save::Failed),
                },
            };
            // A denied GPU read never reached a device. v15 distinguishes
            // admission refusal from an attempted but inconclusive read.
            let denied_read = matches!(r.command, Command::ReadGpu) && self.outcome == Rejected;
            let f = ResultFacts {
                settlement: if denied_read { 8 } else { 1 },
                device: if denied_read { 1 } else { device },
                persistence: if denied_read {
                    Persistence {
                        state: 2,
                        target: None,
                        write_attempted: None,
                    }
                } else {
                    persistence
                },
                readback_observed: self.observed,
                gpu_readback: self.gpu,
                error: if device >= 5 { message.clone() } else { None },
                warning: if device < 5 { message.clone() } else { None },
                tuning: self.tuning.or_else(|| CpuFansFacts::requested(&r.command)),
            };
            if !f.valid(&r.command) || !f.consistent(self.outcome) {
                return Err("inconsistent facts");
            }
            Some(f)
        } else {
            None
        };
        if next.as_ref().is_some_and(|s| !s.valid()) {
            return Err("invalid projected state");
        }
        let trial = if self.outcome == TrialStarted {
            next.as_ref().and_then(|s| s.trial.clone())
        } else {
            None
        };
        Ok(Receipt {
            tuning: None,
            icc_catalog: None,
            request_id: r.request_id,
            result_facts: facts,
            message,
            snapshot: next,
            outcome: self.outcome,
            trial,
        })
    }
}
fn control_failure(r: &Request, reason: &'static str) -> Checked<Receipt> {
    if reason == crate::control::MANUAL || reason.starts_with("EC 已确认") {
        let mut x = Settlement::new(Outcome::Unknown);
        x.message = Some(reason);
        x.finish(r, None)
    } else {
        reject(r, reason)
    }
}
fn reject(r: &Request, why: &'static str) -> Checked<Receipt> {
    let mut x = Settlement::new(Outcome::Rejected);
    x.message = Some(why);
    x.finish(r, None)
}

impl Engine {
    pub(super) fn clear_tuning(&mut self) {
        self.io.discard_tuning();
        self.editor = None;
        self.write_baseline = None;
    }
    pub(super) fn clear_rgb(&mut self, s: &mut Snapshot) {
        self.clear_tuning();
        self.drag_check = None;
        s.prefs.can_undo = false;
    }
    fn keyboard(
        &mut self,
        r: &Request,
        s: &Snapshot,
        now: Instant,
        previous: Option<DragCheck>,
    ) -> Checked<Receipt> {
        use Outcome::*;
        let next = r.command.apply(s)?;
        if !next.valid() {
            return reject(r, "背光目标无效");
        }
        let custom = matches!(r.command, Command::CustomRgb(_));
        // The pre-read guard belongs only to this active stream, even for
        // two adjacent RGB values that quantize to the same physical color.
        let expected = previous
            .filter(|p| custom && now.duration_since(p.at) <= Duration::from_millis(600))
            .map(|p| p.applied);
        let target = Image::target(&next)?;
        let level_only = matches!(r.command, Command::RgbLevel(1..=4)) && s.light > 0;
        let result = if self.io.ready() {
            self.io.rgb(target, expected, level_only)
        } else {
            Err("键盘身份未确认")
        };
        match result {
            Ok(before) => {
                let applied = target.resolved(before, level_only)?;
                if custom {
                    self.drag_check = Some(DragCheck { applied, at: now });
                }
                Settlement::new(ReadbackConfirmed).finish(r, Some(next))
            }
            Err(reason) => {
                let mut result = Settlement::new(if reason == crate::control::MANUAL {
                    Unknown
                } else {
                    Rejected
                });
                result.message = Some(reason);
                result.finish(r, None)
            }
        }
    }
    fn takeover(&mut self, r: &Request, s: &Snapshot, active: bool) -> Checked<Receipt> {
        use Outcome::*;
        if !self.candidate
            || !r.command.candidate_for(s)
            || self.trial.is_some()
            || self.io.charge_deadline().is_some()
        {
            return reject(r, "当前无法切换硬件接管");
        }
        let filter = match self.io.control_ready(active) {
            Ok(v) => v,
            Err(reason) => return reject(r, reason),
        };
        let mut next = r.command.apply(s)?;
        if active && (s.prefs.filter || self.filter_save_pending) {
            return reject(r, "请先释放接管再重新读取");
        }
        if !active && (filter || s.prefs.filter || self.filter_save_pending) {
            if filter {
                if self.io.color(None) != openme_model::ColorStatus::default() {
                    return reject(r, "屏幕色彩还原未确认，仍保留接管");
                }
                self.filter_save_pending = true;
            } else if s.prefs.filter && !self.filter_save_pending && !self.filter_stopped {
                return reject(r, "无法核实滤镜还原状态，仍保留接管");
            }
            if self.io.save(&Command::Filter(false), &next) != Save::Saved {
                let mut failed = Settlement::new(Unknown);
                failed.message = Some("滤镜已关闭，但设置未保存，仍保留接管");
                let current = Command::Filter(false).apply(s)?;
                s.verify_control(false, Unknown, &current)?;
                return failed.finish(r, Some(current));
            }
            self.filter_save_pending = false;
        }
        self.clear_rgb(&mut next);
        self.catalog = None;
        self.last_custom = None;
        self.filter_stopped = false;
        if !active {
            self.io.return_key();
        }
        self.io.relinquish();
        let mut result = Settlement::new(ReadbackConfirmed);
        if active {
            // Even an unwinding observation must drop provisional ownership
            // before the outer teardown path can attempt any compensation.
            if let Err(reason) = boundary(AssertUnwindSafe(|| {
                self.io.observe_control(&mut next)?;
                s.verify_control(true, ReadbackConfirmed, &next)
            })) {
                self.io.return_key();
                self.io.relinquish();
                if reason == "hardware boundary panic" {
                    return Err(reason);
                }
                next = r.command.apply(s)?;
                next.hardware = HardwareControl::Released;
                result.outcome = Unknown;
                result.message = Some(if reason.is_ascii() {
                    "设备核验失败，当前仅可监控"
                } else {
                    reason
                });
            } else {
                if let Some(limits) = self.io.commit_control(&next) {
                    self.limits = limits;
                }
                self.battery = next.charge.route;
            }
        }
        s.verify_control(active, result.outcome, &next)?;
        result.finish(r, Some(next))
    }
    fn perform(&mut self, r: &Request, s: &Snapshot, now: Instant) -> Checked<Receipt> {
        use Outcome::*;
        if self.io.turbo_busy() && !matches!(r.command, Command::Mode(0 | 1)) {
            return reject(r, "上一次设备操作尚未结束");
        }
        if let Command::Hardware { active, .. } = r.command {
            return self.takeover(r, s, active);
        }
        let previous = self.drag_check.take();
        if self.candidate && !matches!(r.command, Command::ApplyCpuFans { .. }) {
            self.write_baseline = None;
            self.io.discard_tuning();
        }
        if !s.valid() || !r.command.matches_trial(s.trial.as_ref()) {
            return Err("stale trial or snapshot");
        }
        if self.candidate && !r.command.candidate_for(s) {
            self.clear_tuning();
            return reject(r, "candidate operation unavailable");
        }
        if self.candidate && matches!(r.command, Command::ApplyCpuFans { .. }) {
            return self.cpu_fans(r, s);
        }
        if let Command::Panel { action, expected } = r.command {
            return match self.io.panel_action(action, expected) {
                Ok(Some(openme_protocol::PanelMux {
                    selected_discrete: None,
                    ..
                }))
                | Err(crate::control::MANUAL)
                    if action.mux() =>
                {
                    let mut next = r.command.apply(s)?;
                    next.panel_mux = Default::default();
                    let mut failure = Settlement::new(Unknown);
                    failure.message = Some("显卡设置未确认，请重新读取");
                    failure.finish(r, Some(next))
                }
                Ok(Some(mux)) if action.mux() => {
                    let mut next = r.command.apply(s)?;
                    next.panel_mux = mux;
                    Settlement::new(ReadbackConfirmed).finish(r, Some(next))
                }
                Ok(None) if !action.mux() => Settlement::new(CommandSent).finish(r, None),
                Err(reason) => control_failure(r, reason),
                _ => Err("panel response mismatch"),
            };
        }
        if r.command.icc() {
            return self.icc(r, s);
        }
        if r.command.display_edit() {
            self.filter_stopped = false;
            let mut next = r.command.apply(s)?;
            let enabled = next.prefs.filter;
            next.color_status = self.io.color(enabled.then(|| *next.prefs.color.active()));
            if !next.color_status.applied(enabled) {
                let mut failure = Settlement::new(Unknown);
                failure.message = Some(
                    if next.color_status.matrix == openme_model::ColorStage::Unavailable {
                        "矩阵通道不可用"
                    } else {
                        "滤镜状态未确认"
                    },
                );
                return failure.finish(r, None);
            }
            if self.io.save(&r.command, &next) != Save::Saved {
                self.filter_save_pending = !enabled;
                return Settlement::new(ConfigurationSaveFailed).finish(r, None);
            }
            self.filter_save_pending = false;
            return Settlement::new(Applied).finish(r, Some(next));
        }
        if self.candidate && r.command.keyboard_rgb() {
            return self.keyboard(r, s, now, previous);
        }
        if self.candidate {
            if let Command::White(level) = r.command {
                let next = r.command.apply(s)?;
                match self.io.white(s.light as u8, level as u8) {
                    Ok(()) => return Settlement::new(ReadbackConfirmed).finish(r, Some(next)),
                    Err(why) => {
                        let mut result = Settlement::new(Unknown);
                        result.message = Some(why);
                        return result.finish(r, None);
                    }
                }
            }
        }
        if self.candidate && matches!(r.command, Command::ReadTuning | Command::ReadTuningAuto) {
            self.editor = None;
            self.write_baseline = None;
            // An automatic, read-only recovery preview must never wake a dGPU.
            let discrete_allowed = s.tuning_access().discrete
                && s.switching.status.confirmed()
                && (!s.tuning_read_only() || matches!(r.command, Command::ReadTuning));
            let Some(observation) = self.io.read_tuning(
                r.request_id.0,
                discrete_allowed,
                s.switching.epoch,
                matches!(r.command, Command::ReadTuning),
            ) else {
                return reject(r, "无法读取调校状态");
            };
            if !observation.valid() || observation.id != r.request_id.0 {
                return reject(r, "调校读数无效");
            }
            let mut next = r.command.apply(s)?;
            if s.tuning_read_only() {
                self.io.discard_tuning();
                let mut observation = observation;
                observation.clock_managed = false;
                observation.clock_khz = None;
                if let Ok(ref mut sample) = observation.sample {
                    sample.standard = false;
                    sample.gpu_power_ready = false;
                    sample.gpu_needs_turbo = false;
                    sample.table_ready = false;
                }
                let mut receipt = Settlement::new(Applied).finish(r, Some(next))?;
                receipt.tuning = Some(observation);
                return Ok(receipt);
            }
            let sample = observation.sample.ok();
            let turbo = sample.and_then(|b| b.reference());
            if next.book.turbo != turbo {
                let disk = self.io.stored_tuning();
                next.book
                    .project_turbo(turbo, disk.as_ref().map(|x| &x.book));
            }
            next.book.project_factory(sample);
            if turbo.is_some() && next.valid() {
                self.editor = sample.map(|b| (next.revision, b));
                self.write_baseline = self.editor.as_ref().map(|_| WriteBaseline {
                    clock_observed: observation.clock_khz.is_some(),
                    id: r.request_id.0,
                    book: next.book.clone(),
                    switching: next.switching,
                    running: next.prefs.running_gpu,
                });
            }
            let mut receipt = Settlement::new(Applied).finish(r, Some(next))?;
            receipt.tuning = Some(observation);
            return Ok(receipt);
        }
        if self.candidate && matches!(r.command, Command::Manage { .. }) {
            return self.manage_local(r, s);
        }
        if self.candidate {
            if let Command::Toggle(i) = r.command {
                let next = r.command.apply(s)?;
                if i == 6 {
                    self.clear_tuning();
                }
                if i == 5 {
                    if self.io.save(&r.command, &next) != Save::Saved {
                        return Settlement::new(ConfigurationSaveFailed).finish(r, None);
                    }
                } else if let Err(e) = self.io.quick(i, s.toggles[i]) {
                    let mut fail = Settlement::new(Unknown);
                    fail.message = Some(e);
                    return fail.finish(r, None);
                }
                let mut done = Settlement::new(Applied);
                if s.declarative && i == 0 {
                    done.message = Some("触控板命令已送达，已确认 Windows 触控板状态");
                }
                return done.finish(r, Some(next));
            }
            if let Command::Power(ref op) = r.command {
                return self.power(r, s, op);
            }
        }
        if matches!(r.command, Command::TestOsd) {
            return Settlement::new(Applied).finish(r, Some(r.command.apply(s)?));
        }
        if r.command.finish_trial() {
            return self.finish_trial(r, s, now);
        }
        if let Command::SetIgpuUnlock(enable) = r.command {
            if !self.candidate || !r.command.candidate_for(s) {
                return reject(r, "unlock unavailable");
            }
            let next = r.command.apply(s)?;
            return match self.io.unlock(s.switching, enable) {
                Save::Saved => Settlement::new(ConfigurationSaved).finish(r, Some(next)),
                Save::Blocked => reject(r, "unlock unavailable"),
                Save::Failed => Settlement::new(ConfigurationSaveFailed).finish(r, None),
            };
        }
        if let Command::LowRefresh(_) = r.command {
            let next = r.command.apply(s)?;
            return if self.io.save(&r.command, &next) == Save::Saved {
                Settlement::new(Applied).finish(r, Some(next))
            } else {
                Settlement::new(ConfigurationSaveFailed).finish(r, None)
            };
        }
        if matches!(
            r.command,
            Command::Preference(_) | Command::Layout(_) | Command::SaveMini { .. }
        ) {
            let next = r.command.apply(s)?;
            if matches!(
                r.command,
                Command::Preference(Preference::BatteryPerformance)
            ) {
                let saved = self.io.save(&r.command, &next) == Save::Saved;
                let mut result = Settlement::new(if saved {
                    ConfigurationSaved
                } else {
                    ConfigurationSaveFailed
                });
                result.message = if saved {
                    self.io.dc_notice()
                } else {
                    Some("电池策略未确认，开关未保存，请检查系统电源设置")
                };
                return result.finish(r, saved.then_some(next));
            }
            return if self.io.save(&r.command, &next) == Save::Saved {
                Settlement::new(ConfigurationSaved).finish(r, Some(next))
            } else {
                Settlement::new(ConfigurationSaveFailed).finish(r, None)
            };
        }
        let intent = commands::map(s, &r.command)?;
        if self.candidate && matches!(intent, Intent::ReadGpu | Intent::Gpu { .. }) {
            // Only consume the matching one-shot asynchronous observation.
            // This branch must never reach Driver::select or cached route().
            let reading = matches!(intent, Intent::ReadGpu);
            if let Some(observation) = self.io.observation(&r.command) {
                use crate::commands::GpuRead;
                let (observed, caps) = match observation {
                    GpuRead::Routes(selected, running, caps) => {
                        ((selected as usize, running as usize), caps)
                    }
                    GpuRead::PanelOnly if reading => (
                        (0, 0),
                        GpuSwitch {
                            status: GpuStatus::PanelOnly,
                            ..Default::default()
                        },
                    ),
                    GpuRead::PanelOnly => return Err("panel evidence cannot settle a switch"),
                };
                let next = if reading {
                    s.gpu_evidence(Some(observed), caps)
                } else {
                    r.command.apply(s).and_then(|v| {
                        (observed == (v.gpu, v.prefs.running_gpu) && caps == v.switching.grants())
                            .then_some(v)
                            .ok_or("GPU stage mismatch")
                    })
                };
                if let Ok(next) = next {
                    let mut ok = Settlement::new(ReadbackConfirmed);
                    ok.gpu = Some(if matches!(intent, Intent::Gpu { hot: true, .. }) {
                        2
                    } else {
                        1
                    });
                    let receipt = ok.finish(r, Some(next.clone()))?;
                    commands::check_confirmed(
                        s,
                        &r.command,
                        &next,
                        receipt.outcome,
                        receipt.result_facts.as_ref(),
                    )?;
                    return Ok(receipt);
                }
            }
            let mut failed = Settlement::new(Unknown);
            failed.message = Some("显卡状态未确认，请稍后重新读取");
            let next = if reading {
                s.gpu_observation(None)?
            } else {
                s.failed_gpu(&r.command, GpuStatus::Unconfirmed)?
            };
            return failed.finish(r, Some(next));
        }
        let declared_mode = self.candidate
            && s.panel_route.is_some_and(PanelRoute::wmi)
            && matches!(r.command, Command::Mode(0..=2));
        if !declared_mode && !self.io.ready() {
            return Err("platform identity changed");
        }
        let mut next = r.command.apply(s)?;
        let mut done = Settlement::new(ReadbackConfirmed);
        let link = s
            .power
            .policy(PolicyKey::Link)
            .is_some_and(|p| p.enabled == Some(true));
        match intent {
            Intent::Brightness(requested) => {
                match self.io.brightness(Some(requested)) {
                    Brightness::Verified(value @ 10..=100) => {
                        next.brightness = i32::from(value);
                        if value != requested {
                            done.message = Some(BRIGHTNESS_STEP);
                        }
                        let reply = done.finish(r, Some(next))?;
                        commands::check_confirmed(
                            s,
                            &Command::Brightness(i32::from(value)),
                            reply.snapshot.as_ref().ok_or("missing brightness")?,
                            reply.outcome,
                            None,
                        )?;
                        return Ok(reply);
                    }
                    Brightness::Rejected => return reject(r, "面板亮度档位未确认，未写入"),
                    Brightness::Unavailable => {
                        next.brightness = -1;
                        done.outcome = Rejected;
                        done.message = Some("无法确认当前内屏亮度，未写入");
                    }
                    result => {
                        next.brightness = match result {
                            Brightness::Uncertain(Some(n @ 0..=100)) => i32::from(n),
                            _ => -1,
                        };
                        done.outcome = Unknown;
                        done.message = Some("亮度写入未确认，请检查屏幕状态");
                    }
                }
                return done.finish(r, Some(next));
            }
            Intent::Mode(_) if self.candidate => {
                let manual = match r.command {
                    Command::TurboSubmode { target, .. } => Some(target),
                    _ => None,
                };
                // A selection in turbo must not replay the main-mode EC sequence.
                let change = if next.mode == 2 && s.mode == 2 && s.turbo_submode.supported {
                    Ok(None)
                } else {
                    self.io.control(next.mode, link)
                };
                match change {
                    Ok(note) => {
                        if next.mode != 3 {
                            self.editor = None;
                            self.write_baseline = None;
                        }
                        done.message = note;
                        if next.mode == 2 && s.turbo_submode.supported {
                            let target = manual.or_else(|| {
                                (s.mode != 2 && matches!(r.command, Command::Mode(2)))
                                    .then_some(s.turbo_submode.saved)
                                    .flatten()
                            });
                            let note = self.io.turbo(&mut next, target, manual.is_some());
                            done.message = note.or(done.message);
                            if next.turbo_submode.pending
                                || target.is_some() && next.turbo_submode.active != target
                            {
                                next.turbo_submode.pending = true;
                                next.turbo_submode.active = None;
                                done.outcome = Unknown;
                                done.message = Some("狂暴子模式未确认，请重新读取并接管");
                            }
                        }
                        if next.toggle_caps[6]
                            || (s.native_modes
                                && matches!(r.command, Command::Mode(0..=2))
                                && done.outcome == ReadbackConfirmed)
                        {
                            let boost = self.io.boost();
                            next.toggle_caps[6] = boost.is_some();
                            next.toggles[6] = boost.unwrap_or(false);
                        }
                    }
                    Err(e) => return control_failure(r, e),
                }
                if done.outcome == Unknown {
                    return done.finish(r, Some(next));
                }
            }
            Intent::Mode(mode) => {
                if !self.io.mode(mode) {
                    return reject(r, "mode failed");
                }
                if self.io.read_mode() != Some(mode) {
                    return Settlement::new(CommandSent).finish(r, None);
                }
            }
            Intent::Battery(mode) => {
                if self.battery != Battery::Confirmed {
                    return reject(r, "charge capability not confirmed");
                }
                match self.io.battery(mode) {
                    ChargeResult::Denied => return reject(r, "charge pre-read unavailable"),
                    ChargeResult::Verified(n) if next.percent == Some(n) => {
                        if let Some(state) = self.io.charge_state() {
                            next.charge = state;
                        }
                    }
                    _ => {
                        let mut x = Settlement::new(Unknown);
                        x.message = Some("charge write unconfirmed");
                        return x.finish(r, None);
                    }
                }
                let saved = self.io.save(&r.command, &next);
                done.saved = Some((1, saved));
                if saved != Save::Saved {
                    done.message = Some("限充已回读，恢复目标保存失败");
                }
            }
            Intent::ReadGpu => {
                if self.io.route(false).map(|v| v as usize) != Some(s.gpu) {
                    return Settlement::new(Unknown).finish(r, None);
                }
                done.gpu = Some(1);
            }
            Intent::Gpu {
                target,
                expected,
                running,
                hot,
                ..
            } => {
                if self.io.route(false) != Some(expected)
                    || (hot && self.io.route(true) != Some(running))
                {
                    return reject(r, "GPU precondition changed");
                }
                if !self.io.select(target, hot) {
                    return Settlement::new(Unknown)
                        .finish(r, Some(s.failed_gpu(&r.command, GpuStatus::Unconfirmed)?));
                }
                if self.io.route(false) != Some(target)
                    || (hot && self.io.route(true) != Some(target))
                {
                    return Settlement::new(Unknown)
                        .finish(r, Some(s.failed_gpu(&r.command, GpuStatus::Unconfirmed)?));
                }
                done.gpu = Some(if hot { 2 } else { 1 });
                if next.switching.status == GpuStatus::Balanced {
                    if !self.io.mode(HardwarePowerMode::Balance)
                        || self.io.read_mode() != Some(HardwarePowerMode::Balance)
                    {
                        done.outcome = Unknown;
                        done.message = Some("GPU confirmed; balance failed");
                        return done
                            .finish(r, Some(s.failed_gpu(&r.command, GpuStatus::BalanceFailed)?));
                    }
                    let saved = self.io.save(&r.command, &next);
                    done.saved = Some((2, saved));
                    if saved != Save::Saved {
                        done.message = Some("balance confirmed; preference not saved");
                    }
                }
            }
            Intent::Tuning { profile, access } => {
                if self.candidate {
                    return reject(r, "请通过调校事务应用自定义档");
                }
                if access.discrete
                    && self.io.route(true).map(|v| v as usize) != Some(s.prefs.running_gpu)
                {
                    return reject(r, "running GPU changed");
                }
                match self.tune(&profile, access) {
                    Ok(note) => done.message = note,
                    Err(reason) => {
                        done.outcome = Unknown;
                        done.message = Some(reason);
                        return done.finish(r, None);
                    }
                }
            }
            Intent::CpuFans => return reject(r, "当前环境不支持分项调校"),
            Intent::White(_) | Intent::KeyboardEffect(_) | Intent::KeyboardLevel(_) => {
                let target = match intent {
                    Intent::White(v) => Light::White(v),
                    Intent::KeyboardEffect(v) => Light::Effect(v),
                    Intent::KeyboardLevel(v) => Light::Level(v),
                    _ => unreachable!(),
                };
                if !self.io.light(target) {
                    return reject(r, "lighting failed");
                }
                let read = self.io.read_light(target);
                if read != Some(target) {
                    done.outcome = CommandSent;
                    if let (Light::White(_), Some(Light::White(n))) = (target, read) {
                        done.observed = Some(n);
                    }
                    return done.finish(r, None);
                }
            }
            Intent::Refresh {
                previous, target, ..
            } => {
                let Some(panel) = self.io.panel() else {
                    return reject(r, "internal panel unavailable");
                };
                if panel.name.is_empty()
                    || (self.candidate
                        && (panel_info(&s.display).is_none()
                            || panel.name != s.display
                            || !panel.rates.iter().copied().eq(s
                                .rates
                                .iter()
                                .copied()
                                .map(u32::from))))
                    || panel.hz != previous
                    || !panel.rates.contains(&target)
                    || !panel.rates.contains(&previous)
                    || self.io.panel().as_ref() != Some(&panel)
                {
                    return reject(r, "display changed");
                }
                let id = self.serial.checked_add(1).ok_or("trial exhausted")?;
                if !self.io.refresh(&panel, target)? {
                    return reject(r, "refresh change failed");
                }
                // Start the visible interval after the readback. The actor and
                // the outer pump share this exact monotonic deadline.
                let start = if self.candidate {
                    now.max(Instant::now())
                } else {
                    now
                };
                let due = start
                    .checked_add(Duration::from_millis(TRIAL_MS))
                    .ok_or("deadline overflow")?;
                let deadline_unix_ms =
                    unix_ms().checked_add(TRIAL_MS).ok_or("deadline overflow")?;
                self.serial = id;
                self.trial = Some(TrialGuard {
                    target: Panel {
                        hz: target,
                        ..panel
                    },
                    id,
                    due,
                });
                next.trial = Some(Trial {
                    id,
                    display: s.display.clone(),
                    previous_hz: s.refresh,
                    target_hz: next.refresh,
                    deadline_unix_ms,
                });
                return Settlement::new(TrialStarted).finish(r, Some(next));
            }
        }
        // A submode-only selection must not add factory observations or rewrite
        // the main-mode preference. Remember a real transition separately.
        if self.candidate
            && s.mode != 2
            && matches!(r.command, Command::TurboSubmode { .. })
            && self.io.save(&r.command, &next) != Save::Saved
        {
            done.message = Some("已确认切档，但主档偏好保存失败");
        }
        let save_mode = s.panel_route == Some(PanelRoute::T140)
            && s.options.restore_mode
            && matches!(r.command, Command::Mode(0..=2));
        if !self.startup_restore
            && (save_mode
                || (!s.declarative
                    && matches!(
                        r.command,
                        Command::Mode(_) | Command::ApplyTuning(_) | Command::Lighting(_)
                    )))
            && self.io.save(&r.command, &next) != Save::Saved
        {
            if self.candidate && matches!(r.command, Command::Mode(0..=2)) {
                done.message = Some("已确认切档，但偏好保存失败");
                return done.finish(r, Some(next));
            }
            done.outcome = ConfigurationSaveFailed;
            done.message = Some("device confirmed, settings not saved");
            return done.finish(r, None);
        }
        let reply = done.finish(r, Some(next))?;
        commands::check_confirmed(
            s,
            &r.command,
            reply.snapshot.as_ref().ok_or("no readback")?,
            reply.outcome,
            reply.result_facts.as_ref(),
        )?;
        Ok(reply)
    }

    fn finish_trial(&mut self, r: &Request, s: &Snapshot, now: Instant) -> Checked<Receipt> {
        // A failed restore is terminal. Revoke/Drop must not submit the same
        // display write again after a failure or ambiguous readback.
        let guard = self.trial.take().ok_or("missing hardware trial")?;
        let ticket = s.trial.as_ref().ok_or("missing trial")?;
        if guard.id != ticket.id {
            return Err("trial identity mismatch");
        }
        let panel = self.io.panel().ok_or("display unavailable")?;
        if panel.name != guard.target.name || panel.rates != guard.target.rates {
            return Err("panel changed");
        }
        let previous = u32::from(ticket.previous_hz);
        let mut expired = now >= guard.due;
        let mut failed = false;
        let mut next = r.command.apply(s)?;
        if !expired && matches!(r.command, Command::ConfirmRefresh { .. }) {
            match if panel == guard.target {
                self.io.keep(&panel, guard.due)
            } else {
                Commit::Unconfirmed
            } {
                Commit::Saved => (),
                Commit::Late => expired = true,
                Commit::Unconfirmed => failed = true,
            }
        }
        let restore = failed || expired || matches!(r.command, Command::RestoreRefresh { .. });
        if restore {
            // A save attempt may itself have raced a topology change.
            let current = if failed || expired {
                self.io.panel().ok_or("display unavailable")?
            } else {
                panel
            };
            if current.name != guard.target.name
                || current.rates != guard.target.rates
                || !current.rates.contains(&previous)
                || (current.hz != previous
                    && (current != guard.target
                        || !self.io.refresh(&current, previous)?
                        || !self.io.panel().is_some_and(|p| {
                            p.name == guard.target.name
                                && p.rates == guard.target.rates
                                && p.hz == previous
                        })))
            {
                return Err("display restore unconfirmed");
            }
            next.refresh = ticket.previous_hz;
        }
        next.trial = None;
        next.last_trial = Some((
            ticket.id,
            if expired {
                TrialEnd::Expired
            } else if restore {
                TrialEnd::Restored
            } else {
                TrialEnd::Kept
            },
        ));
        Settlement::new(if failed {
            Outcome::Unknown
        } else if expired {
            Outcome::Rejected
        } else {
            Outcome::ReadbackConfirmed
        })
        .finish(r, Some(next))
    }
}

#[cfg(test)]
mod tests;

impl HardwareCore {
    /// Transfer a pristine actor exactly once. The domain then owns the only
    /// queue, snapshot and adapter, including the board's exclusive Store.
    pub fn into_domain(
        self,
        lease: OperationLease,
    ) -> Checked<openme_core_domain::Core<HardwareAdapter>> {
        if self.lease != lease || self.last != 0 || self.adapter.session.is_none() {
            return Err("not a fresh actor");
        }
        self.adapter.owner.with_lease(|_| Ok(()))?;
        let uncertain = self
            .adapter
            .session
            .as_ref()
            .is_some_and(|e| e.startup_uncertain);
        let mut core = openme_core_domain::Core::new(lease, self.state, self.adapter)?;
        if uncertain {
            core.mark_tuning_uncertain();
        }
        Ok(core)
    }
}

impl HardwareAdapter {
    pub(super) fn physical_deadline(&self) -> Option<Instant> {
        self.session.as_ref()?.trial.as_ref().map(|t| t.due)
    }
    pub(super) fn shorten_trial(&mut self, now: Instant) {
        if let Some(t) = self.session.as_mut().and_then(|e| e.trial.as_mut()) {
            t.due = t.due.min(now)
        }
    }
    pub(super) fn effect_deadline(&self) -> Option<Instant> {
        self.session.as_ref()?.io.charge_deadline()
    }
    pub(super) fn cancel_effect(&mut self) {
        let _ = boundary(AssertUnwindSafe(|| {
            self.owner.with_lease(|_| {
                if let Some(e) = &mut self.session {
                    if e.candidate && e.trial.is_none() {
                        e.io.cancel_charge_effect();
                    }
                }
                Ok(())
            })
        }));
    }
    pub(super) fn poll_effect(&mut self, now: Instant) -> Checked<Option<ChargeObservation>> {
        boundary(AssertUnwindSafe(|| {
            self.owner.with_lease(|_| {
                let e = self.session.as_mut().ok_or("no live session")?;
                if e.candidate && e.trial.is_none() {
                    let obs = e.io.poll_charge_effect(now);
                    if let Some(v) = obs {
                        e.battery = v.state.route;
                    }
                    return Ok(obs);
                }
                Ok(None)
            })
        }))
    }
    pub(super) fn observed_charge(&self) -> Option<ChargeState> {
        self.session.as_ref()?.io.charge_state()
    }
    pub(super) fn sync_charge(&mut self) -> Checked<Option<u8>> {
        boundary(AssertUnwindSafe(|| {
            self.owner.with_lease(|_| {
                let e = self.session.as_mut().ok_or("no live session")?;
                if e.trial.is_some() || !e.candidate {
                    return Err("charge sync unavailable");
                }
                let (cap, percent) = e.io.sync_charge();
                e.battery = cap;
                Ok(percent)
            })
        }))
    }
    pub(super) fn evaluate_rates(
        &mut self,
        low: bool,
    ) -> Checked<openme_core_domain::DisplayUpdate> {
        boundary(AssertUnwindSafe(|| {
            self.owner.with_lease(|_| {
                let e = self.session.as_mut().ok_or("no live session")?;
                if e.trial.is_some() || !e.candidate || !e.io.ready() {
                    return Err("platform identity changed");
                }
                e.io.evaluate(low)
            })
        }))
    }
    pub(super) fn display_ready(&mut self) -> Checked<()> {
        boundary(AssertUnwindSafe(|| {
            self.owner.with_lease(|_| {
                let e = self.session.as_mut().ok_or("no live session")?;
                if !e.candidate || e.trial.is_some() || !e.io.ready() {
                    return Err("platform identity changed");
                }
                Ok(())
            })
        }))
    }
    pub(super) fn read_brightness(&mut self) -> Checked<i32> {
        let result = boundary(AssertUnwindSafe(|| {
            self.owner.with_lease(|_| {
                let engine = self.session.as_mut().ok_or("no live session")?;
                Ok(engine.io.brightness(None).observed())
            })
        }));
        if matches!(result, Err("hardware boundary panic")) {
            self.release();
        }
        result
    }
    pub(super) fn sample_board(&mut self, s: &Snapshot, f: Demand) -> Checked<BoardValues> {
        boundary(AssertUnwindSafe(|| {
            self.owner.with_lease(|_| {
                let e = self.session.as_mut().ok_or("no live session")?;
                Ok(e.io.observe(s, f))
            })
        }))
    }
}

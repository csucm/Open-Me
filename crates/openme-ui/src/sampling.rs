//! One acknowledged sampling clock for the lifetime of the panel session.
use super::*;
use openme_protocol::{Demand, OperationLease, PlanAck, SamplingPlan};
#[cfg(not(feature = "candidate"))]
use openme_protocol::{DISCONNECT_TAG, LATE_TAG};
use std::cell::Cell;
use std::time::{Duration, Instant};
use view::Readings;
#[cfg(not(feature = "candidate"))]
mod fixture;
#[cfg(not(feature = "candidate"))]
pub(super) mod models;
#[cfg(not(feature = "candidate"))]
mod readonly;
#[cfg(feature = "candidate")]
#[path = "sampling/live.rs"]
mod readonly;
use readonly::Adapter;

pub(super) fn machine_model() -> String {
    #[cfg(feature = "candidate")]
    {
        return readonly::machine_model().unwrap_or_else(|| "机型待读取".into());
    }
    #[cfg(not(feature = "candidate"))]
    {
        "隔离模拟".into()
    }
}

pub(super) const FIRST_TIMER: usize = 0x4000;

// A single armed clock exists on this UI thread. Keep its wake key outside APP
// so even a reentrant callback can defer exactly that key without borrowing APP.
#[derive(Clone, Copy)]
struct Gate {
    period_ms: u32,
    hwnd: HWND,
    timer: usize,
    check_from: Instant,
    short: bool,
    pending: bool,
}
thread_local! {
    static GATE: Cell<Option<Gate>> = const { Cell::new(None) };
    static CONFLICTS: Cell<u64> = const { Cell::new(0) };
    static TIMERS: Cell<u64> = const { Cell::new(0) };
    static CHECKS: Cell<u64> = const { Cell::new(0) };
}

pub(super) unsafe fn sync_timer(hwnd: HWND, pulse: shell::ModalPulse) -> bool {
    use shell::ModalPulse::*;
    let Some(mut gate) = GATE
        .get()
        .filter(|g| g.hwnd == hwnd && g.timer >= FIRST_TIMER)
    else {
        return false;
    };
    match pulse {
        Timer(id) if id != gate.timer => return false,
        Timer(_) => {
            TIMERS.set(TIMERS.get() + 1);
            gate.restore_period();
        }
        Moving | Sizing => {
            // WM_TIMER is low priority. Limit movement-driven work even when
            // the grant is invalid or APP is busy. Never synthesize past ticks.
            let now = Instant::now();
            if now.saturating_duration_since(gate.check_from)
                < Duration::from_millis(gate.period_ms.into())
            {
                return true;
            }
            gate.check_from = now;
            GATE.set(Some(gate));
            CHECKS.set(CHECKS.get() + 1);
        }
    }
    if shell::lifecycle_pending(hwnd) {
        GATE.set(Some(Gate {
            pending: false,
            ..gate
        }));
        return true;
    }
    APP.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            CONFLICTS.set(CONFLICTS.get() + 1);
            GATE.set(Some(Gate {
                pending: true,
                ..gate
            }));
            return;
        };
        if let Some(app) = guard.as_mut() {
            GATE.set(Some(Gate {
                pending: false,
                ..gate
            }));
            app.modal_sample(gate, matches!(pulse, Timer(_)));
        } else {
            CONFLICTS.set(CONFLICTS.get() + 1);
            GATE.set(Some(Gate {
                pending: true,
                ..gate
            }));
        }
    });
    true
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Clock {
    lease: OperationLease,
    target: Target,
    profile: usize,
    running_gpu: usize,
    gpu_epoch: u64,
    fans: openme_protocol::FanTopology,
    factory_mode: Option<usize>,
    grant: PlanAck,
}
#[cfg(feature = "candidate")]
mod first;
#[cfg(all(test, feature = "candidate"))]
mod tests;

#[derive(Default)]
pub(super) struct MockSampler {
    #[cfg(feature = "candidate")]
    flight: Option<first::Flight>,
    #[cfg(feature = "candidate")]
    held_until: Option<Instant>,
    #[cfg(feature = "candidate")]
    worker: Option<first::Worker>,
    adapter: Adapter,
    serial: u64,
    clock: Option<Clock>,
    cadence: Option<Cadence>,
    custom_refresh: bool,
    pending_frame: Option<HWND>,
    step: u64,
    ticks: u64,
    #[cfg(feature = "candidate")]
    fan_due: bool,
    #[cfg(feature = "candidate")]
    consumed_board: Option<u64>,
    #[cfg(not(feature = "candidate"))]
    retired: Option<Clock>,
    timer_serial: usize,
    failed: bool,
}

#[cfg(feature = "candidate")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FlightView {
    Current,
    Renew,
    Revoked,
}

impl MockSampler {
    pub(super) fn custom_applied(&mut self) {
        // A validated plan must still replace the old mode's board frame.
        self.custom_refresh = self.cadence.is_some();
    }
    fn clear_published(&mut self, state: &mut State) {
        self.custom_refresh = false;
        state.readings = Default::default();
        state.trends = Default::default();
        self.cadence = None;
        #[cfg(feature = "candidate")]
        {
            self.held_until = None;
        }
    }

    // A mode change can invalidate the pending sample without revoking the
    // previous measurements. Drawing, modal dispatch and renewal must agree.
    #[cfg(feature = "candidate")]
    fn review_flight(
        &mut self,
        state: &mut State,
        s: &openme_protocol::Snapshot,
        same_topology: bool,
        now: Instant,
    ) -> FlightView {
        if self.held_until.is_some_and(|until| now >= until) {
            self.clear_published(state);
        }
        let f = self.flight.as_ref().unwrap();
        if same_topology && self.clock == Some(f.clock) && now < f.expires {
            let changed = f.clock.factory_mode.is_some_and(|mode| mode != s.mode);
            if !changed && f.matches(self.clock, s.revision) {
                return FlightView::Current;
            }
            if f.keep_history(s, now) {
                f.cancel();
                // Repeated revisions cannot extend the original grant.
                self.held_until.get_or_insert(f.expires);
                if changed {
                    state.readings.factory = Default::default();
                }
                Adapter::retain_display(&mut state.readings, f.clock.grant.fields);
                return FlightView::Renew;
            }
        }
        f.cancel();
        self.clear_published(state);
        FlightView::Revoked
    }

    // A timer can beat collection of the previous sample, especially
    // during a foreground request. Coalesce due ticks, never queue reads
    // against the old grant or assign a synthetic time to the next sample.
    #[cfg(feature = "candidate")]
    fn defer_board_tick(&mut self, now: Instant) -> bool {
        let Some(flight) = &self.flight else {
            return false;
        };
        if self.clock == Some(flight.clock)
            && board_tick(flight.clock)
            && Cadence::at(
                Some(flight.slot.cadence),
                now,
                false,
                flight.slot.cadence.period_ms,
            )
            .is_some()
        {
            self.fan_due = true;
        }
        true
    }

    #[cfg(feature = "candidate")]
    fn launch(
        &mut self,
        c: Clock,
        s: &openme_protocol::Snapshot,
        slot: Slot,
    ) -> std::io::Result<()> {
        if self.flight.is_some() {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        if self.worker.is_none() {
            self.worker = Some(first::Worker::start()?);
        }
        self.flight = Some(self.worker.as_ref().unwrap().submit(
            c,
            s,
            std::mem::take(&mut self.adapter),
            slot,
        )?);
        Ok(())
    }
    #[cfg(feature = "candidate")]
    pub(super) fn sample_handle(&self) -> Option<HANDLE> {
        self.flight.as_ref()?;
        Some(self.worker.as_ref()?.handle())
    }
    #[cfg(feature = "candidate")]
    fn shutdown(&mut self) {
        self.flight.take();
        self.worker.take();
        self.adapter = Adapter::default();
    }
    pub(super) fn frame_drawn(&mut self, hwnd: HWND) {
        if self.pending_frame == Some(hwnd) {
            self.pending_frame = None;
        }
    }
}

#[cfg(feature = "candidate")]
fn board_tick(clock: Clock) -> bool {
    let a = clock.grant;
    fan_tick(a.fields)
        || (clock.profile != 2 && a.allow_gpu && !a.sample_gpu && a.fields.has(Demand::GPU_FIELDS))
}
#[cfg(feature = "candidate")]
fn fan_tick(f: Demand) -> bool {
    f.has(Demand::CPU_TEMP | Demand::CPU_FAN | Demand::SECOND_FAN)
}

#[cfg(feature = "candidate")]
fn request_fan_frame(due: &mut bool, busy: bool) -> bool {
    *due = true;
    !busy
}
#[cfg(all(test, feature = "candidate"))]
#[test]
fn busy_timer_marks_fan_due_without_requesting_ipc() {
    let mut due = false;
    for _ in 0..2 {
        assert!(!request_fan_frame(&mut due, true));
        assert!(due);
    }
    assert!(request_fan_frame(&mut due, false));
}

#[cfg(feature = "candidate")]
fn board_is_fresh(clock: Clock, consumed: Option<u64>) -> bool {
    !board_tick(clock) || consumed != Some(clock.grant.id)
}

fn remaining_ms(last: Instant, now: Instant, period_ms: u32) -> u32 {
    Duration::from_millis(period_ms.into())
        .saturating_sub(now.saturating_duration_since(last))
        .as_millis()
        .max(1) as u32
}

impl Gate {
    fn reusable(self, hwnd: HWND, period_ms: u32, moving: bool) -> bool {
        moving || (self.hwnd == hwnd && self.period_ms == period_ms)
    }
    fn accepts(self, hwnd: HWND, timer: usize) -> bool {
        self.hwnd == hwnd && self.timer == timer
    }
    unsafe fn restore_period(&mut self) {
        if self.short && SetTimer(self.hwnd, self.timer, self.period_ms, None) != 0 {
            self.short = false;
            GATE.set(Some(*self));
        }
    }
}

fn paint_allowed(moving: bool, layout: &Layout, visible: impl FnOnce() -> bool) -> bool {
    !moving && layout.has_live() && visible()
}

fn session_fields(s: &openme_protocol::Snapshot) -> Option<(Target, Demand)> {
    let fields = s.permission(Target::Full, Demand(Demand::ALL), 0).fields;
    (fields.0 != 0).then_some((Target::Full, fields))
}

// FACTORY contains mode targets, not a sensor stream. This comparison is
// only for keeping published values until the next validated plan arrives.
#[cfg(feature = "candidate")]
fn same_metrics(old: PlanAck, new: PlanAck) -> bool {
    old == new
        || ((old.fields.0 ^ new.fields.0) & !(Demand::FACTORY | Demand::CPU_PL1) == 0
            && old.fields.0 & !(Demand::FACTORY | Demand::CPU_PL1) != 0
            && PlanAck {
                fields: new.fields,
                ..old
            } == new)
}

// Renew immediately in both directions. Entering custom removes FACTORY
// from the grant but still needs the first reading on the new frame.
#[cfg(feature = "candidate")]
fn factory_refresh(previous: Option<usize>, current: Option<usize>) -> bool {
    previous != current
}

// Keep the slot origin separate so repeated renewals can't freeze history.
#[derive(Clone, Copy)]
struct Cadence {
    period_ms: u32,
    slot_started: Instant,
    last_read: Instant,
}
#[derive(Clone, Copy)]
struct Slot {
    cadence: Cadence,
    advance: u64,
    tick: u64,
    first: bool,
    fresh_board: bool,
}
impl Cadence {
    #[cfg(all(test, feature = "candidate"))]
    fn next(previous: Option<Self>, now: Instant, first: bool) -> Option<(Self, u64)> {
        Self::at(previous, now, first, 1000)
    }
    fn at(
        previous: Option<Self>,
        now: Instant,
        first: bool,
        period_ms: u32,
    ) -> Option<(Self, u64)> {
        let p = u128::from(period_ms);
        let fresh = Self {
            period_ms,
            slot_started: now,
            last_read: now,
        };
        let Some(prev) = previous else {
            return Some((fresh, 0));
        };
        if prev.period_ms != period_ms {
            return Some((fresh, 1));
        }
        if first && now.saturating_duration_since(prev.slot_started).as_millis() < 3 * p / 4 {
            return Some((
                Self {
                    last_read: now,
                    ..prev
                },
                0,
            ));
        }
        let ms = now.saturating_duration_since(prev.last_read).as_millis();
        if !first && ms < p / 2 {
            return None;
        }
        // Relative intervals tolerate jitter without skipping a slot each time
        // accumulated timer drift passes half a period.
        let advance = if ms < 7 * p / 4 {
            1
        } else {
            ((ms + p / 2) / p) as u64
        };
        Some((fresh, advance))
    }
}

pub(super) fn capacity(tag: Option<&str>) -> u64 {
    if tag == Some(openme_protocol::SHARED_TAG) {
        16_000_000_000
    } else {
        8_000_000_000
    }
}
fn publish_reading(state: &mut State, fields: Demand, tick: u64, mut next: Readings, fresh: bool) {
    // Hold only deferred EC channels under the still-current grant. An
    // actual board reply (including a missing value) replaces the hold.
    if !fresh {
        if state.shared_gpu {
            let old = &state.readings;
            if fields.has(Demand::GPU_TEMP) {
                next.temp[1] = old.temp[1];
            }
            if fields.has(Demand::GPU_METRICS) {
                next.models[1] = old.models[1].clone();
                next.watts[1] = old.watts[1];
                next.usage[1] = old.usage[1];
                next.mhz[1..].copy_from_slice(&old.mhz[1..]);
            }
            if fields.has(Demand::VRAM) {
                next.memory = old.memory;
            }
        }
        for (i, field) in [Demand::CPU_FAN, Demand::SECOND_FAN]
            .into_iter()
            .enumerate()
        {
            if fields.has(field) {
                next.rpm[i] = state.readings.rpm[i];
            }
        }
        if fields.has(Demand::CPU_TEMP)
            && !state.readings.cpu_temp_thermal_zone
            && state.readings.temp[0].is_some()
        {
            next.temp[0] = state.readings.temp[0];
            next.cpu_temp_thermal_zone = false;
        }
    }
    state.trends.push(tick, &next);
    state.trends.retain(fields);
    state.readings = next;
}

impl App {
    fn session_demand(&self) -> Option<(Target, Demand)> {
        if self.exit.is_some() || self.sampler.failed || *self.host.session.phase() != Phase::Active
        {
            return None;
        }
        session_fields(self.host.session.snapshot())
    }
    // Timer keys belong to HWNDs. They never participate in the logical grant.
    unsafe fn bind_timer(&mut self) -> bool {
        let hwnd = self.active_hwnd();
        let old = GATE.get();
        let period_ms = self.host.session.snapshot().options.panel.sample_ms;
        let changed = old.is_some_and(|g| g.period_ms != period_ms);
        if old.is_some_and(|g| g.reusable(hwnd, period_ms, self.motion.is_some())) {
            return true;
        }
        let Some(id) = self.sampler.timer_serial.max(FIRST_TIMER).checked_add(1) else {
            return false;
        };
        let now = Instant::now();
        let check_from = old.filter(|_| !changed).map_or(now, |g| g.check_from);
        let period = remaining_ms(
            self.sampler
                .cadence
                .filter(|c| c.period_ms == period_ms)
                .map_or(check_from, |c| c.last_read),
            now,
            period_ms,
        );
        if SetTimer(hwnd, id, period, None) == 0 {
            return false;
        }
        if let Some(g) = old {
            let _ = KillTimer(g.hwnd, g.timer);
            self.sampler.pending_frame = None;
        }
        if changed {
            #[cfg(feature = "candidate")]
            {
                self.sampler.fan_due = false;
            }
            self.sampler.cadence = self.sampler.cadence.map(|_| Cadence {
                period_ms,
                slot_started: now,
                last_read: now,
            });
        }
        self.sampler.timer_serial = id;
        GATE.set(Some(Gate {
            hwnd,
            timer: id,
            check_from,
            // A pulse queued for the old window must not be replayed after
            // the timer moves to the new active window.
            pending: false,
            period_ms,
            short: period != period_ms,
        }));
        true
    }
    async unsafe fn timer_failed(&mut self) -> Result<()> {
        self.sampler.failed = true;
        if !self.stop_sampling().await {
            return Ok(());
        }
        self.state.notice = Some("采样计时器不可用");
        self.render(self.active)
    }
    #[cfg(feature = "candidate")]
    fn continues(&self, c: Clock, target: Target, now: Instant) -> bool {
        let session = &self.host.session;
        c.target == target
            && session.lease() == c.lease
            && session.sampling() == Some((c.lease.generation, c.grant.id))
            && self
                .sampler
                .adapter
                .continuity(session.snapshot(), c.lease, target, c.grant, now)
    }
    fn clock_grant(&self, c: Clock) -> Option<PlanAck> {
        let session = &self.host.session;
        let s = session.snapshot();
        let (target, fields) = self.session_demand()?;
        (target == c.target
            && c.lease == session.lease()
            && c.profile == s.profile
            && c.fans == s.fans
            && c.gpu_epoch == s.switching.epoch
            && c.running_gpu == s.prefs.running_gpu
            && session.sampling() == Some((c.lease.generation, c.grant.id)))
        .then(|| s.permission(target, fields, c.grant.id))
    }
    fn same_topology(&self, c: Clock) -> bool {
        #[cfg(feature = "candidate")]
        return self
            .clock_grant(c)
            .is_some_and(|grant| same_metrics(c.grant, grant));
        #[cfg(not(feature = "candidate"))]
        return self.clock_grant(c) == Some(c.grant);
    }
    fn current_clock(&self, clock: Clock) -> bool {
        self.sampler.clock == Some(clock)
            && self.clock_grant(clock) == Some(clock.grant)
            && clock.factory_mode
                == clock
                    .grant
                    .fields
                    .has(Demand::FACTORY | Demand::CPU_PL1)
                    .then_some(self.host.session.snapshot().mode)
    }

    // Stopping the clock is distinct from releasing the session registration:
    // normal exit must hand the latter to begin_return / Drain exactly once.
    pub(super) unsafe fn silence(&mut self) {
        self.disarm_clock();
        self.sampler.adapter = Adapter::default();
        self.sampler.clear_published(&mut self.state);
    }
    pub(super) unsafe fn drain_sampler(&mut self) {
        self.silence();
        #[cfg(feature = "candidate")]
        self.sampler.shutdown();
    }
    unsafe fn disarm_clock(&mut self) {
        #[cfg(feature = "candidate")]
        if let Some(f) = &self.sampler.flight {
            f.cancel();
        }
        self.sampler.clock = None;
        self.sampler.pending_frame = None;
        #[cfg(feature = "candidate")]
        {
            self.sampler.fan_due = false;
            self.sampler.consumed_board = None;
        }
        if let Some(c) = GATE.take() {
            let _ = KillTimer(c.hwnd, c.timer);
        }
    }

    #[cfg(feature = "candidate")]
    fn flight_view(&mut self, now: Instant) -> Option<FlightView> {
        let same = self.same_topology(self.sampler.flight.as_ref()?.clock);
        Some(
            self.sampler
                .review_flight(&mut self.state, self.host.session.snapshot(), same, now),
        )
    }

    // Viewport demand is a paint optimization only. A page cannot revoke a grant.
    pub(super) unsafe fn observe_layout(&mut self, layout: &mut Layout) {
        let Some((_, fields)) = self.session_demand() else {
            self.silence();
            layout.refresh_live(&self.state);
            return;
        };
        if self.sampler.clock.is_some_and(|c| !self.same_topology(c)) {
            self.silence();
            layout.refresh_live(&self.state);
            return;
        }
        self.state.trends.retain(fields);
        #[cfg(feature = "candidate")]
        {
            let now = Instant::now();
            let held_expired = self.sampler.held_until.is_some_and(|until| now >= until);
            if let Some(view) = self.flight_view(now) {
                if view == FlightView::Revoked {
                    self.silence();
                }
                if view != FlightView::Current || held_expired {
                    layout.refresh_live(&self.state);
                }
                return;
            }
            let before = self.state.readings.clone();
            self.sampler
                .adapter
                .clear_old_mode(self.host.session.snapshot().mode, &mut self.state.readings);
            let had_clock = self.sampler.clock.is_some();
            if self.session_demand().is_some_and(|(target, _)| {
                self.sampler
                    .clock
                    .is_some_and(|c| self.continues(c, target, now))
            }) {
                self.sampler
                    .adapter
                    .retain(&mut self.state.readings, fields, now);
            } else {
                self.silence();
            }
            if before != self.state.readings || (had_clock && self.sampler.clock.is_none()) {
                layout.refresh_live(&self.state);
            }
        }
        #[cfg(not(feature = "candidate"))]
        {
            // A structural draw may precede the next timer or plan change. Check the
            // previous registration against the current authority before reuse.
            let session = &self.host.session;
            let factory = self
                .sampler
                .clock
                .filter(|c| {
                    fields.has(Demand::FACTORY)
                        && c.grant.fields == fields
                        && self.current_clock(*c)
                })
                .map(|c| {
                    self.sampler.adapter.current(
                        session.snapshot(),
                        session.lease(),
                        c.grant,
                        Instant::now(),
                    )
                })
                .unwrap_or_default();
            if self.state.readings.factory != factory {
                self.state.readings.factory = factory;
                layout.refresh_live(&self.state);
            }
        }
    }
    async fn change_plan(
        &mut self,
        target: Target,
        fields: Demand,
    ) -> openme_protocol::Checked<PlanAck> {
        let session = &self.host.session;
        let lease = session.lease();
        let previous = session.sampling().map(|(_, id)| id);
        let id = self
            .sampler
            .serial
            .checked_add(1)
            .ok_or("plan id exhausted")?;
        self.sampler.serial = id;
        let s = session.snapshot();
        let p = SamplingPlan {
            id,
            previous,
            target,
            fields,
            profile: s.profile,
            revision: s.revision,
        };
        let (ack, _extra) = link::sampling(&mut self.host, p).await?;
        #[cfg(feature = "candidate")]
        if p.revision != self.host.session.snapshot().revision {
            if self.state.panel_id != self.host.session.snapshot().display {
                let same = self
                    .sampler
                    .clock
                    .is_some_and(|c| self.continues(c, target, Instant::now()));
                Adapter::retain_panel_samples(
                    same,
                    &mut self.state.readings,
                    &mut self.state.trends,
                );
            }
            self.project_current();
        }
        if ack.fields.0 == 0 {
            if self.host.session.release_sampling() != previous.map(|v| (lease.generation, v)) {
                return Err("missing sampling release");
            }
        } else {
            self.host.session.replace_sampling(lease, previous, id)?;
            #[cfg(feature = "candidate")]
            self.sampler.adapter.install(
                self.host.session.snapshot(),
                lease,
                SamplingPlan {
                    revision: self.host.session.snapshot().revision,
                    ..p
                },
                _extra.ok_or("missing board grant")?,
                Instant::now(),
            )?;
        }
        Ok(ack)
    }
    pub(super) async unsafe fn stop_sampling(&mut self) -> bool {
        let target = self
            .sampler
            .clock
            .map(|c| c.target)
            .unwrap_or(self.host.session.target());
        self.drain_sampler();
        if self.host.session.sampling().is_some()
            && self.change_plan(target, Demand::default()).await.is_err()
        {
            self.disconnected();
            return false;
        }
        true
    }

    // Invoked only by the outer message pump. No IPC during drawing or nested sizing.
    pub(super) async unsafe fn reconcile_sampling(&mut self) -> Result<()> {
        if *self.host.session.phase() != Phase::Active {
            self.disconnected();
            return Ok(());
        }
        if self.sampler.clock.is_some() && !self.bind_timer() {
            return self.timer_failed().await;
        }
        #[cfg(feature = "candidate")]
        let mut keep_history = false; // Only while the original reader is recoverable.
        #[cfg(feature = "candidate")]
        if let Some(view) = self.flight_view(Instant::now()) {
            if view != FlightView::Current
                && self.session_demand().is_none()
                && self.host.session.sampling().is_some()
            {
                self.stop_sampling().await;
                return Ok(());
            }
            if !self.sampler.flight.as_mut().unwrap().done() {
                return Ok(());
            }
            if self.take_sample(false).is_some() {
                self.paint_live()?;
            } else {
                keep_history = self
                    .sampler
                    .held_until
                    .is_some_and(|until| Instant::now() < until);
            }
        }
        let current = self.sampler.clock.filter(|&c| self.current_clock(c));
        #[cfg(feature = "candidate")]
        let current = current.filter(|_| {
            !self.sampler.fan_due
                && !self
                    .sampler
                    .adapter
                    .renew(self.host.session.snapshot(), Instant::now())
        });
        #[cfg(feature = "candidate")]
        if current.is_some() {
            return Ok(());
        }
        // probe.tag is assigned only after named-pipe peer and pair verification.
        // No switch in the UI parser. Inject once, outside dispatch and pending requests.
        #[cfg(not(feature = "candidate"))]
        if let Some(c) = current {
            if self.sampler.ticks < 3 || self.gfx.live.injected.is_some() {
                return Ok(());
            }
            match self.probe.tag.as_deref() {
                Some(LATE_TAG) => {
                    self.gfx.live.injected = Some("late");
                    self.sampler.retired = Some(c);
                    // Renew the same field grant under a fresh plan and timer.
                }
                Some(DISCONNECT_TAG) => {
                    self.gfx.live.injected = Some("disconnect");
                    self.silence();
                    self.exit = Some("simulated_disconnect");
                    return Ok(());
                }
                _ => return Ok(()),
            }
        }
        let Some((target, fields)) = self.session_demand() else {
            if self.sampler.clock.is_none() && self.host.session.sampling().is_none() {
                return Ok(());
            }
            if self.stop_sampling().await
                && self.layouts[self.active].demand.0 != 0
                && self.motion.is_none()
                && IsWindowVisible(self.active_hwnd()).as_bool()
                && !IsIconic(self.active_hwnd()).as_bool()
            {
                self.paint_live()?;
            }
            return Ok(());
        };
        #[cfg(not(feature = "candidate"))]
        let prior = self.sampler.clock.filter(|&c| self.same_topology(c));
        #[cfg(feature = "candidate")]
        let prior = self
            .sampler
            .clock
            .filter(|c| self.continues(*c, target, Instant::now()));
        if let Some(c) = prior {
            self.state
                .trends
                .retain(Demand(c.grant.fields.0 & fields.0));
            #[cfg(feature = "candidate")]
            {
                self.sampler
                    .adapter
                    .retain(&mut self.state.readings, fields, Instant::now());
                self.sampler
                    .adapter
                    .clear_old_mode(self.host.session.snapshot().mode, &mut self.state.readings);
            }
        } else {
            #[cfg(not(feature = "candidate"))]
            let keep_history = false;
            // take_sample already disarmed the rejected reader. The published
            // values remain bounded by held_until while its replacement runs.
            if !keep_history {
                self.silence();
            }
        }
        let Ok(grant) = self.change_plan(target, fields).await else {
            self.disconnected();
            return Ok(());
        };
        if grant.fields.0 == 0 {
            // The authenticated snapshot withdrew this plan in flight.
            // Discard all old readings and let the next pump re-plan.
            self.silence();
            self.paint_live()?;
            return Ok(());
        }
        if !self.bind_timer() {
            return self.timer_failed().await;
        }
        let session = &self.host.session;
        let c = Clock {
            lease: session.lease(),
            target,
            grant,
            profile: session.snapshot().profile,
            running_gpu: session.snapshot().prefs.running_gpu,
            gpu_epoch: session.snapshot().switching.epoch,
            fans: session.snapshot().fans,
            factory_mode: grant
                .fields
                .has(Demand::FACTORY | Demand::CPU_PL1)
                .then_some(session.snapshot().mode),
        };
        self.sampler.clock = Some(c);
        #[cfg(feature = "candidate")]
        {
            let resume = self.sampler.fan_due;
            self.sampler.fan_due = false;
            let changed = prior.is_some_and(|p| factory_refresh(p.factory_mode, c.factory_mode));
            if prior.is_some()
                && self.sampler.cadence.is_some()
                && !changed
                && !self.sampler.custom_refresh
            {
                if resume {
                    self.refresh_readings(c, false)?;
                }
                return Ok(());
            }
        }
        self.refresh_readings(c, true)
    }
    pub(super) async unsafe fn sample_timer(&mut self, hwnd: HWND, timer: usize) -> Result<()> {
        let Some(mut gate) = GATE.get().filter(|g| g.accepts(hwnd, timer)) else {
            self.gfx.live.stale += 1;
            return Ok(());
        };
        gate.restore_period();
        let Some(c) = self.sampler.clock else {
            return Ok(());
        };
        #[cfg(not(feature = "candidate"))]
        if let Some(old) = self.sampler.retired.take() {
            let drops = self.gfx.live.stale;
            self.refresh_readings(old, false)?;
            self.gfx.live.rejected_injection = self.gfx.live.stale > drops;
        }
        #[cfg(feature = "candidate")]
        let c = {
            if self.sampler.defer_board_tick(Instant::now()) {
                return Ok(());
            }
            // Only the outer pump can request a fresh EC frame. Never poll IPC
            // from WM_MOVING/WM_SIZING; those slots hold the last valid RPM.
            let now = Instant::now();
            let renew = self
                .sampler
                .adapter
                .renew(self.host.session.snapshot(), now);
            if (renew || (board_tick(c) && self.sampler.consumed_board == Some(c.grant.id)))
                && Cadence::at(self.sampler.cadence, now, false, gate.period_ms).is_some()
            {
                if !request_fan_frame(&mut self.sampler.fan_due, link::busy(&mut self.host)) {
                    return Ok(());
                }
                return self.reconcile_sampling().await;
            }
            let Some(clock) = self.sampler.clock else {
                return Ok(());
            };
            clock
        };
        self.refresh_readings(c, false)
    }
    // Nested dispatch never waits, draws, releases a driver or enters the pipe.
    // Only WM_TIMER can offer another tick to the already-running reader.
    unsafe fn modal_sample(&mut self, gate: Gate, timer: bool) {
        let Some(clock) = self.sampler.clock.filter(|_| {
            GATE.get()
                .is_some_and(|g| g.hwnd == gate.hwnd && g.timer == gate.timer)
        }) else {
            return;
        };
        let gaps = self.gfx.live.gap_slots;
        #[cfg(feature = "candidate")]
        {
            let now = Instant::now();
            if let Some(view) = self.flight_view(now) {
                match view {
                    FlightView::Current => (),
                    FlightView::Renew => return,
                    FlightView::Revoked => {
                        self.disarm_clock();
                        return;
                    }
                }
            } else if self.sampler.adapter.expired(now) || !self.current_clock(clock) {
                // The outer pump renews a changed mode. Never sample its
                // predecessor or clear still-authorized graphs in the meantime.
                let s = self.host.session.snapshot();
                if self.same_topology(clock) && self.continues(clock, clock.target, now) {
                    self.sampler
                        .adapter
                        .clear_old_mode(s.mode, &mut self.state.readings);
                    return;
                }
                // Drop the reader only after leaving the modal callback.
                self.disarm_clock();
                self.sampler.clear_published(&mut self.state);
                return;
            }
            self.sampler.fan_due |= board_tick(clock);
            let accepted = self
                .sampler
                .flight
                .as_mut()
                .is_some_and(first::Flight::done)
                && self.take_sample(true).is_some();
            if timer && self.sampler.worker.is_some() && self.sampler.flight.is_none() {
                self.accept_reading(clock, false, true);
            }
            if !accepted {
                return;
            }
        }
        #[cfg(not(feature = "candidate"))]
        if !timer || !self.accept_reading(clock, false, true) {
            return;
        }
        self.gfx.live.modal_accepted += 1;
        self.gfx.live.modal_gap_slots += self.gfx.live.gap_slots - gaps;
        self.sampler.pending_frame = Some(gate.hwnd);
        self.gfx.live.modal_paint_deferred += 1;
    }

    pub(super) fn discard_blocked_pulse(&self) {
        if let Some(g) = GATE
            .get()
            .filter(|g| g.pending && shell::lifecycle_pending(g.hwnd))
        {
            GATE.set(Some(Gate {
                pending: false,
                ..g
            }));
        }
    }

    // Only the outer pump can retry a failed frame. refresh(false) would skip
    // a same-size GPU target even if the retained commands had already changed.
    pub(super) unsafe fn finish_modal_samples(&mut self) -> Result<()> {
        self.gfx.live.modal_timers += TIMERS.take();
        self.gfx.live.modal_due_checks += CHECKS.take();
        self.gfx.live.modal_conflicts += CONFLICTS.take();
        if self.exit.is_some() {
            return Ok(());
        }
        if let Some(g) = GATE.get().filter(|g| g.pending) {
            GATE.set(Some(Gate {
                pending: false,
                ..g
            }));
            self.modal_sample(g, false);
        }
        if let Some(hwnd) = self.sampler.pending_frame {
            if self.live_visible()
                && self.active_hwnd() == hwnd
                && self.sampler.clock.is_some_and(|c| self.current_clock(c))
                && !shell::lifecycle_pending(hwnd)
            {
                self.render(self.active)?;
            }
        }
        Ok(())
    }

    #[cfg(feature = "candidate")]
    unsafe fn take_sample(&mut self, modal: bool) -> Option<()> {
        let flight = self.sampler.flight.as_ref()?;
        let c = flight.clock;
        let now = Instant::now();
        let s = self.host.session.snapshot();
        if !self.current_clock(c) || !flight.accepts(self.sampler.clock, s, now) {
            if modal {
                return None;
            }
            self.gfx.live.stale += 1;
            let mut flight = self.sampler.flight.take()?;
            if self.sampler.clock == Some(c)
                && self.same_topology(c)
                && now < flight.expires
                && flight.recover(&mut self.sampler.adapter, s, now)
            {
                self.sampler.held_until.get_or_insert(flight.expires);
                self.disarm_clock();
            } else {
                self.silence();
            }
            return None;
        }
        let mut flight = self.sampler.flight.take()?;
        let reading = flight.collect(&mut self.sampler.adapter)?;
        self.commit_reading(c, flight.slot, reading);
        Some(())
    }
    unsafe fn refresh_readings(&mut self, c: Clock, first: bool) -> Result<()> {
        if self.accept_reading(c, first, false) {
            self.paint_live()?;
        }
        Ok(())
    }
    unsafe fn accept_reading(&mut self, c: Clock, first: bool, modal: bool) -> bool {
        #[cfg(feature = "candidate")]
        if self.sampler.flight.is_some() {
            return false;
        }
        if !self.current_clock(c) || (modal && shell::lifecycle_pending(self.active_hwnd())) {
            self.gfx.live.stale += 1;
            return false;
        }
        let Some((cadence, advance)) = Cadence::at(
            self.sampler.cadence,
            Instant::now(),
            first,
            self.host.session.snapshot().options.panel.sample_ms,
        ) else {
            self.gfx.live.duplicate_drops += 1;
            return false;
        };
        #[cfg(feature = "candidate")]
        let fresh_board = board_is_fresh(c, self.sampler.consumed_board);
        #[cfg(not(feature = "candidate"))]
        let fresh_board = true;
        let tick = self.sampler.step.saturating_add(advance);
        let snapshot = self.host.session.snapshot();
        let slot = Slot {
            cadence,
            advance,
            tick,
            first,
            fresh_board,
        };
        #[cfg(not(feature = "candidate"))]
        let revision = snapshot.revision;
        #[cfg(feature = "candidate")]
        {
            if self.sampler.adapter.expired(cadence.last_read) {
                self.silence();
                return true;
            }
            if !self.sampler.adapter.valid_frame(snapshot)
                || !self.continues(c, c.target, cadence.last_read)
            {
                self.gfx.live.stale += 1;
                return false;
            }
        }
        // Stage the cache with the sample. A rejected result must not seed the next tick.
        #[cfg(not(feature = "candidate"))]
        let mut adapter = self.sampler.adapter;
        #[cfg(feature = "candidate")]
        {
            if self.sampler.launch(c, snapshot, slot).is_err() {
                self.silence();
                self.sampler.failed = true;
                self.state.notice = Some("采样任务不可用");
                eprintln!("sampling.first unavailable");
            }
            false
        }
        #[cfg(not(feature = "candidate"))]
        {
            let Some(next) = adapter.read_with_board(
                snapshot,
                c.lease,
                c.target,
                c.grant,
                tick,
                cadence.last_read,
                self.probe.tag.as_deref(),
                fresh_board,
            ) else {
                self.gfx.live.stale += 1;
                return false;
            };
            if !self.current_clock(c) || self.host.session.snapshot().revision != revision {
                self.gfx.live.stale += 1;
                return false;
            }
            self.sampler.adapter = adapter;
            self.commit_reading(c, slot, next);
            true
        }
    }
    fn commit_reading(&mut self, c: Clock, slot: Slot, next: Readings) {
        let Slot {
            cadence,
            advance,
            tick,
            first,
            fresh_board,
        } = slot;
        self.sampler.cadence = Some(cadence);
        if let Some(gate) = GATE.get() {
            GATE.set(Some(Gate {
                check_from: cadence.last_read,
                pending: false,
                ..gate
            }));
        }
        self.gfx.live.gap_slots = self
            .gfx
            .live
            .gap_slots
            .saturating_add(advance.saturating_sub(1));
        self.sampler.step = tick;
        if !first {
            self.sampler.ticks += 1;
        }
        #[cfg(feature = "candidate")]
        {
            self.sampler.held_until = None;
            if board_tick(c) && fresh_board {
                self.sampler.consumed_board = Some(c.grant.id);
            }
        }
        let mut next = next;
        if c.grant.fields.has(Demand::BATTERY) {
            next.charge_trend = self.state.readings.charge_trend;
            next.charge_trend.observe(
                self.state.charge_status,
                c.grant.id,
                cadence.last_read,
                next.battery,
                next.plugged,
            );
        }
        publish_reading(&mut self.state, c.grant.fields, tick, next, fresh_board);
        if std::mem::take(&mut self.sampler.custom_refresh)
            && self.state.mode == 3
            && advance == 2
            && fresh_board
        {
            self.state.trends.join_custom_transition();
        }
    }
    unsafe fn live_visible(&self) -> bool {
        paint_allowed(self.moving(), &self.layouts[self.active], || {
            uia::visible(self.active_hwnd())
        })
    }
    pub(super) unsafe fn paint_live(&mut self) -> Result<bool> {
        if !self.live_visible() {
            self.gfx.live.coalesced += 1;
            return Ok(false);
        }
        let i = self.active;
        let hwnd = self.active_hwnd();
        let (w, h, dpi) = self.sizes[i];
        if dpi == 0 || w == 0 || h == 0 || self.dimensions(i)? != self.sizes[i] {
            self.gfx.live.stale += 1;
            return Ok(false);
        }
        let before = view::layout_counts();
        let damage = self.layouts[i].refresh_live(&self.state);
        let scene = Scene {
            size: (w, h),
            dpi,
            layout: &self.layouts[i],
            mica: self.mica[i],
            contrast: self.state.contrast,
            dark: self.state.dark,
        };
        self.gfx.draw_live(i, hwnd, &scene, damage)?;
        uia::live(hwnd, &self.state);
        let after = view::layout_counts();
        self.gfx.live.layouts += after.0 - before.0;
        self.gfx.live.grids += after.1 - before.1;
        self.check_backdrop();
        Ok(true)
    }
}

#[cfg(test)]
#[test]
fn session_fields_are_independent_of_viewport_and_paint_eligibility() {
    use openme_protocol::{FanTopology, GpuStatus, SessionGeneration};
    let lease = OperationLease {
        generation: SessionGeneration(1),
        serial: 1,
    };
    let mut snap = openme_core_domain::SimHost::isolated(0, lease)
        .unwrap()
        .current()
        .clone();
    let grant = session_fields(&snap).unwrap();
    assert_eq!(grant.0, Target::Full);
    let mut state = State::default();
    for (full, page, scroll) in [
        (false, Page::Overview, 0.),
        (true, Page::Overview, 0.),
        (true, Page::Overview, 1000.),
        (true, Page::Tuning, 0.),
        (true, Page::Settings, 0.),
        (true, Page::Overview, 0.),
    ] {
        state.page = page;
        state.scroll[1] = scroll;
        let l = Layout::new(full, 920., 600., &state);
        assert!(!paint_allowed(true, &l, || panic!()));
        assert!(!paint_allowed(false, &l, || false));
        assert_eq!(paint_allowed(false, &l, || true), l.has_live());
        if page == Page::Tuning || page == Page::Settings {
            assert!(!l.has_live());
        }
        assert_eq!(session_fields(&snap), Some(grant));
    }
    snap.prefs.running_gpu = 0;
    snap.fans = FanTopology::Single;
    snap.mode = 3;
    let (_, fields) = session_fields(&snap).unwrap();
    assert!(!fields.has(Demand::GPU_FIELDS | Demand::SECOND_FAN | Demand::FACTORY));
    snap.profile = 2;
    let (t, fields) = session_fields(&snap).unwrap();
    assert!(!snap.permission(t, fields, 1).sample_gpu);
    snap.switching.status = GpuStatus::Unconfirmed;
    assert!(session_fields(&snap).is_none());
}

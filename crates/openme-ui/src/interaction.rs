//! UI-thread coalescing: a single capture owner and one in-flight command.
use super::*;
use openme_protocol::{unix_ms, OperationLease, Outcome, TRIAL_MS};
use std::time::{Duration, Instant};

pub(super) const INPUT_TIMER: usize = 6;
pub(super) const TRIAL_TIMER: usize = 7;
pub(super) const PICK_TIMER: usize = 9;
const PICK_MS: u32 = 96;

// One UI-thread slot for the lifetime of this capture. The clock does not
// restart when motion replaces a pending sample.
pub(super) struct PickStream {
    lease: OperationLease,
    profile: usize,
    pending: Option<u32>,
    confirmed: Option<u32>,
    due: Instant,
}
impl PickStream {
    fn new(lease: OperationLease, profile: usize, now: Instant) -> Self {
        Self {
            lease,
            profile,
            pending: None,
            confirmed: None,
            due: now + Duration::from_millis(PICK_MS.into()),
        }
    }
    fn queue(&mut self, rgb: u32) -> bool {
        self.pending.replace(rgb).is_none()
    }
    fn take_due(&mut self, now: Instant) -> Option<u32> {
        if now < self.due {
            return None;
        }
        let value = self.pending.take()?;
        self.due = now + Duration::from_millis(PICK_MS.into());
        Some(value)
    }
    pub(super) fn terminal(&self, rgb: u32) -> Option<u32> {
        (Some(rgb) != self.confirmed).then_some(rgb)
    }
    fn enabled(s: &State) -> bool {
        s.candidate
            && s.page == Page::Devices
            && s.details.zone.is_none()
            && s.lighting.keyboard == openme_protocol::KeyboardCapability::SingleZone
    }
    fn cancel(slot: &mut Option<Self>, s: &mut State) -> bool {
        let Some(stream) = slot.take() else {
            return false;
        };
        let rgb = s.picker_rgb();
        if let Some(p) = &mut s.details.picker {
            if p.cancel() && stream.confirmed.is_some() {
                if let Some(rgb) = rgb {
                    p.sync(rgb);
                }
            }
        }
        true
    }
}
#[test]
fn picker_loss_discards_the_slot_and_restores_last_confirmation() {
    let mut s = State::default();
    s.page = Page::Devices;
    s.lighting.keyboard = openme_protocol::KeyboardCapability::SingleZone;
    s.candidate = false;
    assert!(!PickStream::enabled(&s));
    s.candidate = true;
    assert!(PickStream::enabled(&s));
    let mut picker = view::Picker::new(0xff0000);
    picker.begin();
    picker.sync(0x00ff00);
    s.details.picker = Some(picker);
    s.details.prefs.custom_rgb = Some(0x0000ff);
    let lease = OperationLease {
        serial: 1,
        generation: openme_protocol::SessionGeneration(1),
    };
    let mut stream = PickStream::new(lease, 0, Instant::now());
    stream.confirmed = Some(0x0000ff);
    stream.queue(0x00ff00);
    let mut slot = Some(stream);
    assert!(PickStream::cancel(&mut slot, &mut s));
    assert!(slot.is_none());
    assert!(!PickStream::cancel(&mut slot, &mut s));
    let picker = s.details.picker.as_mut().unwrap();
    assert_eq!(picker.finish(), None);
    picker.begin();
    assert_eq!(picker.preview(), Some(0x0000ff));
    s.page = Page::Overview;
    assert!(!PickStream::enabled(&s));
    s.page = Page::Devices;
    s.lighting.keyboard = openme_protocol::KeyboardCapability::FourZone;
    assert!(!PickStream::enabled(&s));
}
#[test]
fn picker_coalesces_without_extending_deadlines_and_deduplicates_release() {
    let start = Instant::now();
    let lease = OperationLease {
        serial: 1,
        generation: openme_protocol::SessionGeneration(1),
    };
    let mut stream = PickStream::new(lease, 0, start);
    assert!(stream.queue(0x0000ff));
    assert!(!stream.queue(0xff0000));
    assert_eq!(stream.take_due(start + Duration::from_millis(95)), None);
    assert_eq!(
        stream.take_due(start + Duration::from_millis(96)),
        Some(0xff0000)
    );
    assert_eq!(stream.take_due(start + Duration::from_millis(96)), None);
    stream.confirmed = Some(0xff0000);
    assert!(stream.queue(0x00ff00));
    assert_eq!(stream.terminal(0xff0000), None);
    assert_eq!(stream.terminal(0), Some(0));
    assert_eq!(stream.take_due(start + Duration::from_millis(191)), None);
    assert_eq!(
        stream.take_due(start + Duration::from_millis(192)),
        Some(0x00ff00)
    );
    stream.confirmed = Some(0);
    assert_eq!(stream.terminal(0), None);
}
pub(super) struct InputWindow {
    lease: OperationLease,
    view: usize,
    page: Page,
    profile: usize,
    action: Action,
    edit: u64,
    value: i32,
    due: Instant,
}
// Record the requested step too: the provider may have confirmed a rounded
// value. Releasing the pointer at the same position must not issue it again.
#[derive(Default)]
pub(super) struct LevelDrag {
    last: Option<(i32, i32)>,
    next: Option<Instant>,
    unchanged: Option<LevelRetry>,
    deferred: Option<i32>,
}
impl LevelDrag {
    pub(super) fn moved(&mut self, value: i32) {
        if self.deferred.is_some_and(|v| v != value)
            || self.unchanged.as_ref().is_some_and(|r| r.target != value)
        {
            self.deferred = None;
            self.unchanged = None;
            self.last = None;
        }
    }
    pub(super) fn finish(&mut self, notice: &mut Option<&'static str>) -> Option<LevelRetry> {
        let retry = self.unchanged.take();
        if self.deferred.take().is_some() && retry.is_none() {
            *notice = Some(binding::LEVEL_UNKNOWN);
        }
        retry
    }
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
    fn due(&self, now: Instant) -> Instant {
        self.next.unwrap_or(now).max(now)
    }
    fn sent(&mut self, requested: i32, observed: i32, started: Instant) {
        self.last = Some((requested, observed));
        // Include driver latency in the interval. Never replay missed ticks.
        self.next = Some(
            started + Duration::from_millis(InputWindow::interval(Action::Slider, true).into()),
        );
    }
    fn redundant(&self, requested: i32, observed: i32) -> bool {
        requested == observed || self.last == Some((requested, observed))
    }
}
// Only an authenticated Unknown receipt publishing the *next* revision
// with the old level can qualify. A transport error has no such evidence.
pub(super) struct LevelRetry {
    lease: OperationLease,
    view: usize,
    page: Page,
    revision: u64,
    old: i32,
    target: i32,
}
impl LevelRetry {
    fn confirmed_unchanged(
        self,
        outcome: Option<Outcome>,
        revision: u64,
        actual: i32,
    ) -> Option<Self> {
        (outcome == Some(Outcome::Unknown)
            && self.revision.checked_add(1) == Some(revision)
            && (10..=100).contains(&self.old)
            && actual == self.old
            && self.target != self.old)
            .then_some(Self { revision, ..self })
    }
    pub(super) fn intervenes(event: &Event) -> bool {
        matches!(
            event,
            Event::Mouse(WM_LBUTTONDOWN, ..)
                | Event::Key(..)
                | Event::Edit(..)
                | Event::Accessibility
                | Event::Switch
                | Event::LostFocus
                | Event::Close
                | Event::Visibility(false)
                | Event::Settings
                | Event::Dismiss
        )
    }
}
impl InputWindow {
    fn interval(action: Action, candidate: bool) -> u32 {
        if action == Action::Slider && candidate {
            72
        } else if action == Action::Slider {
            70
        } else {
            100
        }
    }
    fn merge(&mut self, edit: u64, value: i32, now: Instant, _candidate: bool) -> bool {
        self.value = value;
        self.edit = edit;
        now >= self.due
    }
    fn take_due(pending: &mut Option<Self>, timer: Option<Instant>) -> Option<Self> {
        // Explicit settlement has no deadline. Taking the window
        // before awaiting the receipt makes later timer messages harmless.
        let due = pending.as_ref()?.due;
        if timer.is_some_and(|now| now < due) {
            return None;
        }
        pending.take()
    }
}
#[test]
fn brightness_coalesces_until_timer_or_terminal_input() {
    let now = Instant::now();
    let ms = InputWindow::interval(Action::Slider, false);
    assert_eq!(ms, 70);
    for terminal in [true, false] {
        let mut pending = Some(InputWindow {
            lease: OperationLease {
                serial: 1,
                generation: openme_protocol::SessionGeneration(1),
            },
            view: 0,
            page: Page::Overview,
            profile: 0,
            action: Action::Slider,
            edit: 1,
            value: 55,
            due: now + Duration::from_millis(ms.into()),
        });
        let early = now + Duration::from_millis(69);
        assert!(!pending.as_mut().unwrap().merge(2, 63, early, false));
        assert!(InputWindow::take_due(&mut pending, Some(early)).is_none());
        let deadline = now + Duration::from_millis(70);
        let settled = InputWindow::take_due(&mut pending, (!terminal).then_some(deadline)).unwrap();
        assert_eq!((settled.edit, settled.value), (2, 63));
        assert!(InputWindow::take_due(&mut pending, None).is_none());
        assert!(InputWindow::take_due(&mut pending, Some(deadline)).is_none());
    }
}
#[test]
fn candidate_brightness_ticks_during_motion_and_settles_once() {
    let now = Instant::now();
    let ms = Duration::from_millis;
    let mut drag = LevelDrag::default();
    assert_eq!(drag.due(now), now);
    drag.sent(10, 10, now);
    assert_eq!(InputWindow::interval(Action::Slider, true), 72);
    assert_eq!(InputWindow::interval(Action::Light, true), 100);
    let mut pending = Some(InputWindow {
        lease: OperationLease {
            serial: 1,
            generation: openme_protocol::SessionGeneration(1),
        },
        view: 0,
        page: Page::Overview,
        profile: 0,
        action: Action::Slider,
        edit: 1,
        value: 10,
        due: drag.due(now + ms(1)),
    });
    for i in 1..=36 {
        let t = now + ms(i * 8);
        let ready = pending.as_mut().unwrap().merge(i, 10 + i as i32, t, true);
        assert_eq!(ready, i % 9 == 0);
        if let Some(mut sent) = InputWindow::take_due(&mut pending, Some(t)) {
            assert!(ready);
            assert_eq!(sent.value, 10 + i as i32);
            drag.sent(sent.value, sent.value, t);
            sent.due = drag.due(t + ms(8));
            pending = Some(sent);
        }
    }
    let t = now + ms(300);
    assert!(!pending.as_mut().unwrap().merge(37, 93, t, true));
    assert_eq!(InputWindow::take_due(&mut pending, None).unwrap().value, 93);
    assert!(InputWindow::take_due(&mut pending, Some(now + ms(360))).is_none());
    drag.sent(93, 90, t);
    assert!(drag.redundant(93, 90));
    assert!(!drag.redundant(94, 90));
    assert!(!drag.redundant(93, 75));
    drag.reset();
    assert!(!drag.redundant(93, 90));
    assert!(drag.redundant(90, 90));
}
#[test]
fn slow_brightness_receipt_allows_one_latest_step_without_catch_up() {
    let now = Instant::now();
    let mut drag = LevelDrag::default();
    let reply = now + Duration::from_millis(240);
    drag.sent(85, 80, now);
    assert_eq!(drag.due(reply), reply);
    let mut pending = Some(InputWindow {
        lease: OperationLease {
            serial: 1,
            generation: openme_protocol::SessionGeneration(1),
        },
        view: 0,
        page: Page::Overview,
        profile: 0,
        action: Action::Slider,
        edit: 1,
        value: 85,
        due: drag.due(reply),
    });
    for i in 2..=30 {
        pending
            .as_mut()
            .unwrap()
            .merge(i, i as i32 + 10, reply, true);
    }
    let latest = InputWindow::take_due(&mut pending, Some(reply)).unwrap();
    assert_eq!((latest.edit, latest.value), (30, 40));
    drag.sent(latest.value, 40, reply);
    assert_eq!(drag.due(reply), reply + Duration::from_millis(72));
    assert!(InputWindow::take_due(&mut pending, None).is_none());
    drag.reset();
    assert_eq!(drag.due(reply), reply);
}
#[test]
fn level_retry_needs_an_unchanged_failure_at_the_next_revision() {
    let request = || LevelRetry {
        lease: OperationLease {
            serial: 1,
            generation: openme_protocol::SessionGeneration(1),
        },
        view: 0,
        page: Page::Overview,
        revision: 7,
        old: 40,
        target: 41,
    };
    for (outcome, revision, value) in [
        (None, 8, 40),
        (Some(Outcome::Rejected), 8, 40),
        (Some(Outcome::ReadbackConfirmed), 8, 40),
        (Some(Outcome::Unknown), 7, 40),
        (Some(Outcome::Unknown), 9, 40),
        (Some(Outcome::Unknown), 8, -1),
        (Some(Outcome::Unknown), 8, 39),
    ] {
        assert!(request()
            .confirmed_unchanged(outcome, revision, value)
            .is_none());
    }
    let unchanged = || request().confirmed_unchanged(Some(Outcome::Unknown), 8, 40);
    let mut drag = LevelDrag::default();
    drag.unchanged = unchanged();
    drag.moved(43);
    assert!(drag.finish(&mut None).is_none());
    drag.unchanged = unchanged();
    drag.reset();
    assert!(drag.finish(&mut None).is_none());
    drag.unchanged = unchanged();
    drag.moved(41);
    let mut notice = Some(binding::LEVEL_UNKNOWN);
    drag.deferred =
        defer_level_notice(&mut notice, Some(Outcome::Unknown), true, true, true).then_some(41);
    assert_eq!(drag.finish(&mut notice).unwrap().target, 41);
    assert!(notice.is_none());
    notice = Some(binding::LEVEL_UNKNOWN);
    assert!(!defer_level_notice(
        &mut notice,
        Some(Outcome::Unknown),
        true,
        true,
        false
    ));
    assert_eq!(notice, Some(binding::LEVEL_UNKNOWN));
    assert!(drag.finish(&mut None).is_none());
    assert!(LevelRetry::intervenes(&Event::Mouse(
        WM_LBUTTONDOWN,
        0.,
        0.
    )));
    assert!(LevelRetry::intervenes(&Event::LostFocus));
    assert!(LevelRetry::intervenes(&Event::Switch));
    assert!(!LevelRetry::intervenes(&Event::Paint));
}

// Only the slider or an armed first attempt may defer this exact warning.
// The ordinary (last) retry goes through binding::submit and always reports failure.
fn defer_level_notice(
    notice: &mut Option<&'static str>,
    outcome: Option<Outcome>,
    active: bool,
    available: bool,
    pending: bool,
) -> bool {
    if active
        && available
        && pending
        && outcome == Some(Outcome::Unknown)
        && *notice == Some(binding::LEVEL_UNKNOWN)
    {
        *notice = None;
        true
    } else {
        false
    }
}
#[test]
fn level_warning_settles_on_release_or_last_attempt() {
    let warning = Some(binding::LEVEL_UNKNOWN);
    let unknown = Some(Outcome::Unknown);
    for (active, available, pending, outcome) in [
        (false, true, true, unknown),
        (true, false, true, unknown),
        (true, true, false, unknown),
        (true, true, true, Some(Outcome::Rejected)),
        (true, true, true, None),
    ] {
        let mut notice = warning;
        assert!(!defer_level_notice(
            &mut notice,
            outcome,
            active,
            available,
            pending
        ));
        assert_eq!(notice, warning);
    }
    let mut notice = Some("请求未被接受");
    assert!(!defer_level_notice(&mut notice, unknown, true, true, true));
    let mut drag = LevelDrag::default();
    for release in [41, 42] {
        notice = warning;
        drag.deferred = defer_level_notice(&mut notice, unknown, true, true, true).then_some(41);
        assert_eq!(notice, None);
        drag.moved(release);
        assert!(drag.finish(&mut notice).is_none());
        assert_eq!(notice, if release == 41 { warning } else { None });
    }
}

// drive() wakes on either a pipe completion or a USER32 message. Only paint
// on those existing wakes. Never dispatch events or issue a second command.
async fn preview_while_pending<T>(
    work: impl std::future::Future<Output = T>,
    mut preview: impl FnMut(),
) -> T {
    let mut work = std::pin::pin!(work);
    std::future::poll_fn(|cx| {
        let result = work.as_mut().poll(cx);
        if result.is_pending() {
            preview();
        }
        result
    })
    .await
}

#[test]
fn q56_pending_receipt_allows_preview_without_restarting_work() {
    use std::future::{poll_fn, Future};
    use std::task::{Context, Poll, Waker};
    let mut starts = 0;
    let mut paints = 0;
    {
        let work = async {
            starts += 1;
            let mut ticks = 0;
            poll_fn(|_| {
                ticks += 1;
                if ticks < 3 {
                    Poll::Pending
                } else {
                    Poll::Ready(Outcome::Unknown)
                }
            })
            .await
        };
        let mut task = std::pin::pin!(preview_while_pending(work, || paints += 1));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(task.as_mut().poll(&mut cx).is_pending());
        assert!(task.as_mut().poll(&mut cx).is_pending());
        assert_eq!(task.as_mut().poll(&mut cx), Poll::Ready(Outcome::Unknown));
    }
    assert_eq!((starts, paints), (1, 2));
}

impl App {
    // Only an unsubmitted pointer edit can use this path. A receipt, a
    // capture change or a release always gets the normal state projection.
    pub(super) unsafe fn paint_pending_brightness(&mut self, i: usize) -> Result<bool> {
        if i != 1 || i != self.active || self.input.is_none() || !self.candidate_slider() {
            return Ok(false);
        }
        let hwnd = self.windows.0[i];
        let (w, h, dpi) = self.sizes[i];
        if dpi == 0 || GetCapture() != hwnd || self.dimensions(i)? != (w, h, dpi) {
            return Ok(false);
        }
        let Some(region) = self.layouts[i].preview_brightness(self.state.value) else {
            return Ok(false);
        };
        let scene = Scene {
            size: (w, h),
            dpi,
            layout: &self.layouts[i],
            mica: self.mica[i],
            contrast: self.state.contrast,
            dark: self.state.dark,
        };
        self.gfx.draw_control(i, hwnd, &scene, region)?;
        self.check_backdrop();
        self.publish_view(false);
        Ok(true)
    }

    pub(super) async fn submit_level(&mut self, target: i32, dragging: bool) -> bool {
        let snap = self.host.session.snapshot();
        let pending = LevelRetry {
            lease: self.host.session.lease(),
            view: self.active,
            page: self.state.page,
            revision: snap.revision.0,
            old: snap.brightness,
            target,
        };
        let mut outcome = None;
        let i = self.active;
        let hwnd = self.windows.0[i];
        let (w, h, dpi) = self.sizes[i];
        let (contrast, dark) = (self.state.contrast, self.state.dark);
        let work = binding::submit_with_outcome(
            &mut self.host,
            &mut self.state,
            Command::Brightness(target),
            &mut outcome,
        );
        let accepted = if dragging && i == 1 && dpi != 0 && self.motion.is_none() {
            let layout = &mut self.layouts[i];
            let mut painted = None;
            let mut failed = false;
            preview_while_pending(work, || unsafe {
                if failed || GetCapture() != hwnd || shell::lifecycle_pending(hwnd) {
                    return;
                }
                let value = shell::queued_drag_x(hwnd)
                    .and_then(|x| layout.brightness_at(x))
                    .unwrap_or(target);
                if painted == Some(value) {
                    return;
                }
                painted = Some(value);
                if let Some(region) = layout.preview_brightness(value) {
                    let scene = Scene {
                        size: (w, h),
                        dpi,
                        layout,
                        mica: self.mica[i],
                        contrast,
                        dark,
                    };
                    // Always finish the receipt. Normal rendering after settlement
                    // owns graphics recovery and error propagation.
                    failed = self.gfx.draw_control(i, hwnd, &scene, region).is_err();
                }
            })
            .await
        } else {
            work.await
        };
        let snap = self.host.session.snapshot();
        let active = self.host.session.phase() == &Phase::Active;
        let available = self.state.brightness_available();
        let unchanged = pending
            .confirmed_unchanged(outcome, snap.revision.0, snap.brightness)
            .filter(|_| active && available);
        let deferred = defer_level_notice(
            &mut self.state.notice,
            outcome,
            active,
            available,
            dragging || unchanged.is_some(),
        );
        if dragging {
            self.level_drag.deferred = deferred.then_some(target);
            self.level_drag.unchanged = unchanged;
        } else {
            self.level_retry = unchanged;
        }
        accepted
    }

    // Drain the input queued while awaiting the original receipt first.
    // Take before awaiting and use ordinary submit: no recursive retry.
    pub(super) async unsafe fn retry_terminal_level(&mut self) -> Result<()> {
        let Some(r) = self.level_retry.take() else {
            return Ok(());
        };
        let session = &self.host.session;
        let snap = session.snapshot();
        if self.exit.is_some()
            || self.dragging
            || self.input.is_some()
            || self.moving()
            || self.active != r.view
            || self.state.page != r.page
            || session.phase() != &Phase::Active
            || session.lease() != r.lease
            || snap.revision.0 != r.revision
            || snap.brightness != r.old
            || !self.state.brightness_available()
            || shell::lifecycle_pending(self.active_hwnd())
        {
            if self.exit.is_none() && !self.dragging && self.state.notice.is_none() {
                self.state.notice = Some(binding::LEVEL_UNKNOWN);
                let _ = SetTimer(self.active_hwnd(), shell::NOTICE, 1800, None);
                return self.render(self.active);
            }
            return Ok(());
        }
        submit(
            &mut self.host,
            &mut self.state,
            Command::Brightness(r.target),
        )
        .await;
        // The retry runs after drain's per-event notice timer.
        if self.state.notice.is_some() {
            let _ = SetTimer(self.active_hwnd(), shell::NOTICE, 1800, None);
        }
        self.render(self.active)
    }

    pub(super) fn candidate_slider(&self) -> bool {
        self.state.candidate && self.dragging && self.state.focus == Action::Slider
    }
    pub(super) fn begin_pick(&mut self) {
        if PickStream::enabled(&self.state) {
            self.pick_stream = Some(PickStream::new(
                self.host.session.lease(),
                self.host.session.snapshot().profile,
                Instant::now(),
            ));
        }
    }
    pub(super) fn pick_valid(&self, hwnd: HWND) -> bool {
        let session = &self.host.session;
        self.dragging
            && self.active == 1
            && hwnd == self.active_hwnd()
            && matches!(self.state.focus, Action::Pick(_))
            && PickStream::enabled(&self.state)
            && session.phase() == &Phase::Active
            && self.pick_stream.as_ref().is_some_and(|p| {
                p.lease == session.lease() && p.profile == session.snapshot().profile
            })
    }
    pub(super) unsafe fn cancel_pick(&mut self) {
        if PickStream::cancel(&mut self.pick_stream, &mut self.state) {
            let _ = KillTimer(self.windows.0[1], PICK_TIMER);
        }
    }
    pub(super) async unsafe fn pick_sample(&mut self, hwnd: HWND, moved: bool) -> bool {
        if self.pick_stream.is_none() {
            return false;
        }
        if !self.pick_valid(hwnd) || GetCapture() != hwnd {
            self.release_capture();
            return true;
        }
        let Some(rgb) = self.state.details.picker.as_ref().and_then(|p| p.preview()) else {
            self.release_capture();
            return true;
        };
        let stream = self.pick_stream.as_mut().unwrap();
        let arm = moved && stream.queue(rgb);
        let now = Instant::now();
        let Some(color) = stream.take_due(now) else {
            if arm {
                let ms = stream
                    .due
                    .saturating_duration_since(now)
                    .as_nanos()
                    .div_ceil(1_000_000) as u32;
                if SetTimer(hwnd, PICK_TIMER, ms.max(1), None) == 0 {
                    self.release_capture();
                    self.state.notice = Some("取色计时器不可用，已取消拖动");
                    return true;
                }
            }
            return false;
        };
        let _ = KillTimer(hwnd, PICK_TIMER);
        if stream.confirmed == Some(color) {
            return false;
        }
        // Input messages only enqueue during submit. A failed write ends this
        // gesture so a queued button-up cannot replay an uncertain command.
        if self.commit_rgb(color).await {
            self.pick_stream.as_mut().unwrap().confirmed = Some(color);
        } else {
            self.release_capture();
        }
        true
    }
    fn show_intent(&mut self) {
        if let Some(p) = &self.input {
            if p.action == Action::Slider {
                self.state.value = p.value;
            } else {
                self.state.light = p.value;
            }
        }
    }
    pub(super) unsafe fn cancel_input(&mut self) {
        if let Some(p) = self.input.take() {
            let _ = KillTimer(self.windows.0[p.view], INPUT_TIMER);
            self.state.value = self.host.session.snapshot().brightness;
            self.state.light = self.host.session.snapshot().light;
        }
    }
    pub(super) async unsafe fn flush_input(&mut self) -> bool {
        self.settle_input(None).await
    }
    async unsafe fn settle_input(&mut self, timer: Option<Instant>) -> bool {
        let Some(p) = InputWindow::take_due(&mut self.input, timer) else {
            return false;
        };
        let _ = KillTimer(self.windows.0[p.view], INPUT_TIMER);
        let session = &self.host.session;
        let fact = session.snapshot();
        let lcd = self.state.candidate && p.action == Action::Slider;
        self.state.value = fact.brightness;
        self.state.light = fact.light;
        if session.phase() != &Phase::Active
            || session.lease() != p.lease
            || self.active != p.view
            || p.page != self.state.page
            || p.profile != fact.profile
            || p.edit != self.edit_id
            || (lcd && (!self.candidate_slider() || GetCapture() != self.active_hwnd()))
        {
            if lcd {
                self.release_capture();
            }
            return true;
        }
        if lcd && self.level_drag.redundant(p.value, fact.brightness) {
            return true;
        }
        if let Some(cmd) = binding::slider(&self.state, p.action, p.value) {
            let started = Instant::now();
            let accepted = if lcd {
                self.submit_level(p.value, true).await
            } else {
                submit(&mut self.host, &mut self.state, cmd).await
            };
            if lcd {
                self.level_drag
                    .sent(p.value, self.host.session.snapshot().brightness, started);
            }
            if !accepted {
                binding::project(&mut self.state, self.host.session.snapshot());
                // A timer sample cannot arm a retry until a matching mouse-up.
                if !lcd
                    || self.host.session.phase() != &Phase::Active
                    || !self.state.brightness_available()
                {
                    self.release_capture();
                }
            }
            // While a command awaits its receipt the shell only enqueues input.
            self.show_intent();
        }
        true
    }
    pub(super) async unsafe fn queue_input(&mut self, action: Action, value: i32) {
        self.edit_id = self.edit_id.wrapping_add(1);
        let now = Instant::now();
        if let Some(p) = &mut self.input {
            debug_assert_eq!(p.action, action);
            let ready = p.merge(self.edit_id, value, now, self.state.candidate);
            self.show_intent();
            if ready {
                self.flush_input().await;
            }
            return;
        }
        let ms = InputWindow::interval(action, self.state.candidate);
        self.input = Some(InputWindow {
            lease: self.host.session.lease(),
            view: self.active,
            page: self.state.page,
            profile: self.host.session.snapshot().profile,
            edit: self.edit_id,
            action,
            value,
            due: if self.state.candidate && action == Action::Slider {
                self.level_drag.due(now)
            } else {
                now + Duration::from_millis(ms.into())
            },
        });
        self.show_intent();
        if self.state.candidate && action == Action::Slider {
            self.arm_level_timer();
            return;
        }
        if SetTimer(self.active_hwnd(), INPUT_TIMER, ms, None) == 0 {
            self.flush_input().await;
        }
    }
    unsafe fn arm_level_timer(&mut self) {
        let Some(p) = &self.input else {
            return;
        };
        let ms = p
            .due
            .saturating_duration_since(Instant::now())
            .as_nanos()
            .div_ceil(1_000_000) as u32;
        if SetTimer(self.active_hwnd(), INPUT_TIMER, ms.max(1), None) == 0 {
            self.cancel_input();
            self.release_capture();
            self.state.notice = Some("亮度计时器不可用，已取消拖动");
        }
    }
    pub(super) async unsafe fn input_timer(&mut self, hwnd: HWND) -> Result<()> {
        if self.active == 1
            && hwnd == self.active_hwnd()
            && self.candidate_slider()
            && shell::queued_drag_x(hwnd).is_some()
        {
            // Already superseded. The queued move/release owns settlement.
            return Ok(());
        }
        if hwnd == self.active_hwnd() && self.settle_input(Some(Instant::now())).await {
            self.render(self.active)?;
        }
        Ok(())
    }
    pub(super) fn project_current(&mut self) {
        binding::project(&mut self.state, self.host.session.snapshot());
        self.show_intent();
    }
    pub(super) unsafe fn clear_trial(&mut self) {
        if self.trial_end.take().is_some() {
            let _ = KillTimer(self.active_hwnd(), TRIAL_TIMER);
        }
        self.state.trial = None;
    }
    pub(super) async unsafe fn arm_trial(&mut self) {
        let Some(t) = self.host.session.trial() else {
            return;
        };
        let ms = t.deadline_unix_ms.saturating_sub(unix_ms()).min(TRIAL_MS);
        self.trial_end = Some(Instant::now() + Duration::from_millis(ms));
        self.state.trial = Some((t.previous_hz, t.target_hz, ms.div_ceil(1000)));
        self.state.hover = None;
        if ms == 0 || SetTimer(self.active_hwnd(), TRIAL_TIMER, 200, None) == 0 {
            self.resolve_trial(false).await;
        }
    }
    pub(super) async unsafe fn resolve_trial(&mut self, keep: bool) {
        let Some(t) = self.host.session.trial() else {
            return;
        };
        let cmd = t.finish(keep);
        self.clear_trial();
        self.state.hover = None;
        self.state.notice = Some(match link::send(&mut self.host, cmd).await {
            Ok(r) if r.outcome == Outcome::ReadbackConfirmed && keep => {
                self.state.wording("已保留模拟刷新率", "已保留刷新率")
            }
            Ok(r) if r.outcome == Outcome::ReadbackConfirmed => "已恢复原刷新率",
            Ok(r) if r.outcome == Outcome::Unknown => "未确认系统保存，已恢复原刷新率",
            Ok(_) => "试用已超时，已恢复原刷新率",
            Err(_) => "结果未知，未自动重试",
        });
        self.project_current();
    }
    pub(super) async unsafe fn trial_timer(&mut self, hwnd: HWND) -> Result<()> {
        if hwnd != self.active_hwnd() {
            return Ok(());
        }
        let (Some(end), Some((_, _, seconds))) = (self.trial_end, &mut self.state.trial) else {
            return Ok(());
        };
        let left = end
            .saturating_duration_since(Instant::now())
            .as_millis()
            .div_ceil(1000) as u64;
        if left == 0 {
            self.resolve_trial(false).await;
        } else if left == *seconds {
            return Ok(());
        } else {
            *seconds = left;
        }
        self.render(self.active)
    }
    // Mini edits have no server-side draft. Tile drafts are separately
    // acknowledged by the host, including intentionally empty orders.
    pub(super) fn clear_returned_editors(&mut self) {
        unsafe { self.stop_update_timer() }
        let s = &mut self.state;
        s.details.tray_draft = None;
        s.details.catalogue.clear();
        s.details.confirm = None;
        s.details.pending_import = None;
        s.details.pending_tune = None;
        s.discard_mini();
        if s.draft.take().is_none() {
            return;
        }
        s.board = Default::default();
        s.hover = None;
        s.notice = None;
        if s.menu.as_ref().is_some_and(|m| m.owner == Action::AddTile) {
            s.menu = None;
        }
        if matches!(
            s.focus,
            Action::Move(_)
                | Action::AddTile
                | Action::RemoveTile(_)
                | Action::ResetTiles
                | Action::UndoTiles
                | Action::Cancel
        ) {
            s.focus = Action::Tiles;
        }
    }
    pub(super) async fn finish_view(&mut self) -> openme_protocol::Checked<Option<Target>> {
        let target = link::finish(
            &mut self.host,
            self.return_draft
                .take()
                .or_else(|| self.state.draft.clone()),
        )
        .await?;
        self.clear_returned_editors();
        Ok(target)
    }
    pub(super) async unsafe fn release_view(&mut self) -> bool {
        self.reads.clear();
        self.navigation = self.navigation.wrapping_add(1);
        self.tuning_read_pending = false;
        self.clear_trial();
        if link::leave(
            &mut self.host,
            self.return_draft
                .take()
                .or_else(|| self.state.draft.clone()),
        )
        .await
        .is_err()
        {
            self.disconnected();
            return false;
        }
        self.clear_returned_editors();
        self.project_current();
        true
    }
}

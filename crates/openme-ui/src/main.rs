#![windows_subsystem = "windows"]

mod accessibility;
mod binding;
mod dialog;
use openme_ui_core::uia;
mod customization;
mod icc;
mod interaction;
use interaction::{InputWindow, INPUT_TIMER, TRIAL_TIMER};
use view::{MiniAction, MiniDraft};
mod desktop;
mod link;
mod page_reads;
mod plugins;
mod probe;
mod sampling;
mod service;
mod tuning;
use binding::submit;
use icc::{IccRefresh, ICC_TIMER};
use openme_protocol::{Client, Command, Phase, Preference, Target, ThemeChoice, TuneEdit};
use openme_ui_core::controls::TileStep;
use openme_ui_core::{editor, graphics, motion::Motion, now, shell, view};
use page_reads::{protect_draft, refresh_power_page};
use std::cell::RefCell;
use tuning::EditEnd;
use view::TuneAction;

use graphics::Graphics;
use probe::Probe;
use shell::{Event, Windows, IDLE, SETTLE};
use view::{Action, Knob, Layout, Page, Scene, State, DURATION};
use windows::{
    core::{w, Error, Result, HSTRING},
    Win32::{
        Foundation::*,
        Graphics::Dwm::*,
        System::Com::*,
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

thread_local! {static APP:RefCell<Option<Box<App>>>=const{RefCell::new(None)};}
// During a crossfade the pointer follows the dominant surface, but keyboard
// focus stays with the original window until the destination is opaque.
fn from_fading_window(moving: bool, event: &Event) -> bool {
    moving
        && match event {
            Event::Key(key, _) => {
                matches!(VIRTUAL_KEY(*key), VK_ESCAPE | VK_F6 | VK_RETURN | VK_SPACE)
            }
            Event::Close => true,
            _ => false,
        }
}
#[test]
fn motion_keeps_reversal_keys_on_both_sides_of_the_crossover() {
    for key in [VK_ESCAPE, VK_F6, VK_RETURN, VK_SPACE] {
        let event = Event::Key(key.0, false);
        assert!(from_fading_window(true, &event));
        assert!(!from_fading_window(false, &event));
    }
    assert!(from_fading_window(true, &Event::Close));
    assert!(!from_fading_window(false, &Event::Close));
    assert!(!from_fading_window(true, &Event::Key(VK_TAB.0, false)));
    assert!(!from_fading_window(
        true,
        &Event::Mouse(WM_LBUTTONDOWN, 0., 0.)
    ));
    assert!(!from_fading_window(true, &Event::SyncAccessibility));
}
fn repeat_overview(active: usize, current: Page, target: Page) -> bool {
    cfg!(feature = "candidate")
        && active == 1
        && current == Page::Overview
        && target == Page::Overview
}
#[cfg(all(test, feature = "candidate"))]
#[test]
fn only_full_current_overview_skips_release_and_flush() {
    assert!(repeat_overview(1, Page::Overview, Page::Overview));
    assert!(!repeat_overview(0, Page::Overview, Page::Overview));
    assert!(!repeat_overview(1, Page::Tuning, Page::Overview));
    assert!(!repeat_overview(1, Page::Tuning, Page::Tuning));
}
// Nested Win32 callbacks never block on another borrow of APP.
unsafe fn sync_draw(hwnd: HWND, resize: bool) -> bool {
    APP.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return false;
        };
        let Some(a) = guard.as_mut() else {
            return false;
        };
        if a.active_hwnd() != hwnd || a.motion.is_some() || IsIconic(hwnd).as_bool() {
            return true;
        }
        if resize {
            a.probe.resize_count += 1;
        }
        a.gfx.live_resize = resize;
        let result = a.refresh(resize);
        a.gfx.live_resize = false;
        match result {
            Ok(drawn) => {
                if drawn && resize {
                    a.probe.sync_resize_draws += 1
                }
                true
            }
            Err(_) => false,
        }
    })
}
const COLOR_TIMER: usize = 5;
const COLOR_DELAY_MS: u32 = 100;
// WM_MOUSELEAVE is queued by shell.rs as a synthetic offscreen move.
fn update_thumb_event(
    dialog: &mut view::UpdateDialog,
    geometry: view::UpdateScroll,
    msg: u32,
    x: f32,
    y: f32,
    captured: bool,
) -> bool {
    if msg == WM_LBUTTONDOWN {
        dialog.drag = captured.then(|| {
            if geometry.thumb.contains(x, y) {
                y - geometry.thumb.y
            } else {
                geometry.thumb.h / 2.
            }
        });
    }
    let Some(grab) = dialog.drag else {
        return false;
    };
    if msg != WM_LBUTTONUP && !captured {
        dialog.drag = None;
        return true;
    }
    if msg == WM_MOUSEMOVE && x == -100. && y == -100. {
        return false;
    }
    dialog.scroll = geometry.position(y, grab);
    if msg == WM_LBUTTONUP {
        dialog.drag = None;
    }
    true
}
#[test]
fn update_thumb_ignores_mouse_leave_and_releases_lost_capture() {
    let mut d = view::UpdateDialog::new(Action::Service(view::ServiceAction::Notes));
    let g = view::UpdateScroll {
        track: view::Box2 {
            x: 10.,
            y: 20.,
            w: 14.,
            h: 200.,
        },
        thumb: view::Box2 {
            x: 10.,
            y: 100.,
            w: 14.,
            h: 40.,
        },
        max: 1000.,
        page: 178.,
    };
    d.scroll = 500.;
    assert!(!update_thumb_event(
        &mut d,
        g,
        WM_LBUTTONDOWN,
        15.,
        105.,
        false
    ));
    assert_eq!(d.drag, None);
    assert!(update_thumb_event(
        &mut d,
        g,
        WM_LBUTTONDOWN,
        15.,
        105.,
        true
    ));
    assert_eq!(d.drag, Some(5.));
    assert!(!update_thumb_event(
        &mut d,
        g,
        WM_MOUSEMOVE,
        -100.,
        -100.,
        true
    ));
    assert_eq!((d.drag, d.scroll), (Some(5.), 500.));
    assert!(update_thumb_event(&mut d, g, WM_MOUSEMOVE, 15., 145., true));
    assert_eq!(d.scroll, 750.);
    assert!(update_thumb_event(&mut d, g, WM_MOUSEMOVE, 15., 22., false));
    assert_eq!((d.drag, d.scroll), (None, 750.));
    assert!(update_thumb_event(
        &mut d,
        g,
        WM_LBUTTONDOWN,
        15.,
        105.,
        true
    ));
    assert!(update_thumb_event(
        &mut d,
        g,
        WM_LBUTTONUP,
        15.,
        200.,
        false
    ));
    assert_eq!((d.drag, d.scroll), (None, 1000.));
}
fn color_barrier(drag_active: bool, unconfirmed: bool) -> bool {
    drag_active && !unconfirmed
}
#[test]
fn failed_color_flush_stops_discrete_actions() {
    assert_eq!(COLOR_DELAY_MS, 100);
    assert!(color_barrier(true, false));
    assert!(!color_barrier(false, false));
    assert!(!color_barrier(false, true));
    assert!(!color_barrier(true, true));
}
struct ColorWindow {
    lease: openme_protocol::OperationLease,
    preset: openme_protocol::ColorId,
    due: std::time::Instant,
}
#[derive(Clone, Copy, Eq, PartialEq)]
struct FrameStyle {
    theme: ThemeChoice,
    contrast: bool,
    dark: bool,
    bg: [u32; 2],
    text: [u32; 2],
    mica: bool,
}
fn changed_style(applied: &mut Option<FrameStyle>, next: FrameStyle) -> bool {
    applied.replace(next) != Some(next)
}
fn focus_key(vk: VIRTUAL_KEY) -> bool {
    matches!(
        vk,
        VK_TAB
            | VK_LEFT
            | VK_RIGHT
            | VK_UP
            | VK_DOWN
            | VK_HOME
            | VK_END
            | VK_RETURN
            | VK_SPACE
            | VK_F6
    )
}
#[test]
fn navigation_alone_enters_keyboard_focus() {
    for key in [
        VK_SHIFT,
        VK_CONTROL,
        VK_MENU,
        VK_LWIN,
        VK_RWIN,
        VK_SNAPSHOT,
        VK_F8,
        VIRTUAL_KEY(0x53),
    ] {
        assert!(!focus_key(key));
    }
    for key in [
        VK_TAB, VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_HOME, VK_END, VK_RETURN, VK_SPACE, VK_F6,
    ] {
        assert!(focus_key(key));
    }
}
#[test]
fn stable_frame_style_skips_dwm() {
    let base = FrameStyle {
        theme: ThemeChoice::Light,
        contrast: false,
        dark: false,
        bg: [0; 2],
        text: [1; 2],
        mica: true,
    };
    let mut applied = None;
    assert!(changed_style(&mut applied, base));
    for next in [
        FrameStyle {
            theme: ThemeChoice::FollowSystem,
            ..base
        },
        FrameStyle {
            contrast: true,
            ..base
        },
        FrameStyle { dark: true, ..base },
        FrameStyle { bg: [1, 0], ..base },
        FrameStyle {
            text: [1, 2],
            ..base
        },
        FrameStyle {
            mica: false,
            ..base
        },
    ] {
        assert!(!changed_style(&mut applied, base));
        assert!(changed_style(&mut applied, next));
        assert!(changed_style(&mut applied, base));
    }
}

struct App {
    icc_refresh: IccRefresh,
    sampler: sampling::MockSampler,
    tuning_read_pending: bool,
    navigation: u64,
    reads: std::collections::VecDeque<link::Read>,
    return_draft: Option<openme_protocol::TileOrder>,
    #[cfg(not(feature = "candidate"))]
    plugin_rows: Vec<openme_protocol::PluginSummary>,
    host: Client<link::Link>,
    editor: Option<editor::Editor>,
    gfx: Graphics,
    windows: Windows,
    probe: Probe,
    state: State,
    active: usize,
    layouts: [Layout; 2],
    sizes: [(u32, u32, u32); 2],
    generation: u64,
    motion: Option<Motion>,
    update_armed: bool,
    update_pending: bool,
    update_seen: Option<(u64, String)>,
    presented: Option<bool>,
    #[cfg(feature = "candidate")]
    confirmed_frame: Option<openme_protocol::WakeSequence>,
    dragging: bool,
    fan_grab_offset: f32,
    color_window: Option<ColorWindow>,
    pick_stream: Option<interaction::PickStream>,
    input: Option<InputWindow>,
    level_drag: interaction::LevelDrag,
    level_retry: Option<interaction::LevelRetry>,
    edit_id: u64,
    trial_end: Option<std::time::Instant>,
    mini_temporary: bool,

    animations: bool,
    mica: [bool; 2],
    frame_style: Option<FrameStyle>,
    auto_stage: usize,
    exit: Option<&'static str>,
}

#[derive(Debug, PartialEq, Eq)]
enum CustomStep {
    Prepare,
    Apply,
}

// A cached editing range may become writable only at the foreground read.
// Never retry a failed transition or replace an existing owner's evidence.
fn custom_rebind(
    prior: openme_protocol::TuningBaseline,
    fresh: openme_protocol::TuningBaseline,
    mode: usize,
    curve: bool,
    prepared: bool,
) -> Option<CustomStep> {
    let a = prior.sample.ok()?;
    let b = fresh.sample.ok()?;
    if a.temperature_writable() != b.temperature_writable()
        || a.missing_factory_tables() != b.missing_factory_tables()
        || !a.gpu_rebind_ok(b)
        || (prepared && mode != 2)
    {
        return None;
    }
    if b.direct_custom(mode, curve) {
        return Some(CustomStep::Apply);
    }
    (!prepared
        && mode == 3
        && a.cached_gpu()
        && a.observed_mode == Some(3)
        && b.gpu_needs_turbo
        && b.observed_mode == Some(3))
    .then_some(CustomStep::Prepare)
}

#[test]
fn r33_cached_gpu_promotion_rebinds_once_and_rejects_drift() {
    use openme_protocol::TuningBaseline;
    let mut cached = TuningBaseline::simulated(1, Some([130, 130, 200]));
    let o = cached.sample.as_mut().unwrap();
    o.standard = true;
    o.observed_mode = Some(3);
    o.custom_active = Some(true);
    o.isolated = Some(false);
    o.custom = serde_json::from_str(r#"{"Observed":[75,75,125]}"#).unwrap();
    o.gpu = serde_json::from_str(r#"{"Cached":{"floor":50,"base_max":100,"boost_max":15,"configurable_base":true,"base":null,"boost":null}}"#).unwrap();
    assert!(cached.valid());
    let mut awake = cached;
    awake.id = 2;
    let o = awake.sample.as_mut().unwrap();
    o.gpu = serde_json::from_str(r#"{"Awake":{"floor":50,"base_max":100,"boost_max":15,"configurable_base":true,"base":null,"boost":null}}"#).unwrap();
    o.gpu_power_ready = true;
    o.bind_gpu_owner(false);
    assert!(awake.valid());
    assert_eq!(
        custom_rebind(cached, awake, 3, false, false),
        Some(CustomStep::Prepare)
    );
    assert_eq!(custom_rebind(cached, awake, 3, false, true), None);
    assert_eq!(custom_rebind(cached, awake, 2, false, true), None);
    let mut owned = awake;
    owned.sample.as_mut().unwrap().bind_gpu_owner(true);
    assert_eq!(
        custom_rebind(cached, owned, 3, false, false),
        Some(CustomStep::Apply)
    );
    assert_eq!(custom_rebind(owned, awake, 3, false, false), None);
    let mut turbo = awake;
    turbo.id = 3;
    let o = turbo.sample.as_mut().unwrap();
    o.observed_mode = Some(2);
    o.custom_active = Some(false);
    o.classic_turbo = true;
    o.bind_gpu_owner(false);
    assert!(turbo.valid());
    assert_eq!(
        custom_rebind(awake, turbo, 2, false, true),
        Some(CustomStep::Apply)
    );
    turbo.sample.as_mut().unwrap().gpu_power_ready = false;
    assert_eq!(custom_rebind(awake, turbo, 2, false, true), None);
    awake.sample.as_mut().unwrap().gpu = serde_json::from_str(r#"{"Awake":{"floor":50,"base_max":105,"boost_max":15,"configurable_base":true,"base":null,"boost":null}}"#).unwrap();
    assert_eq!(custom_rebind(cached, awake, 3, false, false), None);
}

fn clock_rebind_ok(
    previous: Option<openme_protocol::TuningBaseline>,
    fresh: openme_protocol::TuningBaseline,
) -> bool {
    // A silent mode transition can legitimately clear our managed pair.
    // Any other change to an observed pair requires renewed consent.
    let was_managed = previous.is_some_and(|v| v.clock_managed);
    match fresh.clock_khz {
        None => previous.is_none_or(|v| v.clock_khz.is_none()),
        Some([0, 0]) => {
            was_managed
                || previous
                    .and_then(|v| v.clock_khz)
                    .is_none_or(|v| v == [0, 0])
        }
        Some(pair) => {
            previous.and_then(|v| v.clock_khz) == Some(pair)
                && (!was_managed || fresh.clock_managed)
        }
    }
}

#[test]
fn q46_clock_rebind_requires_stable_external_values() {
    let mut before = openme_protocol::TuningBaseline::simulated(1, Some([70, 95, 135]));
    before.clock_khz = Some([10000, 100000]);
    let mut next = before;
    assert!(clock_rebind_ok(Some(before), next));
    assert!(!clock_rebind_ok(None, next));
    next.clock_khz = Some([10000, 0]);
    assert!(!clock_rebind_ok(Some(before), next));
    next.clock_khz = Some([0, 0]);
    assert!(!clock_rebind_ok(Some(before), next));
    before.clock_managed = true;
    assert!(clock_rebind_ok(Some(before), next));
    next.clock_khz = before.clock_khz;
    assert!(!clock_rebind_ok(Some(before), next));
}

fn prepare_shortcut(s: &mut State, snap: &openme_protocol::Snapshot) -> bool {
    // The read can replace factory defaults even when the shortcut opens a
    // prompt. Sync before returning so the page won't protect stale defaults
    // as edits. The caller restores any draft protected before the read.
    s.details.tuning_draft = snap.book.saved;
    if let Some(reason) = snap.custom.blocked(&snap.book, snap.tuning_access()) {
        s.open_prompt(reason);
        return false;
    }
    true
}

#[cfg(all(test, feature = "candidate"))]
#[test]
fn first_custom_prompt_then_apply_uses_the_observed_preset_without_a_save() {
    use openme_protocol::{
        Choice, CustomPrompt, OperationLease, SessionGeneration, TuningBaseline,
    };
    let lease = OperationLease {
        generation: SessionGeneration(1),
        serial: 2,
    };
    let host = openme_core_domain::SimHost::hot_switch(lease, false).unwrap();
    let mut snap = host.current().clone();
    snap.custom = Default::default();
    snap.book = Default::default();
    snap.book.project_turbo(None, None);
    let mut s = State::default();
    binding::project(&mut s, &snap);
    s.details.reload();
    assert!(!protect_draft(&s, false));
    let mut read = TuningBaseline::simulated(1, Some([140, 165, 250]));
    let o = read.sample.as_mut().unwrap();
    o.standard = true;
    o.thermal_verified = true;
    o.keep_safe = true;
    o.custom_active = Some(false);
    o.isolated = Some(false);
    o.supply = serde_json::from_str(r#""AcWithAdapterBit""#).unwrap();
    o.custom = serde_json::from_str(r#""Uninitialized""#).unwrap();
    o.balance = serde_json::from_str(r#"{"Observed":[75,75,200]}"#).unwrap();
    o.gpu = serde_json::from_str(r#"{"Awake":{"floor":115,"base_max":115,"boost_max":25,"configurable_base":false,"base":null,"boost":null}}"#).unwrap();
    o.gpu_power_ready = true;
    snap.book.project_turbo(o.reference(), None);
    snap.book.project_factory(Some(*o));
    binding::project(&mut s, &snap);
    s.details.baseline = Some(read);
    s.details.tune_unknown = false;
    assert!(!prepare_shortcut(&mut s, &snap));
    assert_eq!(s.prompt.take(), Some(CustomPrompt::First));
    assert_eq!(s.selection.choice, Choice::Never);

    // Opening the tuning page reuses the GPU range, without a write grant.
    let keep = protect_draft(&s, false);
    read.id += 1;
    let o = read.sample.as_mut().unwrap();
    o.gpu = serde_json::from_str(r#"{"Cached":{"floor":115,"base_max":115,"boost_max":25,"configurable_base":false,"base":null,"boost":null}}"#).unwrap();
    o.gpu_power_ready = false;
    snap.book.project_factory(Some(*o));
    binding::project(&mut s, &snap);
    s.details.baseline = Some(read);
    if !keep {
        s.details.reload();
    }
    assert!(s.can_apply_tuning());
    let draft = s.details.tuning_draft;
    let saved = s.details.book.saved;
    assert_eq!(saved.values[4], 115);
    assert!(
        read.sample.unwrap().permits_draft(&draft, &saved),
        "preserved={keep}, draft={} W, saved={} W",
        draft.values[4],
        saved.values[4]
    );
    assert!(!s.details.dirty(s.tuning_access()));
    assert_eq!(draft, saved);
}

#[cfg(all(test, feature = "candidate"))]
#[test]
fn q47_saved_shortcut_after_panel_close_or_cold_start_uses_fresh_grant() {
    use openme_protocol::{Choice, OperationLease, SessionGeneration, TuningBaseline};
    let host = openme_core_domain::SimHost::isolated(
        0,
        OperationLease {
            generation: SessionGeneration(1),
            serial: 2,
        },
    )
    .unwrap();
    let mut state = host.current().clone();
    state.custom = Default::default();
    state.book = Default::default();
    let mut read = TuningBaseline::simulated(7, Some([130, 130, 200]));
    let o = read.sample.as_mut().unwrap();
    o.standard = true;
    o.thermal_verified = true;
    o.keep_safe = true;
    o.custom_active = Some(false);
    o.isolated = Some(false);
    o.classic_turbo = true;
    o.supply = serde_json::from_str(r#""AcWithAdapterBit""#).unwrap();
    o.custom = serde_json::from_str(r#""Uninitialized""#).unwrap();
    o.balance = serde_json::from_str(r#"{"Observed":[75,75,200]}"#).unwrap();
    o.gpu=serde_json::from_str(r#"{"Awake":{"floor":115,"base_max":115,"boost_max":25,"configurable_base":false,"base":null,"boost":null}}"#).unwrap();
    o.gpu_power_ready = true;
    read.clock_khz = Some([0, 0]);
    state.book.project_turbo(o.reference(), None);
    state.book.project_factory(Some(*o));
    let active = state.book.active.clone();
    let mut t = state.book.saved;
    t.values[4..8].copy_from_slice(&[115, 25, 20, 100]);
    t.turbo = true;
    t.boost = false;
    t.custom_fans = false;
    let selected = Command::Manage {
        active: active.clone(),
        edit: TuneEdit::Save(t),
    }
    .apply(&state)
    .unwrap();
    assert_eq!(selected.custom.choice, Choice::Selected(active.clone()));
    assert!(selected.custom.applied.is_none());
    for mode in 0..3 {
        let away = Command::Mode(mode).apply(&selected).unwrap();
        let wire: openme_protocol::Snapshot =
            serde_json::from_slice(&serde_json::to_vec(&away).unwrap()).unwrap();
        let mut s = State::default();
        binding::project(&mut s, &wire);
        assert_eq!(s.mode, mode);
        assert!(!s.tuning_confirmed && s.details.baseline.is_none());
        assert!(binding::command(&s, Action::Apply).is_none());
        binding::project(&mut s, &away);
        assert!(prepare_shortcut(&mut s, &away));
        assert_eq!(s.details.tuning_draft, t);
        let prepared = Command::PrepareCustomTurbo.apply(&away).unwrap();
        binding::project(&mut s, &prepared);
        s.details.baseline = Some(read);
        s.details.tune_unknown = false;
        assert!(s.can_apply_tuning(), "{:?}", s.candidate_block_reason());
        let cmd = binding::command(&s, Action::Apply).unwrap();
        assert!(matches!(
            cmd,
            Command::ApplyCpuFans {
                offsets: Some([20, 100]),
                baseline_id: 7,
                ..
            }
        ));
        let applied = cmd.apply(&prepared).unwrap();
        let returned = Command::Mode(mode).apply(&applied).unwrap();
        let mut reopened = State::default();
        binding::project(&mut reopened, &returned);
        assert!(prepare_shortcut(&mut reopened, &returned));
        assert_eq!(reopened.details.tuning_draft, t);
    }
    let deleted = Command::Manage {
        active,
        edit: TuneEdit::Delete,
    }
    .apply(&selected)
    .unwrap();
    let mut s = State::default();
    binding::project(&mut s, &deleted);
    assert!(!prepare_shortcut(&mut s, &deleted));
}

impl App {
    unsafe fn new(mut probe: Probe) -> Result<Self> {
        let host = link::connect(&mut probe).map_err(|e| Error::new(E_FAIL, e.to_string()))?;
        openme_ui_core::install_draw(sync_draw);
        shell::install_modal_sampler(sampling::sync_timer);
        let windows = Windows::new(probe.tag.as_deref().unwrap_or("P1A"))
            .inspect_err(|_| eprintln!("Panel window creation failed"))?;
        let gfx =
            Graphics::new().inspect_err(|_| eprintln!("Panel graphics initialization failed"))?;
        probe.ready = now();
        let active = usize::from(host.session.target() == Target::Full);

        let mut state = State::default();
        state.swatch_text_width = gfx.swatch_text_width();
        state.core_connected = *host.session.phase() == Phase::Active;
        binding::project(&mut state, host.session.snapshot());
        state.machine_model = sampling::machine_model();
        state.details.reload();
        let layouts = [
            Layout::new(false, view::MINI.0, view::MINI.1, &state),
            Layout::new(true, view::FULL.0, view::FULL.1, &state),
        ];
        let mut app = Self {
            sampler: Default::default(),
            tuning_read_pending: false,
            navigation: 0,
            reads: Default::default(),
            return_draft: None,
            #[cfg(not(feature = "candidate"))]
            plugin_rows: vec![],
            host,
            editor: None,
            gfx,
            windows,
            probe,
            state,
            active,
            layouts,
            sizes: [(0, 0, 0); 2],
            generation: 0,
            motion: None,
            update_armed: false,
            update_pending: false,
            update_seen: None,
            icc_refresh: IccRefresh::default(),
            presented: None,
            #[cfg(feature = "candidate")]
            confirmed_frame: None,
            dragging: false,
            fan_grab_offset: 0.,
            color_window: None,
            pick_stream: None,
            input: None,
            level_drag: Default::default(),
            level_retry: None,
            edit_id: 0,
            trial_end: None,
            mini_temporary: false,
            animations: true,
            mica: [false; 2],
            frame_style: None,
            auto_stage: 0,
            exit: None,
        };
        app.update_settings();
        Ok(app)
    }
    fn active_hwnd(&self) -> HWND {
        self.windows.0[self.active]
    }
    unsafe fn update_settings(&mut self) {
        (self.state.contrast, self.animations) = shell::settings();
        let theme = self.state.details.options.panel.theme;
        self.state.dark = theme.dark(|| shell::dark());
        let colors = [self.state.palette_for(1), self.state.palette_for(0)];
        let enabled = self.gfx.is_gpu() && !self.state.contrast;
        let next = FrameStyle {
            theme,
            contrast: self.state.contrast,
            dark: self.state.dark,
            bg: colors.map(|c| c.bg),
            text: colors.map(|c| c.text),
            mica: enabled,
        };
        if !changed_style(&mut self.frame_style, next) {
            return;
        }
        for (hwnd, c) in self.windows.0.into_iter().zip(colors) {
            shell::attribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (self.state.contrast || self.state.dark) as i32,
            );
            shell::attribute(hwnd, DWMWA_CAPTION_COLOR, editor::rgb(c.bg).0 as i32);
            shell::attribute(hwnd, DWMWA_TEXT_COLOR, editor::rgb(c.text).0 as i32);
        }
        self.mica = self.windows.0.map(|hwnd| shell::backdrop(hwnd, enabled));
    }
    unsafe fn check_backdrop(&mut self) {
        if !self.gfx.is_gpu() && self.frame_style.is_some_and(|f| f.mica) {
            self.mica = self.windows.0.map(|hwnd| shell::backdrop(hwnd, false));
            if let Some(frame) = &mut self.frame_style {
                frame.mica = false;
            }
        }
    }
    unsafe fn dimensions(&self, i: usize) -> Result<(u32, u32, u32)> {
        let hwnd = self.windows.0[i];
        let mut r = RECT::default();
        GetClientRect(hwnd, &mut r)?;
        Ok((
            r.right.max(0) as u32,
            r.bottom.max(0) as u32,
            GetDpiForWindow(hwnd),
        ))
    }
    unsafe fn refresh(&mut self, resize: bool) -> Result<bool> {
        let i = self.active;
        if self.dimensions(i)? == self.sizes[i] && (resize || self.gfx.is_gpu()) {
            return Ok(false);
        }
        if !resize {
            self.probe.paint_draws += 1;
        }
        self.render(i)?;
        Ok(true)
    }
    unsafe fn render_hover(&mut self, i: usize) -> Result<()> {
        let hwnd = self.windows.0[i];
        let (w, h, dpi) = self.sizes[i];
        if i != self.active
            || self.motion.is_some()
            || IsIconic(hwnd).as_bool()
            || dpi == 0
            || self.dimensions(i)? != (w, h, dpi)
            || self.state.maximized != IsZoomed(hwnd).as_bool()
        {
            return self.render(i);
        }
        if self.state.editing
            || self.state.keyboard
            || self.state.draft.is_some()
            || self.state.details.mini_edit.is_some()
            || self.state.trial.is_some()
            || self.state.prompt.is_some()
            || self.state.details.tray_draft.is_some()
            || (self.state.update_dialog.is_some()
                || self.state.details.data_dialog.is_some()
                || self.state.plugin_modal())
            || !self.layouts[i].patch_hover(self.state.hover)
        {
            return self.render_frame(i, true);
        }
        // A pure color change must still respect sensor expiry. If observation
        // changed live commands, submit the entire retained frame instead.
        let mut layout = std::mem::take(&mut self.layouts[i]);
        self.observe_layout(&mut layout);
        self.layouts[i] = layout;
        let region = self.layouts[i].take_hover_region();
        let scene = Scene {
            size: (w, h),
            dpi,
            layout: &self.layouts[i],
            mica: self.mica[i],
            contrast: self.state.contrast,
            dark: self.state.dark,
        };
        if let Some(r) = region {
            self.gfx.draw_control(i, hwnd, &scene, r)?;
        } else {
            self.gfx.draw(i, hwnd, &scene)?;
            self.sampler.frame_drawn(hwnd);
        }
        self.check_backdrop();
        self.publish_view(region.is_some());
        Ok(())
    }
    unsafe fn render(&mut self, i: usize) -> Result<()> {
        self.render_frame(i, false)
    }
    unsafe fn render_frame(&mut self, i: usize, visual_only: bool) -> Result<()> {
        self.state.core_connected = *self.host.session.phase() == Phase::Active;
        // Reconcile a confirmed snapshot before either window can present it.
        if self.frame_style.map(|f| f.theme) != Some(self.state.details.options.panel.theme) {
            self.update_settings();
        }
        let hwnd = self.windows.0[i];
        if IsIconic(hwnd).as_bool() {
            return Ok(());
        }
        let (w, h, dpi) = self.dimensions(i)?;
        if w == 0 || h == 0 || dpi == 0 {
            return Ok(());
        }
        let scale = 96. / dpi as f32;
        if i == 1 {
            if self.sizes[1] != (w, h, dpi)
                && (self.state.board.drag.is_some() || self.state.details.mini_edit.is_some())
            {
                self.cancel_drag();
            }
            let (old_width, _, old_dpi) = self.sizes[1];
            if old_dpi != 0
                && (old_width as f32 * 96. / old_dpi as f32 <= 960.) != (w as f32 * scale <= 960.)
            {
                self.state.compact = None;
            }
        }
        self.state.maximized = IsZoomed(hwnd).as_bool();
        if i == 1 && self.state.page == Page::Tuning {
            let details = self.state.tuning_for_measurement(w as f32 * scale);
            self.gfx.measure_tuning(details, dpi);
        }
        if i == 1 && self.state.integrated {
            self.state.shared_width = self
                .gfx
                .shared_width(sampling::capacity(self.probe.tag.as_deref()), dpi);
        }
        if i == 1 {
            self.present_update();
            if self.state.update_dialog.is_some() {
                self.gfx
                    .measure_update(&mut self.state, w as f32 * scale, dpi)?;
            }
        }
        let mut layout =
            Layout::at_dpi(i == 1, w as f32 * scale, h as f32 * scale, &self.state, dpi);
        if i == 1 && self.state.details.ceiling_edit.is_some() && layout.ceiling_box.is_none() {
            self.close_ceiling(true);
            layout = Layout::at_dpi(true, w as f32 * scale, h as f32 * scale, &self.state, dpi);
        }
        if i == self.active {
            if i == 0 && layout.area(self.state.focus).w <= 0. {
                self.state.focus = layout
                    .actions
                    .iter()
                    .find(|(a, _)| !a.caption())
                    .map_or(Action::Nav(5), |v| v.0);
            }
            if let Some(dialog) = &mut self.state.update_dialog {
                dialog.scroll = dialog.scroll.min(layout.update_scroll.max);
                if layout.area(self.state.focus).w <= 0. {
                    self.state.focus = Action::Service(view::ServiceAction::UpdateClose);
                    layout =
                        Layout::at_dpi(true, w as f32 * scale, h as f32 * scale, &self.state, dpi);
                }
            }
            let rect = match self.state.focus {
                Action::Move(id) if i == 1 && self.state.draft.is_some() => {
                    layout.slots.get(&id).copied().unwrap_or_default()
                }
                focus => layout.area(focus),
            };
            if self.state.details.ceiling_edit.is_none()
                && self.state.update_dialog.is_none()
                && self.state.board.drag.is_none()
                && (self.state.editing
                    || (self.state.keyboard
                        && rect.w > 0.
                        && !self.state.focus.caption()
                        && (i == 0 || rect.x > layout.body_x)))
            {
                let delta = if rect.y < 34. {
                    rect.y - 34.
                } else {
                    (rect.y + rect.h - layout.height
                        + if self.state.focus.footer() {
                            0.
                        } else {
                            layout.footer
                        }
                        + 2.)
                        .max(0.)
                };
                if delta != 0. {
                    self.state.scroll[i] = (layout.scroll + delta).clamp(0., layout.max_scroll);
                    layout = Layout::at_dpi(
                        i == 1,
                        w as f32 * scale,
                        h as f32 * scale,
                        &self.state,
                        dpi,
                    );
                }
            }
            self.state.scroll[i] = layout.scroll;
            if let Some(ed) = &mut self.editor {
                let target = self
                    .state
                    .details
                    .numeric
                    .map_or(Action::Rename, Action::Field);
                ed.position(layout.area(target), self.state.palette())?;
            }
        }
        self.state.scroll[i] = layout.scroll;
        if i == self.active && self.motion.is_none() {
            self.observe_layout(&mut layout);
            if i == 1 && self.candidate_slider() && GetCapture() == hwnd {
                // A completed older receipt must not move the thumb backwards
                // while a newer pointer position is waiting for dispatch.
                if let Some(value) =
                    shell::queued_drag_x(hwnd).and_then(|x| layout.brightness_at(x))
                {
                    layout.preview_brightness(value);
                }
            }
        }
        let scene = Scene {
            size: (w, h),
            dpi,
            layout: &layout,
            mica: self.mica[i],
            contrast: self.state.contrast,
            dark: self.state.dark,
        };
        self.gfx.draw(i, hwnd, &scene)?;
        self.check_backdrop();
        if !self.probe.dpi_seen.contains(&dpi) {
            self.probe.dpi_seen.push(dpi)
        }
        self.generation += 1;
        self.layouts[i] = layout;
        if i == self.active {
            self.sync_update_timer();
        }
        self.sizes[i] = (w, h, dpi);
        self.sampler.frame_drawn(hwnd);
        if i == self.active {
            shell::publish(hwnd, dpi, self.generation, &self.layouts[i]);
            self.publish_view(visual_only);
        }
        Ok(())
    }
    unsafe fn restore_mini(&mut self) -> Result<()> {
        self.mini_temporary = false;
        shell::fit_mini(self.windows.0[0], &self.state, false)
    }
    async unsafe fn mini_moved(&mut self, hwnd: HWND) -> Result<()> {
        self.mini_temporary = true;
        shell::fit_mini(hwnd, &self.state, true)?;
        let panel = self.state.details.options.panel;
        if !panel.remember_mini_position || *self.host.session.phase() != Phase::Active {
            return Ok(());
        }
        if let Some(pos) = shell::mini_position(hwnd)? {
            if panel.mini_position == Some(pos)
                || submit(
                    &mut self.host,
                    &mut self.state,
                    Command::Preference(Preference::SaveMiniPosition(pos)),
                )
                .await
            {
                self.mini_temporary = false;
                return Ok(());
            }
        } else {
            self.state.notice = Some("无法识别显示器，未保存小面板位置");
        }
        if self.exit.is_none() {
            self.render(0)?;
            let _ = SetTimer(hwnd, shell::NOTICE, 1800, None);
        }
        Ok(())
    }
    unsafe fn reveal(&mut self, index: usize) -> Result<()> {
        self.present_window(index, false)
    }
    unsafe fn present_window(&mut self, index: usize, transitioned: bool) -> Result<()> {
        let hwnd = self.windows.0[index];
        let old = self.windows.0[1 - index];
        if index == 0 {
            self.restore_mini()?;
        }
        uia::hide(old);
        self.active = index;
        shell::allow(hwnd);
        self.windows.prepare_reveal(index);
        let before = self.generation;
        self.render(index)?;
        if self.probe.first == 0 {
            self.probe.first = now();
        }
        if !transitioned || !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOW);
            shell::attribute(hwnd, DWMWA_CLOAK, 0);
            let _ = SetForegroundWindow(hwnd);
        }
        if self.generation != before && IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool()
        {
            self.presented = Some(index == 0);
        }
        let _ = SetFocus(hwnd);
        if !transitioned || IsWindowVisible(old).as_bool() {
            let _ = ShowWindow(old, SW_HIDE);
        }
        shell::attribute(old, DWMWA_CLOAK, 1);
        if index == 1 {
            self.mark_icc();
        } else {
            self.cancel_icc_read();
        }
        self.sync_update_timer();
        self.publish_accessibility();
        if IsWindowVisible(old).as_bool() && IsWindowVisible(hwnd).as_bool() {
            self.probe.duplicate += 1;
        }
        Ok(())
    }
    async unsafe fn switch(&mut self) -> Result<()> {
        if self.state.update_dialog.is_some()
            || self.state.details.data_dialog.is_some()
            || self.state.plugin_modal()
        {
            return Ok(());
        }
        self.state.igpu_confirm = None;
        let closed_tray = self.state.details.tray_draft.take().is_some();
        self.end_drag().await;
        let closed_picker = self.state.details.picker.take().is_some();
        if closed_picker {
            self.state.focus = Action::CustomColor;
        }
        self.state.hover = None;
        let dismissed = self.close_ceiling(false) || self.state.menu.take().is_some();
        let dragging = self.cancel_drag();
        let prompt = self.state.trial.is_some();
        let had_draft = self.state.draft.is_some() || self.state.details.mini_edit.is_some();
        if !self.release_view().await {
            return Ok(());
        }
        let to_full = self
            .motion
            .as_ref()
            .map_or(self.active == 0, |m| !m.to_full);
        if to_full && self.state.page == Page::Storage && self.state.candidate {
            self.load_storage().await;
        }
        if to_full && self.state.page == Page::Plugins && !self.load_plugins().await {
            return Ok(());
        }
        if to_full && !self.wake_updates().await {
            return Ok(());
        }
        if to_full && self.state.page == Page::Tuning && !self.load_catalogue().await {
            return Ok(());
        }
        if self.end_edit(EditEnd::Cancel, false).await
            || dismissed
            || dragging
            || prompt
            || closed_picker
            || closed_tray
            || had_draft
        {
            self.render(self.active)?;
        }
        if let Some(m) = &mut self.motion {
            m.to_full = !m.to_full;
            self.probe.reversals += 1;
            return Ok(());
        }
        let dest = 1 - self.active;
        self.windows.begin_switch(self.active);
        if !self.animations || self.state.details.options.panel.motion_off() {
            return self.reveal(dest);
        }
        if dest == 0 {
            self.restore_mini()?;
        }
        let mut m = Motion::new(&self.windows, self.active)?;
        // Establish layered style and zero opacity while still cloaked. Render
        // into that final surface and commit it before exposing the window.
        if m.apply(&self.windows).is_err() {
            m.finish(&self.windows, dest);
            return self.reveal(dest);
        }
        self.render(dest)?;
        if self.gfx.wait_for_transition_frame().is_err() {
            m.finish(&self.windows, dest);
            return self.reveal(dest);
        }
        m.show(&self.windows, dest);
        m.last = now();
        uia::hide(self.active_hwnd());
        self.motion = Some(m);
        Ok(())
    }
    unsafe fn tick(&mut self) -> Result<()> {
        let Some(m) = self.motion.as_mut() else {
            return Ok(());
        };
        let at = now();
        let delta = (at - m.last) as f32 * 1000.
            / self.probe.hz as f32
            / DURATION[self.state.details.options.panel.speed()] as f32;
        m.last = at;
        m.progress = (m.progress + if m.to_full { delta } else { -delta }).clamp(0., 1.);
        if self.auto_stage == 1 && (m.progress - usize::from(self.probe.full) as f32).abs() >= 0.4 {
            self.auto_stage = 2;
            m.to_full = !m.to_full;
            self.probe.reversals += 1;
        }
        let dest = usize::from(m.to_full);
        if self.animations
            && !self.state.details.options.panel.motion_off()
            && m.progress != dest as f32
        {
            if let Ok(index) = m.apply(&self.windows) {
                if self.active != index {
                    // Keep hit testing current. Only reveal activates the final
                    // destination, including after a mid-animation reversal.
                    self.active = index;
                    let hw = self.active_hwnd();
                    shell::publish(
                        hw,
                        self.sizes[index].2,
                        self.generation,
                        &self.layouts[index],
                    );
                }
                return Ok(());
            }
        }
        self.motion.take().unwrap().finish(&self.windows, dest);
        self.update_settings();
        self.present_window(dest, true)?;
        self.advance_auto()
    }
    async unsafe fn end_drag(&mut self) {
        if self.candidate_slider() {
            self.cancel_input();
        } else {
            self.flush_input().await;
        }
        self.release_capture();
    }
    unsafe fn release_capture(&mut self) {
        self.level_drag.reset();
        if self.candidate_slider() {
            self.cancel_input();
        }
        self.cancel_pick();
        self.state.details.zone_drag = None;
        self.discard_color();
        if let Some(picker) = &mut self.state.details.picker {
            picker.cancel();
        }
        if self.dragging {
            self.dragging = false;
            if GetCapture() == self.windows.0[self.active] {
                let _ = ReleaseCapture();
            }
        }
    }

    async fn commit_rgb(&mut self, rgb: u32) -> bool {
        let s = &mut self.state;
        let Some(confirmed) = s.picker_rgb() else {
            return false;
        };
        let cmd = if let Some(id) = s.details.zone {
            Command::Zone(id, openme_protocol::ZoneEdit::CustomRgb(rgb))
        } else {
            if s.details.prefs.custom_rgb == Some(rgb) && !s.rainbow && s.light > 0 {
                return true;
            }
            Command::CustomRgb(rgb)
        };
        if !submit(&mut self.host, s, cmd).await {
            if let Some(picker) = &mut s.details.picker {
                picker.sync(confirmed);
            }
            return false;
        }
        true
    }
    unsafe fn discard_color(&mut self) {
        self.state.details.color_dragging = false;
        if self.color_window.take().is_some() {
            let _ = KillTimer(self.windows.0[1], COLOR_TIMER);
        }
        self.state.details.pending_color = None;
    }
    // A color edit is a single ordered stream. Never carry a sample into
    // another profile or lease, and never replay an unconfirmed command.
    async unsafe fn flush_color(&mut self) -> bool {
        let Some(window) = self.color_window.take() else {
            return false;
        };
        let _ = KillTimer(self.windows.0[1], COLOR_TIMER);
        let Some((index, value)) = self.state.details.pending_color.take() else {
            return false;
        };
        let current = &self.state.details.prefs.color;
        if self.active != 1
            || self.state.page != Page::Color
            || !self.dragging
            || GetCapture() != self.windows.0[1]
            || self.host.session.lease() != window.lease
            || current.selected != window.preset
            || self.state.focus != Action::Knob(Knob::Color(index))
        {
            self.end_drag().await;
            return true;
        }
        if current.active()[index] != value
            && !submit(
                &mut self.host,
                &mut self.state,
                Command::Calibrate {
                    preset: window.preset,
                    index,
                    value,
                },
            )
            .await
        {
            self.end_drag().await;
        }
        true
    }
    async unsafe fn queue_color(&mut self, index: usize, value: i32) {
        self.state.details.pending_color = Some((index, value));
        if let Some(window) = &self.color_window {
            // High-frequency mouse input may starve WM_TIMER. Do not restart
            // the deadline when a more recent sample replaces the old one.
            if std::time::Instant::now() >= window.due {
                self.flush_color().await;
            }
            return;
        }
        self.color_window = Some(ColorWindow {
            lease: self.host.session.lease(),
            preset: self.state.details.prefs.color.selected,
            due: std::time::Instant::now()
                + std::time::Duration::from_millis(COLOR_DELAY_MS.into()),
        });
        if SetTimer(self.windows.0[1], COLOR_TIMER, COLOR_DELAY_MS, None) == 0 {
            self.end_drag().await;
            self.state.notice = Some("调色计时器不可用，已取消拖动");
        }
    }
    async unsafe fn adjust_value(&mut self, control: Action, key: VIRTUAL_KEY) {
        let Some((value, range)) = control.range(&self.state) else {
            return;
        };
        let next = match key {
            VK_HOME => range.0,
            VK_END => range.1,
            VK_LEFT | VK_DOWN => (value - range.2).clamp(range.0, range.1),
            _ if value >= range.1 => return,
            _ => (value + range.2).min(range.1),
        };
        let focus = self.state.focus;
        self.state.focus = control;
        self.set_value(next).await;
        self.state.focus = focus;
    }
    async unsafe fn set_value(&mut self, value: i32) -> bool {
        if self.candidate_slider() {
            self.level_drag.moved(value);
        }
        let s = &mut self.state;
        let a = s.focus;
        let Some((old, range)) = a.range(s) else {
            return false;
        };
        if let Action::ZoneLevel(id) = a {
            if self.dragging {
                return s.preview_level(id, value);
            }
        }
        if value == old && !matches!(a, Action::Knob(Knob::Ceiling(_))) {
            return false;
        }
        if let Action::Knob(Knob::Color(index)) = a {
            // Factory channel gains need not fall on a hundredth boundary.
            if !(range.0..=range.1).contains(&value) {
                return false;
            }
            if self.dragging {
                self.queue_color(index, value).await;
                return true;
            }
        } else if !range.valid(value) {
            return false;
        }
        if self.dragging && matches!(a, Action::Slider | Action::Light) {
            self.queue_input(a, value).await;
            return true;
        }
        match a {
            Action::Knob(Knob::Tune(i)) if i < 3 => s.details.tuning_draft.set_power(i, value),
            Action::Knob(Knob::Tune(i)) => s.details.tuning_draft.values[i] = value,
            Action::Knob(Knob::Ceiling(i)) => {
                if let Some(pop) = s.details.ceiling_edit.as_mut().filter(|p| p.index == i) {
                    pop.set(value);
                }
            }
            Action::Fan(f, i) => s.details.tuning_draft.set_duty(f, i, value as u8),
            _ => {
                if let Some(cmd) = binding::slider(s, a, value) {
                    if s.candidate && a == Action::Slider && s.editing {
                        self.submit_level(value, false).await;
                    } else {
                        submit(&mut self.host, s, cmd).await;
                    }
                    return true;
                }
                return false;
            }
        }
        true
    }
    async unsafe fn set_slider(&mut self, x: f32, y: f32) -> bool {
        let a = self.state.focus;
        let Some((_, range)) = a.range(&self.state) else {
            return false;
        };
        let layout = &self.layouts[self.active];
        let value = if let Action::Fan(f, _) = a {
            let plot = layout.plots[f];
            if plot.h <= 0. {
                return false;
            }
            (((1. - (y - self.fan_grab_offset - plot.y) / plot.h) * 100.).round() as i32)
                .clamp(range.0, range.1)
        } else {
            let Some(value) = layout.slider_value(a, range, x) else {
                return false;
            };
            value
        };
        self.set_value(value).await
    }
    async unsafe fn navigate(&mut self, page: Page) -> Result<()> {
        if self.state.update_dialog.is_some()
            || self.state.details.data_dialog.is_some()
            || self.state.plugin_modal()
        {
            return Ok(());
        }
        if repeat_overview(self.active, self.state.page, page) {
            self.cancel_input();
            self.cancel_drag();
            self.release_capture();
            self.state.menu = None;
            self.state.hover = None;
            self.state.focus = Action::Nav(page.nav());
            return self.render(1);
        }
        self.state.details.tray_draft = None;
        self.close_ceiling(false);
        self.end_drag().await;
        self.cancel_drag();
        self.end_edit(EditEnd::Cancel, false).await;
        self.navigation = self.navigation.wrapping_add(1);
        self.reads.clear();
        #[cfg(not(feature = "candidate"))]
        self.plugin_rows.clear();
        self.tuning_read_pending = false;
        self.clear_trial();
        if self.state.draft.is_some() {
            self.return_draft = self.state.draft.clone()
        }
        self.clear_returned_editors();
        self.state.notice = None;
        self.cancel_icc_read();
        let s = &mut self.state;
        s.menu = None;
        s.hover = None;
        s.scroll[1] = 0.;
        s.igpu_confirm = None;
        s.page = page;
        s.details.storage = None;
        s.details.zone = None;
        s.details.run_tag = self.probe.tag.clone();
        s.details.mini_edit = None;
        s.details.picker = None;
        s.focus = Action::Nav(page.nav());

        s.details.pending_tune = None;
        s.details.pending_import = None;
        if self.active == 0 {
            self.switch().await?;
            return Ok(());
        }
        // Commit the structural frame before handing any work to the pipe.
        self.render(1)?;
        use link::Read;
        self.reads.push_back(Read::Release);
        if page == Page::Plugins {
            #[cfg(feature = "candidate")]
            {
                if !self.load_plugins().await {
                    return Ok(());
                }
                self.render(1)?;
            }
            #[cfg(not(feature = "candidate"))]
            self.reads.push_back(Read::Plugins(0));
        }
        if page == Page::Storage && self.state.candidate {
            self.load_storage().await;
            self.render(1)?;
        }
        if page.tracks_update() {
            if self.state.candidate {
                if !self.refresh_startup_if_unknown().await || !self.load_update().await {
                    return Ok(());
                }
                self.render(1)?;
            } else {
                self.reads.push_back(Read::Update)
            }
        }
        if !self.state.declarative && page == Page::Tuning {
            self.reads.push_back(Read::Catalogue)
        }
        if (!self.state.declarative || self.state.windows_panel())
            && refresh_power_page(true, self.state.candidate, page)
        {
            self.reads.push_back(Read::Power)
        }
        if (!self.state.declarative || self.state.windows_panel()) && page == Page::Display {
            self.icc_refresh.mark(self.host.session.lease());
            self.reads.push_back(Read::Icc)
        }
        self.start_reads()
    }
    unsafe fn open_name_editor(&mut self, preset: &str) -> Result<()> {
        self.state.focus = Action::Rename;
        self.state.editing = true;
        self.render(1)?;
        match editor::Editor::new(
            self.active_hwnd(),
            preset,
            self.layouts[1].area(Action::Rename),
            self.state.palette(),
        ) {
            Ok(ed) => self.editor = Some(ed),
            Err(_) => {
                self.state.editing = false;
                self.state.details.naming_new = false;
                self.state.focus = Action::Tuning(TuneAction::Presets);
                self.state.notice = Some("名称输入框不可用");
                self.render(1)?;
            }
        }
        Ok(())
    }
    async unsafe fn end_edit(&mut self, end: EditEnd, restore_focus: bool) -> bool {
        let Some(mut ed) = self.editor.take() else {
            return false;
        };
        let numeric = self.state.details.numeric.take();
        let tuning = self.state.page == Page::Tuning;
        let submit = end.submits(tuning, numeric.is_some());
        let name = if submit {
            ed.selection(end == EditEnd::Outside)
        } else {
            None
        };
        if let Some(field) = numeric {
            if submit {
                self.finish_number(field, name).await;
            }
        } else {
            if submit && self.finish_tune_name(name, end).await {
                self.probe.rename_commits += 1;
            } else {
                self.probe.rename_cancels += 1;
            }
            self.state.details.naming_new = false;
            if tuning {
                self.state.focus = Action::Tuning(TuneAction::Presets);
            }
        }
        self.state.editing = false;
        ed.restore_focus = restore_focus;
        drop(ed);
        true
    }
    async unsafe fn apply_candidate(&mut self, shortcut: bool) {
        if shortcut {
            if !self.host.session.snapshot().book.valid() && !self.load_catalogue().await {
                return;
            }
            self.tuning_read_pending = false;
            if !submit(&mut self.host, &mut self.state, Command::ReadTuning).await {
                self.state.notice = Some("无法读取调校状态，未切换模式");
                return;
            }
            if !prepare_shortcut(&mut self.state, self.host.session.snapshot()) {
                return;
            }
        }
        if !self.state.can_apply_tuning() {
            self.state.notice = Some(
                self.state
                    .candidate_block_reason()
                    .unwrap_or("请先在调校页核对所选方案"),
            );
            return;
        }
        let draft = self.state.details.tuning_draft;
        let active = self.state.details.book.active.clone();
        if draft.offsets().is_some()
            && self
                .state
                .details
                .baseline
                .and_then(|b| b.sample.ok())
                .is_none_or(|o| !o.gpu_power_ready && !o.cached_gpu())
        {
            self.state.notice = Some("独显未就绪，请重新读取后再应用");
            return;
        }
        let previous = self.state.details.baseline;
        let accepted = previous.and_then(|b| b.clock_khz);
        if let Some([core, memory]) =
            accepted.filter(|p| *p != [0, 0] && !previous.is_some_and(|b| b.clock_managed))
        {
            let [x, y] = draft.offsets().unwrap_or_default();
            let question = HSTRING::from(format!(
                "当前驱动偏移为核心 {:+} MHz、显存 {:+} MHz。\n\n应用后将改为核心 {x:+} MHz、显存 {y:+} MHz，退出自定义时两项均归零。是否继续？",
                core as f64 / 1000., memory as f64 / 1000.
            ));
            if MessageBoxW(
                self.active_hwnd(),
                &question,
                w!("Open-Me · 确认频率偏移"),
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
            ) != IDYES
            {
                self.state.notice = Some("已取消应用");
                return;
            }
        }
        // Applying an untouched default for the first time also records
        // the user's choice. A shortcut never saves or consumes an edit.
        let save = !shortcut
            && (self.state.details.dirty(self.state.tuning_access())
                || !matches!(&self.state.selection.choice,openme_protocol::Choice::Selected(id) if id == &active));
        if save && !self.manage_tune(TuneEdit::Save(draft)).await {
            return;
        }
        // Mode(2) invalidates the editor on both sides. Capture the expected
        // selection and capabilities before switching, then bind a new read.
        let saved = self.state.details.book.clone();
        let Some(before) = self.state.details.baseline else {
            return;
        };
        let Ok(sample) = before.sample else { return };
        if saved.active != active
            || self.state.details.dirty(self.state.tuning_access())
            || !self.state.can_apply_tuning()
        {
            self.state.notice = Some("方案已变化，请核对后再应用");
            return;
        }
        let switching = self.state.switching;
        let curve = draft.custom_fans && !sample.missing_factory_tables();
        if self.state.mode_pending || sample.observed_mode.is_some_and(|m| m != self.state.mode) {
            self.state.notice = Some("当前档位已变化，本方案未应用，请重新读取");
            return;
        }
        let mut transition = !sample.direct_custom(self.state.mode, curve);
        if transition && !sample.needs_turbo(curve) {
            self.state.notice = Some("当前档位或风扇恢复依据未确认，本方案未应用");
            return;
        }
        let mut prior = before;
        loop {
            if transition {
                #[cfg(feature = "candidate")]
                let prepare = Command::PrepareCustomTurbo;
                #[cfg(not(feature = "candidate"))]
                let prepare = Command::Mode(2);
                if !submit(&mut self.host, &mut self.state, prepare).await {
                    self.state.notice.get_or_insert("狂暴档未确认，已停止应用");
                    return;
                }
            }
            // A shortcut already took a fresh sample unless we switched modes.
            let read = !shortcut || transition;
            if read && !submit(&mut self.host, &mut self.state, Command::ReadTuning).await {
                self.state.notice = Some("重新读取失败，未应用自定义参数");
                return;
            }
            let d = &self.state.details;
            let Some(fresh) = d.baseline.filter(|b| {
                d.book == saved
                    && d.tuning_draft == draft
                    && self.state.switching == switching
                    && !self.state.mode_pending
                    && (!read || (b.id != before.id && b.id != prior.id))
            }) else {
                self.state.notice = Some("方案或设备能力已变化，未应用自定义参数");
                return;
            };
            if fresh
                .sample
                .is_ok_and(|o| o.gpu_power_ready && draft.offsets().is_some())
                && fresh.clock_khz.is_none()
            {
                self.state.notice = Some("无法核实频偏，未应用。可将两项偏移设为 0 后重试");
                return;
            }
            if !clock_rebind_ok(previous, fresh) || !clock_rebind_ok(Some(prior), fresh) {
                self.state.notice = Some("显卡偏移已变化，请在调校页核对后再应用");
                return;
            }
            match custom_rebind(prior, fresh, self.state.mode, curve, transition) {
                Some(CustomStep::Apply) => break,
                Some(CustomStep::Prepare) if self.state.can_apply_tuning() => {
                    prior = fresh;
                    transition = true;
                }
                _ => {
                    self.state.notice = Some("方案或设备能力已变化，未应用自定义参数");
                    return;
                }
            }
        }
        let Some(cmd) = binding::command(&self.state, Action::Apply) else {
            self.state.notice = Some(
                self.state
                    .candidate_block_reason()
                    .unwrap_or("原厂狂暴档未确认，未应用自定义参数"),
            );
            return;
        };
        let ok = submit(&mut self.host, &mut self.state, cmd).await;
        if ok {
            self.sampler.custom_applied();
        }
        if !shortcut {
            if ok {
                self.state.details.reload();
            }
            self.state.focus = Action::Tuning(if ok {
                TuneAction::Presets
            } else {
                TuneAction::More
            });
        }
    }

    async unsafe fn invoke(&mut self, action: Action) -> Result<()> {
        if self.state.plugin_modal() {
            use view::PluginControl::*;
            if let Action::Plugin(
                op @ (NativeGrantCancel | NativeGrantConfirm | NativeOpenDismiss),
            ) = action
            {
                if self.layouts[self.active].area(action).w > 0. {
                    return self.plugin_action(op).await;
                }
            }
            return Ok(());
        }
        if self.state.update_dialog.is_some() && self.state.trial.is_none() {
            if let Action::Service(op) = action {
                if self.layouts[self.active].area(action).w > 0. {
                    return self.update_action(op).await;
                }
            }
            return Ok(());
        }
        if self.state.details.data_dialog.is_some() {
            if let Action::Service(op) = action {
                if op.dialog_control() && self.layouts[self.active].area(action).w > 0. {
                    return self.service_action(op).await;
                }
            }
            return Ok(());
        }
        let i = self.active;
        let hwnd = self.active_hwnd();
        if self.state.prompt.is_some() {
            if let Action::ResolveCustom(go) = action {
                self.state.prompt = None;
                self.state.hover = None;
                self.state.focus = Action::Mode(3);
                if go && self.state.custom {
                    return self.navigate(Page::Tuning).await;
                }
                return self.render(i);
            }
            return Ok(());
        }
        if self.state.details.tray_draft.is_some() {
            if let Action::Service(op) = action {
                if op.tray_control() && self.layouts[i].area(action).w > 0. {
                    return self.service_action(op).await;
                }
            }
            return Ok(());
        }
        if matches!(
            action,
            Action::IgpuOpen | Action::IgpuConfirm | Action::IgpuCancel | Action::IgpuRelock
        ) {
            if i != 1 || self.layouts[i].area(action).w <= 0. {
                return Ok(());
            }
            let s = &mut self.state;
            s.notice = None;
            s.hover = None;
            if let Some(cmd) = binding::unlock(s, action) {
                s.focus = Action::ReadGpu;
                submit(&mut self.host, s, cmd).await;
            }
            return self.render(i);
        }
        self.state.igpu_confirm = None;
        if matches!(action, Action::ResolveCustom(_)) {
            return Ok(());
        }
        if action == Action::RepairPlans {
            if i == 1
                && self.state.candidate
                && self.state.page == Page::Settings
                && self.layouts[i].area(action).w > 0.
                && !self.state.repairing_plans
                && !self.state.details.power_unconfirmed
            {
                self.confirm_plan_repair().await;
                return self.render(i);
            }
            return Ok(());
        }
        if action == Action::Mode(3) && self.state.candidate {
            if !self.state.custom || self.state.integrated || self.state.saved_tuning_is_applied() {
                return self.render(i);
            }
            let keep = protect_draft(&self.state, self.dragging)
                .then_some(self.state.details.tuning_draft);
            self.state.notice = None;
            self.apply_candidate(true).await;
            if let Some(draft) = keep {
                self.state.details.tuning_draft = draft;
            }
            return self.render(i);
        }
        if action == Action::Mode(3) {
            let snap = self.host.session.snapshot();
            if snap.profile == 2 {
                return Ok(());
            }
            if let Some(reason) = snap.custom.blocked(&snap.book, snap.tuning_access()) {
                self.state.notice = None;
                self.state.open_prompt(reason);
                return self.render(i);
            }
        }
        if let Action::FinishRate(keep) = action {
            self.resolve_trial(keep).await;
            return self.render(i);
        }
        if action == Action::Switch || (i == 1 && action == Action::Minimize) {
            return self.switch().await;
        }
        if self.editor.is_some() {
            if action == Action::Rename {
                return Ok(());
            }
            self.end_edit(
                EditEnd::Cancel,
                !matches!(action, Action::Close | Action::Minimize),
            )
            .await;
        }
        let dest = match action {
            Action::Nav(n) => Page::MAIN.get(n).copied(),
            Action::Go(page) => Some(page),
            Action::Rgb(2) => Some(Page::Devices),
            Action::Gear if self.state.custom => Some(Page::Tuning),
            Action::Plan => Some(Page::Power),
            _ => None,
        };
        if let Some(page) = dest {
            return self.navigate(page).await;
        }
        if action == Action::Apply && !self.state.can_apply_tuning() {
            return self.render(i);
        }
        self.state.focus = action;
        self.state.notice = None;
        if let Action::Plugin(op) = action {
            return self.plugin_action(op).await;
        }
        if let Action::Service(op) = action {
            return self.service_action(op).await;
        }
        if let Action::Mini(op) = action {
            return self.mini_action(op).await;
        }
        if action == Action::Apply && self.state.candidate {
            self.apply_candidate(false).await;
            return self.render(i);
        }
        if action == Action::IccPreset && self.icc_refresh.stale() {
            self.icc_refresh.mark(self.host.session.lease());
            if !self.refresh_icc().await {
                return self.render(i);
            }
        }
        let s = &mut self.state;
        if let Some(mut menu) = binding::menu(action, s) {
            self.gfx.fit_menu(&mut menu, self.layouts[i].height);
            if action == Action::TurboMenu && s.mode != 2 {
                s.notice = Some("选择后将切入狂暴");
            }
            s.menu = Some(menu);
            s.hover = None;
            return self.render(i);
        }
        if let Action::Tuning(op) = action {
            return self.tune_action(op).await;
        }
        if let Some(cmd) = binding::command(s, action) {
            if s.candidate {
                if let Command::Brightness(value) = cmd {
                    self.submit_level(value, false).await;
                    return self.render(i);
                }
            }
            if submit(&mut self.host, s, cmd).await {
                if action == Action::Toggle(6) && s.candidate && s.page == Page::Tuning {
                    self.tuning_read_pending = true;
                }
                if action == Action::Apply {
                    s.details.reload();
                    s.details.tune_unknown = false;
                    s.focus = Action::Tuning(TuneAction::Presets);
                }
                if action == Action::ReadGpu && s.notice.is_none() {
                    s.notice = Some(if s.candidate {
                        "已回读显卡选择"
                    } else {
                        "模拟显卡状态已刷新"
                    })
                }
                if action == Action::Toggle(8) {
                    s.notice = Some(s.wording("模拟操作 · 未关闭真实屏幕", "即将关闭屏幕"))
                }
            } else if action == Action::Apply {
                s.details.tune_unknown = true;
                s.focus = Action::Tuning(TuneAction::More);
            } else if action == Action::Mode(3) && s.prompt.is_none() {
                let snap = self.host.session.snapshot();
                if let Some(reason) = snap.custom.blocked(&snap.book, snap.tuning_access()) {
                    s.open_prompt(reason);
                }
            }
            if matches!(action, Action::ReadIcc | Action::RestoreIcc | Action::Acm) {
                self.note_icc_read();
            }
            if matches!(action, Action::Gpu(_) | Action::ReadGpu) {
                self.cancel_inaccessible_tuning();
            }
            self.arm_trial().await;
            return self.render(i);
        }
        match action {
            Action::Close => {
                self.cancel_drag();
                self.exit = Some("close");
                return Ok(());
            }
            Action::Minimize => {
                self.cancel_drag();
                self.exit = Some("mini_collapsed");
                return Ok(());
            }
            Action::Maximize => {
                let _ = ShowWindow(
                    hwnd,
                    if IsZoomed(hwnd).as_bool() {
                        SW_RESTORE
                    } else {
                        SW_MAXIMIZE
                    },
                );
            }
            Action::Pane => s.compact = Some(!s.compact.unwrap_or(self.layouts[1].width <= 960.)),
            Action::Icc => {
                use openme_ui::files::{selected, Kind};
                match selected(&mut dialog::Native(hwnd), Kind::Icc, icc::import_command).await {
                    Ok(Some(cmd)) => {
                        submit(&mut self.host, s, cmd).await;
                        self.note_icc_read();
                    }
                    Ok(None) => (),
                    Err(reason) => s.notice = Some(reason),
                }
            }
            Action::ColorImport => {
                use openme_ui::files::*;
                match selected(&mut dialog::Native(hwnd), Kind::Import, |path| async move {
                    ColorFile::import(&dialog::read(&path, COLOR_PRESET_LIMIT)?)
                })
                .await
                {
                    Ok(Some(file)) => {
                        submit(
                            &mut self.host,
                            s,
                            Command::ImportColor {
                                preset: file.preset,
                                values: file.values,
                            },
                        )
                        .await;
                    }
                    Ok(None) => (),
                    Err(reason) => s.notice = Some(reason),
                }
            }
            Action::ColorExport => {
                use openme_ui::files::*;
                if s.details.color_unconfirmed || s.details.pending_color.is_some() {
                    s.notice = Some("当前调色尚未确认，无法导出");
                    return self.render(i);
                }
                let color = self.host.session.snapshot().prefs.color;
                match selected(&mut dialog::Native(hwnd), Kind::Export, |path| async move {
                    dialog::prepare(path)?(&ColorFile::export(&color)?)
                })
                .await
                {
                    Ok(Some(())) => s.notice = Some("已导出调色预设"),
                    Ok(None) => (),
                    Err(reason) => s.notice = Some(reason),
                }
            }
            Action::ColorStep(index, direction) => {
                let knob = Action::Knob(Knob::Color(index));
                if let Some((old, range)) = knob.range(s) {
                    let value = (old + direction * range.2).clamp(range.0, range.1);
                    if value != old {
                        let preset = s.details.prefs.color.selected;
                        submit(
                            &mut self.host,
                            s,
                            Command::Calibrate {
                                preset,
                                index,
                                value,
                            },
                        )
                        .await;
                        if value == range.0 || value == range.1 {
                            s.focus = knob;
                        }
                    }
                }
            }
            Action::ZoneTab(id) => {
                s.details.zone = id;
                s.details.picker = None;
                s.details.zone_drag = None;
                s.scroll[1] = 0.;
                s.hover = None;
            }
            Action::CustomColor if i == 1 && s.page == Page::Devices => {
                let Some(rgb) = s.picker_rgb() else {
                    return Ok(());
                };
                s.scroll[1] = s
                    .details
                    .toggle_picker(&self.layouts[1], rgb, s.zone_count());
                s.hover = None;
            }
            Action::Pick(_) => (),

            Action::TuneOption(view::OptionKey::Turbo | view::OptionKey::Boost)
                if !s.tuning_access().discrete =>
            {
                ()
            }
            Action::TuneOption(key) => {
                s.details.toggle_tuning(key);
                if matches!(s.details.numeric, Some(view::NumericField::Tune(i)) if s.details.gated(i))
                {
                    self.editor.take();
                    s.details.numeric = None;
                    s.editing = false;
                }
                s.hover = None;
                if self.dragging {
                    self.release_capture();
                }
            }
            Action::Field(field) => return self.open_number(field),
            Action::Fan(..) => (),
            Action::Slider | Action::Light | Action::ZoneLevel(_) | Action::Knob(_) => (),
            Action::Tiles => {
                if let Some(order) = s.draft.clone() {
                    if submit(&mut self.host, s, Command::Layout(order)).await {
                        s.draft = None;
                        s.focus = Action::Tiles;
                        s.board = Default::default();
                    }
                } else {
                    s.draft = Some(s.tiles.clone());
                    s.notice = Some("拖动或用方向键排序 · Ctrl+Z 撤销");
                }
            }
            Action::Cancel => {
                s.draft = None;
                s.focus = Action::Tiles;
                s.board = Default::default();
            }
            Action::RemoveTile(id) => {
                if let Some(order) = &mut s.draft {
                    if let Some(next) = order.remove(id) {
                        let pos = order.iter().position(|&t| t == id).unwrap();
                        s.board.change(order, next);
                        s.focus = order
                            .get(pos)
                            .or_else(|| order.last())
                            .copied()
                            .map_or(Action::AddTile, Action::Move);
                        s.hover = None;
                    }
                }
            }
            Action::ResetTiles => {
                if let Some(order) = &mut s.draft {
                    let default = openme_protocol::TileOrder::default();
                    if *order != default && s.board.drag.is_none() {
                        s.board.change(order, default);
                        s.hover = None;
                        s.focus = Action::Tiles;
                    }
                }
            }
            Action::UndoTiles => {
                if let Some(order) = &mut s.draft {
                    s.board.undo(order);
                    s.focus = order.first().copied().map_or(Action::AddTile, Action::Move);
                    s.hover = None;
                }
            }
            Action::Move(_) => (),
            _ => s.notice = Some(s.wording("此页暂未接入 · 当前为模拟预览", "暂不支持此功能")),
        }
        self.render(i)
    }

    async unsafe fn key(&mut self, key: u16, shift: bool) -> Result<()> {
        let vk = VIRTUAL_KEY(key);
        if focus_key(vk) {
            self.state.keyboard = true;
        }
        if vk == VK_ESCAPE && self.candidate_slider() {
            self.release_capture();
            return self.render(self.active);
        }
        if self.state.update_dialog.is_some() && self.state.trial.is_none() {
            let range = self.layouts[1].update_scroll;
            let delta = match vk {
                VK_ESCAPE => return self.update_action(view::ServiceAction::UpdateClose).await,
                VK_HOME => -f32::MAX,
                VK_END => f32::MAX,
                VK_PRIOR => -range.page,
                VK_NEXT => range.page,
                VK_UP => -32.,
                VK_DOWN => 32.,
                _ => 0.,
            };
            if delta != 0. {
                return self.scroll_update(delta);
            }
        }
        let dialog = self.state.update_dialog.is_some()
            || self.state.details.data_dialog.is_some()
            || self.state.plugin_modal();
        if dialog || self.state.details.tray_draft.is_some() {
            return match vk {
                VK_ESCAPE if self.state.plugin_modal() => {
                    self.plugin_action(if self.state.native_grant_pending.is_some() {
                        view::PluginControl::NativeGrantCancel
                    } else {
                        view::PluginControl::NativeOpenDismiss
                    })
                    .await
                }
                VK_ESCAPE if dialog => self.service_action(view::ServiceAction::DialogClose).await,
                VK_ESCAPE => self.service_action(view::ServiceAction::TrayCancel).await,
                VK_F6 => self.switch().await,
                VK_RETURN | VK_SPACE => self.invoke(self.state.focus).await,
                VK_TAB | VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT => {
                    let items = &self.layouts[self.active].actions;
                    let count = items.len();
                    if count > 0 {
                        let current = items
                            .iter()
                            .position(|v| v.0 == self.state.focus)
                            .unwrap_or(0);
                        let back = matches!(vk, VK_LEFT | VK_UP) || (vk == VK_TAB && shift);
                        self.state.focus =
                            items[(current + if back { count - 1 } else { 1 }) % count].0;
                    }
                    self.render(self.active)
                }
                _ => Ok(()),
            };
        }
        if self.state.prompt.is_some() {
            let go = self.state.focus == Action::ResolveCustom(true);
            return match vk {
                VK_TAB | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
                    self.state.focus = Action::ResolveCustom(!go);
                    self.render(self.active)
                }
                VK_RETURN | VK_SPACE => self.invoke(Action::ResolveCustom(go)).await,
                VK_ESCAPE => self.invoke(Action::ResolveCustom(false)).await,
                _ => Ok(()),
            };
        }
        if self.state.trial.is_some() {
            match vk {
                VK_RETURN | VK_ESCAPE => {
                    self.resolve_trial(vk == VK_RETURN).await;
                    return self.render(self.active);
                }
                VK_F6 => return self.switch().await,
                _ => return Ok(()),
            }
        }
        if self.motion.is_some() {
            if matches!(vk, VK_ESCAPE | VK_F6 | VK_RETURN | VK_SPACE) {
                self.switch().await?;
            }
            return Ok(());
        }
        let i = self.active;
        if self.active == 1
            && (self.state.board.drag.is_some()
                || self
                    .state
                    .details
                    .mini_edit
                    .as_ref()
                    .is_some_and(|d| d.drag.is_some()))
        {
            if vk == VK_ESCAPE {
                self.cancel_drag();
                self.render(1)?;
            }
            return Ok(());
        }
        if vk == VK_ESCAPE
            && self
                .state
                .details
                .mini_edit
                .as_ref()
                .is_some_and(MiniDraft::moving)
        {
            self.cancel_drag();
            return self.render(1);
        }
        self.state.notice = None;
        if vk == VK_F8 {
            if !self.stop_sampling().await {
                return Ok(());
            }
            self.end_edit(EditEnd::Cancel, true).await;
            self.end_drag().await;
            self.state.details.picker = None;
            self.cancel_drag();
            self.state.menu = None;
            self.state.hover = None;
        }
        if let Some(menu) = &mut self.state.menu {
            match vk {
                VK_UP | VK_DOWN
                    if matches!(menu.owner, Action::ChangeLimit | Action::TurboMenu)
                        && menu.cursor.is_none()
                        && menu.selected.is_none() =>
                {
                    menu.cursor = Some(if vk == VK_UP { menu.rows.len() - 1 } else { 0 });
                    menu.step(0);
                }
                VK_HOME | VK_END if menu.owner == Action::ChangeRate => {
                    menu.rate_edge(vk == VK_END)
                }
                VK_UP => menu.step(-1),
                VK_DOWN => menu.step(1),
                VK_RETURN | VK_SPACE => {
                    let pick = menu.cursor;
                    return self.choose(pick).await;
                }
                VK_ESCAPE | VK_TAB => return self.choose(None).await,
                VK_F6 => return self.switch().await,
                _ => return Ok(()),
            }
            return self.render(i);
        }
        if self.dragging && matches!(self.state.focus, Action::ZoneLevel(_)) && vk == VK_ESCAPE {
            self.release_capture();
            return self.render(i);
        }
        if self.dragging && matches!(self.state.focus, Action::Knob(Knob::Color(_))) {
            if vk == VK_ESCAPE {
                self.end_drag().await;
                return self.render(i);
            }
            if vk != VK_F6 {
                self.flush_color().await;
                if !color_barrier(self.dragging, self.state.details.color_unconfirmed) {
                    return self.render(i);
                }
            }
        }
        if self.dragging
            && matches!(self.state.focus, Action::Pick(_))
            && !matches!(vk, VK_ESCAPE | VK_F6)
        {
            return Ok(());
        }
        if self.dragging {
            self.end_drag().await
        }
        if i == 1 && self.state.details.picker.is_some() {
            if vk == VK_ESCAPE {
                return self.invoke(Action::CustomColor).await;
            }
            if let Action::Pick(part) = self.state.focus {
                let delta = match vk {
                    VK_LEFT => Some((-1, 0)),
                    VK_RIGHT => Some((1, 0)),
                    VK_DOWN => Some((0, -1)),
                    VK_UP => Some((0, 1)),
                    VK_HOME => Some((-360, 0)),
                    VK_END => Some((360, 0)),
                    _ => None,
                };
                if let Some((dx, dy)) = delta {
                    if let Some(rgb) = self
                        .state
                        .details
                        .picker
                        .as_mut()
                        .and_then(|p| p.adjust(part, dx, dy))
                    {
                        self.commit_rgb(rgb).await;
                    }
                    return self.render(i);
                }
            }
        }
        if i == 1 && self.state.page == Page::MiniLayout {
            if let Some(op) = self.mini_key(vk) {
                return self.invoke(Action::Mini(op)).await;
            }
        }
        if i == 1 && self.state.draft.is_some() {
            if key == 0x5A && GetKeyState(VK_CONTROL.0 as i32) < 0 {
                return self.invoke(Action::UndoTiles).await;
            }
            if vk == VK_DELETE {
                if let Action::Move(id) = self.state.focus {
                    return self.invoke(Action::RemoveTile(id)).await;
                }
            }
        }
        match vk {
            VK_ESCAPE if i == 1 && self.state.details.confirm.is_some() => {
                return self.service_action(view::ServiceAction::Cancel).await
            }
            VK_ESCAPE if i == 1 && self.state.details.pending_tune.is_some() => {
                return self.invoke(Action::Tuning(TuneAction::Cancel)).await
            }
            VK_F2
                if i == 1
                    && self.state.page == Page::Tuning
                    && self.state.details.pending_tune.is_none() =>
            {
                return self.invoke(Action::Tuning(TuneAction::RenamePreset)).await
            }
            VK_ESCAPE if i == 1 && self.state.draft.is_some() => {
                self.cancel_drag();
                return self.invoke(Action::Cancel).await;
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END
                if i == 1
                    && self.state.draft.is_some()
                    && matches!(self.state.focus, Action::Move(_)) =>
            {
                if let (Action::Move(id), Some(order)) = (self.state.focus, &mut self.state.draft) {
                    let step = match vk {
                        VK_HOME => TileStep::Home,
                        VK_END => TileStep::End,
                        VK_LEFT => TileStep::Left,
                        VK_RIGHT => TileStep::Right,
                        VK_UP => TileStep::Up,
                        _ => TileStep::Down,
                    };
                    self.state
                        .board
                        .reorder(&self.layouts[i], order, id, step, self.animations);
                    return self.render(i);
                }
            }
            VK_ESCAPE => {
                if i == 1 {
                    if let Some(parent) = self.state.page.parent() {
                        return self.navigate(parent).await;
                    }
                }
                self.exit = Some("escape");
                return Ok(());
            }
            VK_F6 => return self.invoke(Action::Switch).await,
            VK_F4 => {
                let speed = (self.state.details.options.panel.speed() + 1) % DURATION.len();
                if submit(
                    &mut self.host,
                    &mut self.state,
                    Command::Preference(Preference::Motion(speed)),
                )
                .await
                {
                    self.state.notice =
                        Some(["极速 · 147 ms", "标准 · 220 ms", "柔和 · 352 ms"][speed]);
                }
            }
            VK_F8 => {
                let s = &mut self.state;
                let next = (self.host.session.snapshot().profile + 1) % 3;
                if !submit(&mut self.host, s, Command::MockProfile(next)).await {
                    return self.render(i);
                }
                if s.integrated && s.page == Page::Tuning {
                    s.page = Page::Overview;
                }
                s.focus = if i == 0 {
                    Action::Slider
                } else {
                    Action::Nav(s.page.nav())
                };
                s.keyboard = false;
                s.details.pending_tune = None;
                s.details.pending_import = None;
                s.details.confirm = None;
                s.details.ceiling_edit = None;
                s.scroll = [0.; 2];
                s.notice = Some(s.capability());
                shell::fit_mini(self.windows.0[0], s, self.mini_temporary)?;
            }
            VK_RETURN | VK_SPACE => {
                if self.layouts[i].area(self.state.focus).w > 0. {
                    return self.invoke(self.state.focus).await;
                }
            }
            VK_TAB => {
                let actions = &self.layouts[i].actions;
                let pos = actions
                    .iter()
                    .position(|(a, _)| *a == self.state.focus)
                    .unwrap_or(if shift { 0 } else { actions.len() - 1 });
                self.state.focus =
                    actions[(pos + if shift { actions.len() - 1 } else { 1 }) % actions.len()].0;
            }
            VK_LEFT | VK_DOWN | VK_RIGHT | VK_UP | VK_HOME | VK_END
                if matches!(self.state.focus, Action::Field(_))
                    && self.layouts[i].area(self.state.focus).w > 0. =>
            {
                if let Action::Field(field) = self.state.focus {
                    self.adjust_value(field.control(), vk).await;
                }
            }
            VK_LEFT | VK_DOWN | VK_RIGHT | VK_UP | VK_HOME | VK_END
                if self.layouts[i].area(self.state.focus).w > 0.
                    && self.state.focus.range(&self.state).is_some() =>
            {
                self.adjust_value(self.state.focus, vk).await;
            }
            VK_PRIOR | VK_NEXT | VK_HOME | VK_END => {
                self.state.keyboard = false;
                self.state.scroll[i] = match vk {
                    VK_HOME => 0.,
                    VK_END => self.layouts[i].max_scroll,
                    VK_PRIOR => self.state.scroll[i] - 240.,
                    _ => self.state.scroll[i] + 240.,
                }
                .clamp(0., self.layouts[i].max_scroll);
            }
            _ => return Ok(()),
        }
        self.render(i)
    }
    async unsafe fn choose(&mut self, index: Option<usize>) -> Result<()> {
        if let (Some(menu), Some(i)) = (&mut self.state.menu, index) {
            if menu.turn_rate_page(i) {
                return self.render(self.active);
            }
        }
        if let Some(menu) = self.state.menu.take() {
            if menu.owner == Action::TurboMenu {
                self.state.focus = Action::TurboMenu;
                if self.state.notice == Some("选择后将切入狂暴") {
                    self.state.notice = None;
                }
            }
            if menu.owner == Action::IccPreset && self.icc_refresh.dirty.is_some() {
                self.state.hover = None;
                return self.render(self.active);
            }
            let index = index.filter(|&i| menu.enabled(i));
            if let Action::Service(op) = menu.owner {
                self.state.hover = None;
                if let Some(index) = index {
                    if let Some(key) = op.select(&self.state, index) {
                        submit(&mut self.host, &mut self.state, Command::Preference(key)).await;
                    }
                }
                return self.render(self.active);
            }
            if let Action::Mini(a) = menu.owner {
                if let (Some(d), Some(i)) = (&mut self.state.details.mini_edit, index) {
                    if let Some(f) = d.choose(a, i) {
                        self.state.focus = Action::Mini(f);
                    }
                }
                self.state.hover = None;
                return self.render(self.active);
            }
            if menu.owner == Action::AddTile {
                let s = &mut self.state;
                if let (Some(order), Some(row)) = (&mut s.draft, index) {
                    let chosen = order.missing(s.details.plugins.prefs).nth(row);
                    if let Some(id) = chosen {
                        if let Some(next) = order.add(id) {
                            s.board.change(order, next);
                            s.focus = Action::Move(id);
                        }
                    }
                }
                s.hover = None;
                return self.render(self.active);
            }
            if let (Action::Tuning(op), Some(i)) = (menu.owner, index) {
                let choice = match op {
                    TuneAction::Presets => Some(TuneAction::Select(i)),
                    TuneAction::More => self
                        .state
                        .details
                        .tools(self.state.tuning_access(), self.state.candidate)
                        .get(i)
                        .map(|entry| entry.0),
                    _ => None,
                };
                self.state.hover = None;
                if let Some(choice) = choice {
                    return self.tune_action(choice).await;
                }
            }
            if let Some(cmd) = index.and_then(|i| binding::choice(menu.owner, i, &self.state)) {
                if submit(&mut self.host, &mut self.state, cmd).await
                    && menu.owner == Action::LightingExample
                {
                    self.state.details.picker = None;
                    self.state.details.zone_drag = None;
                    self.state.focus = Action::LightingExample;
                    self.state.scroll[1] = 0.;
                    shell::fit_mini(self.windows.0[0], &self.state, self.mini_temporary)?;
                }
                if menu.owner == Action::IccPreset {
                    self.note_icc_read();
                }
                self.arm_trial().await;
            }
            self.state.hover = None;
            self.render(self.active)?;
        }
        Ok(())
    }
    unsafe fn cancel_drag(&mut self) -> bool {
        if self
            .state
            .details
            .mini_edit
            .as_mut()
            .is_some_and(|d| d.cancel_drag())
        {
            self.release_capture();
            self.state.hover = None;
            return true;
        }
        if self.state.board.drag.is_none() {
            return false;
        }
        if let Some(order) = &mut self.state.draft {
            self.state.board.cancel_drag(order);
        }
        if GetCapture() == self.active_hwnd() {
            let _ = ReleaseCapture();
        }
        true
    }
    unsafe fn tile_mouse(&mut self, msg: u32, x: f32, y: f32, hit: Option<Action>) -> Result<bool> {
        if self.active != 1 {
            return Ok(false);
        }
        let Some(order) = &mut self.state.draft else {
            return Ok(false);
        };
        let l = &self.layouts[1];
        let board = &mut self.state.board;
        if msg == WM_LBUTTONDOWN {
            if let Some(Action::Move(id)) = hit {
                self.state.keyboard = false;
                self.state.notice = None;
                self.state.focus = Action::Move(id);
                self.state.hover = None;
                board.begin(id, x, y, l, order);
                if board.drag.is_none() {
                    return Ok(true);
                }
                SetCapture(self.windows.0[1]);
                if GetCapture() != self.windows.0[1] {
                    board.cancel_drag(order);
                }
            } else {
                return Ok(false);
            }
        } else if board.drag.is_some() {
            if msg == WM_MOUSEMOVE && x == -100. && y == -100. {
                return Ok(true);
            }
            board.sample(x, y);
            if msg == WM_LBUTTONUP {
                board.drop_at(l, order, self.animations);
                if GetCapture() == self.windows.0[1] {
                    let _ = ReleaseCapture();
                }
                self.render(1)?;
            }
        } else {
            return Ok(false);
        }
        // Coalesce input until the next presentation. Holding still must not spin.
        Ok(true)
    }
    fn moving(&self) -> bool {
        self.motion.is_some()
            || (self.active == 1 && self.state.draft.is_some() && self.state.board.moving())
            || (self.active == 1
                && self
                    .state
                    .details
                    .mini_edit
                    .as_ref()
                    .is_some_and(MiniDraft::moving))
    }
    async unsafe fn dispatch(&mut self, hwnd: HWND, event: Event) -> Result<()> {
        if link::busy(&mut self.host)
            && matches!(event, Event::Timer(ICC_TIMER | service::UPDATE_TIMER))
        {
            if matches!(event, Event::Timer(ICC_TIMER)) {
                self.stop_icc_timer()
            }
            return Ok(());
        }
        if matches!(event, Event::Timer(ICC_TIMER)) {
            if hwnd != self.windows.0[1] {
                return Ok(());
            }
            let Some(due) = self.icc_refresh.due else {
                return Ok(());
            };
            self.stop_icc_timer();
            if std::time::Instant::now() >= due && self.icc_ready() {
                self.refresh_icc().await;
                self.render(1)?;
            }
            return Ok(());
        }
        if let Event::Timer(id @ sampling::FIRST_TIMER..) = event {
            return self.sample_timer(hwnd, id).await;
        }
        if matches!(event, Event::Timer(service::UPDATE_TIMER)) {
            if self.update_armed && self.update_visible() {
                if self.update_pending && !self.state.repairing_plans {
                    self.present_update();
                    if self.update_pending {
                        return Ok(());
                    }
                } else if !self.load_update().await {
                    return Ok(());
                }
                self.render(1)?;
            }
            return Ok(());
        }
        if matches!(event, Event::Timer(INPUT_TIMER)) {
            return self.input_timer(hwnd).await;
        }
        if matches!(event, Event::Timer(interaction::PICK_TIMER)) {
            if self.pick_sample(hwnd, false).await {
                self.render(self.active)?;
            }
            return Ok(());
        }
        if matches!(event, Event::Timer(TRIAL_TIMER)) {
            return self.trial_timer(hwnd).await;
        }
        if matches!(event, Event::Timer(COLOR_TIMER)) {
            if self
                .color_window
                .as_ref()
                .is_some_and(|w| std::time::Instant::now() >= w.due)
                && self.flush_color().await
            {
                self.render(self.active)?;
            }
            return Ok(());
        }
        if matches!(event, Event::Timer(shell::NOTICE)) {
            let _ = KillTimer(hwnd, shell::NOTICE);
            if self.state.notice.take().is_some() && !self.moving() {
                self.render(self.active)?;
            }
            return Ok(());
        }
        if matches!(event, Event::Dpi | Event::DpiDuringMove) {
            if hwnd == self.active_hwnd() {
                self.cancel_drag();
            }
            if self.state.details.zone_drag.is_some() || matches!(self.state.focus, Action::Pick(_))
            {
                self.release_capture();
            }
            // WM_DPICHANGED has already applied the suggested outer bounds.
            if self.motion.is_none() {
                if hwnd == self.windows.0[0] && matches!(event, Event::Dpi) {
                    shell::fit_mini(hwnd, &self.state, self.mini_temporary)?;
                }
                if hwnd == self.active_hwnd() {
                    self.refresh(true)?;
                }
            }
            return Ok(());
        }
        if hwnd != self.active_hwnd()
            && !(hwnd == self.windows.0[1 - self.active]
                && from_fading_window(self.motion.is_some(), &event))
        {
            return Ok(());
        }
        let i = self.active;
        if i == 1 && self.state.page == Page::Display {
            match event {
                Event::Activated | Event::Settings | Event::Visibility(true) => {
                    let close = self
                        .state
                        .menu
                        .as_ref()
                        .is_some_and(|m| m.owner == Action::IccPreset);
                    if close {
                        self.state.menu = None;
                        self.state.hover = None;
                    }
                    self.mark_icc();
                    if close && self.motion.is_none() && !matches!(event, Event::Settings) {
                        self.render(1)?;
                    }
                }
                Event::Visibility(false) => self.cancel_icc_read(),
                Event::LostFocus => self.stop_icc_timer(),
                _ => (),
            }
        }
        // Queued child notifications can survive destruction and HWND reuse.
        let source = match event {
            Event::NumericChanged(h, g) | Event::NumericBlur(h, g) => Some((h, g)),
            Event::Edit(_, _, source) => source,
            _ => None,
        };
        if source
            .is_some_and(|id| self.editor.as_ref().map(|ed| (ed.hwnd, ed.generation)) != Some(id))
        {
            return Ok(());
        }
        match event {
            Event::Accessibility => return self.accessible_action(hwnd).await,
            Event::Visibility(true) if self.update_visible() => {
                if self.load_update().await {
                    self.render(1)?
                }
                return Ok(());
            }
            Event::Visibility(true) if self.motion.is_none() && self.layouts[i].has_live() => {
                self.paint_live()?;
                self.publish_accessibility();
                return Ok(());
            }
            Event::SyncAccessibility | Event::Visibility(true) => {
                self.publish_accessibility();
                return Ok(());
            }
            _ => (),
        }
        if self.state.update_dialog.is_some() && self.state.trial.is_none() {
            match event {
                Event::Wheel(d) => return self.scroll_update(d),
                Event::CaptureLost | Event::LostFocus => {
                    if let Some(dialog) = &mut self.state.update_dialog {
                        if dialog.drag.take().is_some() && GetCapture() == hwnd {
                            let _ = ReleaseCapture();
                        }
                    }
                }
                Event::Mouse(msg, x, y) => {
                    let geometry = self.layouts[1].update_scroll;
                    if let Some(dialog) = &mut self.state.update_dialog {
                        let start = msg == WM_LBUTTONDOWN
                            && geometry.max > 0.
                            && geometry.track.contains(x, y);
                        if start {
                            SetCapture(hwnd);
                        }
                        if start || dialog.drag.is_some() {
                            let captured = GetCapture() == hwnd;
                            let changed = update_thumb_event(dialog, geometry, msg, x, y, captured);
                            if msg == WM_LBUTTONUP && captured {
                                let _ = ReleaseCapture();
                            }
                            return if changed { self.render(1) } else { Ok(()) };
                        }
                    }
                }
                _ => (),
            }
        }
        if self.state.details.ceiling_edit.is_some() && self.route_ceiling(&event).await? {
            return Ok(());
        }
        if (self.state.prompt.is_some()
            || (self.state.update_dialog.is_some()
                || self.state.details.data_dialog.is_some()
                || self.state.plugin_modal()))
            && matches!(event, Event::Switch | Event::Wheel(_) | Event::Maximize)
        {
            return Ok(());
        }
        if (self.state.trial.is_some() || self.state.details.tray_draft.is_some())
            && matches!(event, Event::Wheel(_))
        {
            return Ok(());
        }
        match event {
            Event::Visibility(false) => {
                if self.candidate_slider() {
                    self.release_capture();
                }
                if i == 1 {
                    self.stop_update_timer()
                }
                if self.motion.is_none() {
                    self.tuning_read_pending = false;
                }
            }
            Event::Visibility(true) => (),
            Event::Dismiss => {
                self.state.turbo_pressed = None;
                self.choose(None).await?;
            }
            Event::Close => {
                self.end_drag().await;
                self.cancel_drag();
                self.end_edit(EditEnd::Cancel, false).await;
                self.exit = Some("close");
            }
            Event::Maximize if self.motion.is_none() && i == 1 => {
                self.end_drag().await;
                self.state.menu = None;
                self.state.keyboard = false;
                self.state.hover = None;
                self.invoke(Action::Maximize).await?;
            }
            Event::FrameLeave(g) => {
                if self.editor.as_ref().is_some_and(|ed| ed.generation == g) {
                    self.end_edit(EditEnd::Outside, true).await;
                    self.render(i)?;
                }
            }
            Event::LostFocus if self.motion.is_none() => {
                let picking = self.dragging
                    && matches!(
                        self.state.focus,
                        Action::Pick(_) | Action::ZoneLevel(_) | Action::Knob(Knob::Color(_))
                    );
                let editing_input = self.input.is_some();
                self.end_drag().await;
                let hide = self.state.menu.take().is_some();
                let dropped = self.cancel_drag();
                if self.end_edit(EditEnd::Outside, false).await
                    || hide
                    || dropped
                    || picking
                    || editing_input
                {
                    self.render(i)?;
                }
                let mut pid = 0;
                GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
                if i == 0 && self.state.details.options.panel.auto_hide && pid != std::process::id()
                {
                    self.exit = Some("deactivated")
                }
            }
            Event::NumericBlur(h, _) => {
                if self.editor.as_ref().is_some_and(|ed| ed.hwnd == h)
                    && self.state.details.numeric.is_some()
                    && GetFocus() != h
                {
                    self.end_edit(EditEnd::Cancel, false).await;
                    self.render(i)?;
                }
            }
            Event::Edit(key, shift, _) => {
                if key == 119 && self.editor.is_some() {
                    self.key(key, false).await?;
                } else if key == 117 && self.editor.is_some() {
                    self.switch().await?;
                } else if self.end_edit(EditEnd::key(key), true).await {
                    if key == 9 {
                        self.key(9, shift).await?
                    } else {
                        self.render(i)?;
                    }
                }
            }
            Event::Switch => self.switch().await?,
            Event::Moved
                if i == 0
                    && self.motion.is_none()
                    && IsWindowVisible(hwnd).as_bool()
                    && !IsIconic(hwnd).as_bool() =>
            {
                self.mini_moved(hwnd).await?;
            }
            Event::Settings => {
                // WM_DISPLAYCHANGE may precede the resident's fresh snapshot.
                if self
                    .state
                    .menu
                    .as_ref()
                    .is_some_and(|m| m.owner == Action::ChangeRate)
                {
                    self.state.menu = None;
                    self.state.hover = None;
                }
                self.state.details.invalidate_tuning_metrics();
                self.update_settings();
                if self.motion.is_none() {
                    shell::fit_mini(self.windows.0[0], &self.state, self.mini_temporary)?;
                    self.render(i)?;
                }
            }
            Event::Resize | Event::Paint if self.motion.is_none() && !IsIconic(hwnd).as_bool() => {
                self.refresh(matches!(event, Event::Resize))?;
            }
            Event::AltArrow(k)
                if k == VK_DOWN.0
                    && self.state.focus == Action::TurboMenu
                    && self.state.menu.is_none()
                    && self.state.can_select_turbo() =>
            {
                self.invoke(Action::TurboMenu).await?;
            }
            Event::AltArrow(k)
                if i == 1 && self.state.page == Page::MiniLayout && self.state.menu.is_none() =>
            {
                self.key(k, false).await?
            }
            Event::Key(k, shift) => self.key(k, shift).await?,
            // A successful drop releases capture itself. Its landing animation
            // belongs to the new draft and no longer owns a drag.
            Event::CaptureLost
                if !self.dragging
                    && self
                        .state
                        .details
                        .mini_edit
                        .as_ref()
                        .is_some_and(|d| d.drag.is_none()) =>
            {
                ()
            }
            Event::CaptureLost => {
                let picking = self.dragging
                    && matches!(
                        self.state.focus,
                        Action::Pick(_) | Action::ZoneLevel(_) | Action::Knob(Knob::Color(_))
                    );
                let editing_input = self.input.is_some();
                self.end_drag().await;
                if self.cancel_drag() || picking || editing_input {
                    self.render(i)?;
                }
            }
            Event::Wheel(d)
                if self
                    .state
                    .menu
                    .as_ref()
                    .is_some_and(|m| matches!(m.owner, Action::PowerPlans | Action::IccPreset)) =>
            {
                if let Some(m) = &mut self.state.menu {
                    m.page_plans(d > 0.);
                }
                self.render(i)?;
            }
            Event::Wheel(_) if self.state.blocks_wheel() => (),
            Event::Wheel(d)
                if self.motion.is_none()
                    && !self.state.editing
                    && !self.dragging
                    && self.state.board.drag.is_none() =>
            {
                let scroll = (self.state.scroll[i] + d).clamp(0., self.layouts[i].max_scroll);
                if scroll != self.state.scroll[i] {
                    self.state.scroll[i] = scroll;
                    self.state.keyboard = false;
                    self.state.hover = None;
                    self.render(i)?;
                }
            }
            Event::Mouse(msg, x, y) => {
                if msg == WM_LBUTTONDOWN {
                    self.state.keyboard = false;
                }
                if self.motion.is_some() {
                    if msg == WM_LBUTTONDOWN {
                        self.switch().await?
                    }
                    return Ok(());
                }
                if let Some(menu) = &mut self.state.menu {
                    let row = menu.at(&self.layouts[i], x, y);
                    if menu.owner == Action::TurboMenu {
                        match msg {
                            WM_LBUTTONDOWN => {
                                menu.pressed_row = row;
                                if row.is_none() {
                                    self.choose(None).await?;
                                }
                            }
                            WM_LBUTTONUP => {
                                let pick = row.filter(|_| row == menu.pressed_row);
                                self.choose(pick).await?;
                            }
                            WM_MOUSEMOVE if menu.cursor != row => {
                                menu.cursor = row;
                                self.render(i)?;
                            }
                            _ => (),
                        }
                        return Ok(());
                    }
                    if msg == WM_MOUSEMOVE && menu.cursor != row {
                        menu.cursor = row;
                        self.render(i)?;
                    }
                    if msg != WM_LBUTTONDOWN {
                        return Ok(());
                    }
                    self.choose(row).await?;
                    if y >= 32. {
                        return Ok(());
                    }
                }
                let a = self.layouts[i].hit(x, y);
                if msg == WM_LBUTTONDOWN && a == Some(Action::TurboMenu) {
                    self.state.turbo_pressed = Some(self.state.mode_revision);
                    self.state.focus = Action::TurboMenu;
                    return self.render(i);
                }
                if msg == WM_LBUTTONUP {
                    if let Some(revision) = self.state.turbo_pressed.take() {
                        if revision == self.state.mode_revision
                            && a == Some(Action::TurboMenu)
                            && self.state.can_select_turbo()
                        {
                            self.invoke(Action::TurboMenu).await?;
                        }
                        return Ok(());
                    }
                }
                if self.state.prompt.is_some()
                    || self.state.details.tray_draft.is_some()
                    || (self.state.update_dialog.is_some()
                        || self.state.details.data_dialog.is_some()
                        || self.state.plugin_modal())
                {
                    if msg == WM_LBUTTONDOWN {
                        if let Some(action) = a {
                            return self.invoke(action).await;
                        }
                    } else if msg == WM_MOUSEMOVE && self.state.hover != a {
                        self.state.hover = a;
                        return self.render_hover(i);
                    }
                    return Ok(());
                }
                if msg == WM_LBUTTONDOWN && self.input.is_some() {
                    self.end_drag().await;
                }
                if i == 1
                    && self.state.page == Page::MiniLayout
                    && self.mini_mouse(msg, x, y, a).await?
                {
                    return Ok(());
                }
                if self.tile_mouse(msg, x, y, a)? {
                    return Ok(());
                }
                if msg == WM_LBUTTONDOWN {
                    if self.dragging
                        && matches!(self.state.focus, Action::ZoneLevel(_) | Action::Pick(_))
                    {
                        self.release_capture();
                    }
                    if self.dragging && matches!(self.state.focus, Action::Knob(Knob::Color(_))) {
                        if matches!(
                            a,
                            Some(
                                Action::ColorPreset
                                    | Action::Filter
                                    | Action::ResetColor
                                    | Action::ColorImport
                                    | Action::ColorExport
                                    | Action::Service(_)
                                    | Action::ColorStep(..)
                            )
                        ) {
                            self.flush_color().await;
                            if !color_barrier(self.dragging, self.state.details.color_unconfirmed) {
                                return self.render(i);
                            }
                        }
                        self.end_drag().await;
                    }
                    self.state.keyboard = false;
                    self.state.notice = None;
                    if self.editor.is_some() && a != Some(Action::Rename) {
                        let consume = EditEnd::consumes_click(&self.state, y);
                        self.end_edit(EditEnd::Outside, true).await;
                        // Creating the first preset can replace the entire empty-state layout.
                        if consume {
                            self.state.hover = None;
                            return self.render(i);
                        }
                    }
                    if let Some(action) = a {
                        if let Action::Pick(part) = action {
                            if let Some(picker) = &mut self.state.details.picker {
                                SetCapture(hwnd);
                                if GetCapture() == hwnd {
                                    self.dragging = true;
                                    self.state.focus = action;
                                    picker.begin();
                                    picker.drag(part, self.layouts[i].area(action), x, y);
                                    self.begin_pick();
                                    self.render(i)?;
                                }
                            }
                            return Ok(());
                        }
                        if action.range(&self.state).is_some() {
                            SetCapture(hwnd);
                            self.dragging = GetCapture() == hwnd;
                            self.state.details.color_dragging =
                                self.dragging && matches!(action, Action::Knob(Knob::Color(_)));
                            self.state.focus = action;
                            if action == Action::Slider && self.state.candidate {
                                self.level_drag.reset();
                                if !self.dragging {
                                    return self.render(i);
                                }
                            }
                            if !self.dragging
                                && matches!(
                                    action,
                                    Action::Knob(Knob::Color(_)) | Action::ZoneLevel(_)
                                )
                            {
                                return self.render(i);
                            }
                            if matches!(action, Action::Fan(..)) {
                                let node = self.layouts[i].area(action);
                                self.fan_grab_offset = y - node.y - node.h / 2.;
                            } else {
                                self.set_slider(x, y).await;
                            }
                        }
                        self.invoke(action).await?;
                    } else {
                        self.end_edit(EditEnd::Cancel, true).await;
                        self.render(i)?;
                    }
                } else if self.dragging {
                    if msg == WM_MOUSEMOVE && x == -100. && y == -100. {
                        return Ok(());
                    }
                    if let Action::Pick(part) = self.state.focus {
                        if GetCapture() != hwnd
                            || (self.pick_stream.is_some() && !self.pick_valid(hwnd))
                        {
                            self.end_drag().await;
                            return self.render(i);
                        }
                        let rect = self.layouts[i].area(self.state.focus);
                        if let Some(picker) = &mut self.state.details.picker {
                            let changed = picker.drag(part, rect, x, y);
                            if msg == WM_LBUTTONUP {
                                let mut final_rgb = picker.finish();
                                if let Some(stream) = &self.pick_stream {
                                    final_rgb = final_rgb.and_then(|rgb| stream.terminal(rgb));
                                }
                                self.end_drag().await;
                                if let Some(rgb) = final_rgb {
                                    self.commit_rgb(rgb).await;
                                }
                                return self.render(i);
                            }
                            let sent = self.pick_sample(hwnd, changed).await;
                            if changed || sent {
                                self.render(i)?;
                            }
                        }
                        return Ok(());
                    }
                    if let Action::ZoneLevel(id) = self.state.focus {
                        if GetCapture() != hwnd {
                            self.release_capture();
                            return self.render(i);
                        }
                        let changed = self.set_slider(x, y).await;
                        if msg == WM_LBUTTONUP {
                            let level = self.state.finish_level(id);
                            self.release_capture();
                            if let Some(n) = level {
                                self.set_value(n).await;
                            }
                            return self.render(i);
                        }
                        if changed {
                            self.render(i)?;
                        }
                        return Ok(());
                    }
                    if self.candidate_slider() && GetCapture() != hwnd {
                        self.release_capture();
                        return self.render(i);
                    }
                    if i == 1
                        && msg == WM_MOUSEMOVE
                        && self.candidate_slider()
                        && shell::queued_drag_x(hwnd).is_some()
                    {
                        return Ok(());
                    }
                    let mut changed = self.set_slider(x, y).await;
                    if msg == WM_LBUTTONUP {
                        changed |= self.flush_input().await;
                        if self.candidate_slider() && GetCapture() == hwnd {
                            let previous = self.state.notice;
                            self.level_retry = self.level_drag.finish(&mut self.state.notice);
                            changed |= previous != self.state.notice;
                        }
                        // Mouse-up after a timer flush can change only the status text.
                        changed |= self.state.details.color_dragging;
                        changed |= self.flush_color().await;
                        self.end_drag().await
                    }
                    if changed && msg == WM_MOUSEMOVE && self.paint_pending_brightness(i)? {
                        return Ok(());
                    }
                    if changed {
                        self.render(i)?
                    }
                } else if msg == WM_MOUSEMOVE && self.state.hover != a {
                    self.state.hover = a;
                    if !self.moving() {
                        self.render_hover(i)?;
                    }
                }
            }
            Event::Timer(SETTLE) => {
                let _ = KillTimer(hwnd, SETTLE);
                if let Some(ms) = self.probe.idle {
                    self.probe.idle_start = Some((now(), self.gfx.presents, self.gfx.commits));
                    if SetTimer(hwnd, IDLE, ms, None) == 0 {
                        return Err(Error::from_win32());
                    }
                }
            }
            Event::Timer(IDLE) => {
                if let Some((start, p, c)) = self.probe.idle_start {
                    self.probe.idle_result =
                        Some((now() - start, self.gfx.presents - p, self.gfx.commits - c));
                    self.exit = Some("idle_complete");
                }
            }
            _ => (),
        }
        Ok(())
    }

    // This driver only posts commands into the normal message pump when explicitly requested.
    unsafe fn advance_auto(&mut self) -> Result<()> {
        if self.probe.cycles == 0 && self.probe.idle.is_none() {
            return Ok(());
        }
        if self.auto_stage == 2 {
            self.probe.completed += 1;
            self.auto_stage = 0;
        }
        if self.probe.completed < self.probe.cycles {
            self.auto_stage = 1;
            let hwnd = self.windows.0[self.active];
            let b = self.layouts[self.active].area(Action::Slider);
            let scale = self.sizes[self.active].2 as f32 / 96.;
            let y = ((b.y + b.h / 2.) * scale).round() as isize;
            if self.active == 0 {
                for (msg, part) in [
                    (WM_LBUTTONDOWN, 0.2),
                    (WM_MOUSEMOVE, 0.5),
                    (WM_LBUTTONUP, 0.8),
                ] {
                    let x = ((b.x + b.w * part) * scale).round() as isize;
                    PostMessageW(hwnd, msg, WPARAM(0), LPARAM((y << 16) | x))?;
                }
            }
            PostMessageW(hwnd, WM_APP + 21, WPARAM(0), LPARAM(0))?;
            PostMessageW(hwnd, WM_KEYDOWN, WPARAM(VK_F6.0 as usize), LPARAM(0))?;
            if !self.animations || self.state.details.options.panel.motion_off() {
                self.auto_stage = 2;
                PostMessageW(
                    self.windows.0[1 - self.active],
                    WM_KEYDOWN,
                    WPARAM(VK_F6.0 as usize),
                    LPARAM(0),
                )?;
                PostMessageW(hwnd, WM_APP + 20, WPARAM(0), LPARAM(0))?;
            }
        } else if self.probe.idle.is_some() {
            if SetTimer(self.windows.0[self.active], SETTLE, 250, None) == 0 {
                return Err(Error::from_win32());
            }
        } else {
            self.exit = Some("cycles_complete")
        }
        Ok(())
    }

    async unsafe fn drain(&mut self) -> Result<()> {
        self.discard_blocked_pulse();
        while let Some((hwnd, event)) =
            shell::next(self.state.board.drag.is_none() && self.state.details.mini_edit.is_none())
        {
            if self.level_retry.is_some() && interaction::LevelRetry::intervenes(&event) {
                self.level_retry = None;
            }
            let notice = self.state.notice;
            self.gfx.interactive =
                matches!(event, Event::Mouse(WM_MOUSEMOVE, ..) | Event::Wheel(_));
            let result = self.dispatch(hwnd, event).await;
            self.gfx.interactive = false;
            result?;
            if self.state.notice != notice && self.state.notice.is_some() {
                let _ = SetTimer(self.active_hwnd(), shell::NOTICE, 1800, None);
            }
            if self.exit.is_some() {
                break;
            }
        }
        self.retry_terminal_level().await?;
        if self.exit.is_some() {
            self.cancel_icc_read();
        } else {
            self.arm_icc();
        }
        self.finish_modal_samples()
    }

    async unsafe fn wake(&mut self, target: Target) -> Result<()> {
        self.exit = None;
        let full = target == Target::Full
            || (self.state.update_dialog.is_some()
                || self.state.details.data_dialog.is_some()
                || self.state.plugin_modal());
        let hwnd = self.active_hwnd();
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        if self.motion.as_ref().map_or(self.active == 1, |m| m.to_full) != full {
            self.switch().await?;
        } else {
            if full && self.state.page == Page::Plugins && !self.load_plugins().await {
                return Ok(());
            }
            if full && !self.wake_updates().await {
                return Ok(());
            }
            // Resume can keep the very same Full window after Drain relinquished
            // its catalogue. There is no switch() to reacquire the new page.
            if full
                && self.state.page == Page::Tuning
                && !self.host.session.snapshot().book.valid()
                && !self.load_catalogue().await
            {
                return Ok(());
            }
            self.tuning_read_pending = full
                && self.state.candidate
                && !self.state.declarative
                && self.state.page == Page::Tuning;
            if self.motion.is_none() {
                if !full {
                    self.restore_mini()?;
                }
                let _ = ShowWindow(hwnd, SW_SHOW);
                let before = self.generation;
                self.render(self.active)?;
                if self.generation != before
                    && IsWindowVisible(hwnd).as_bool()
                    && !IsIconic(hwnd).as_bool()
                {
                    self.presented = Some(!full);
                }
                let _ = SetForegroundWindow(hwnd);
                if full {
                    self.mark_icc();
                }
            }
        }
        Ok(())
    }
    unsafe fn disconnected(&mut self) {
        self.state.details.baseline = None;
        self.state.details.tune_unknown = true;
        self.discard_color();
        uia::hide(self.active_hwnd());
        self.cancel_pick();
        self.cancel_input();
        self.clear_trial();
        self.drain_sampler();
        let pending = self.host.session.disconnect().unknown;
        self.host.unknown = self.host.unknown.or(pending);
        self.exit = Some("disconnected");
    }
    async unsafe fn retire(&mut self) -> Result<bool> {
        self.cancel_icc_read();
        uia::hide(self.active_hwnd());
        self.drain_sampler();
        if *self.host.session.phase() == Phase::Disconnected {
            return Ok(true);
        }
        self.end_drag().await;
        self.cancel_drag();
        self.end_edit(EditEnd::Cancel, false).await;
        self.clear_trial();
        let had_draft = self.state.draft.is_some() || self.state.details.mini_edit.is_some();
        match self.finish_view().await {
            Ok(Some(target)) => {
                self.project_current();
                // Wake may switch windows immediately. Refresh the outgoing frame first.
                if had_draft && target != Target::Full && self.active == 1 {
                    self.render(self.active)?;
                }
                self.wake(target).await?;
                if self.motion.is_none() {
                    self.render(self.active)?;
                }
                return Ok(false);
            }
            Ok(None) => {
                if self.exit == Some("simulated_disconnect") {
                    // End the authenticated pipe cleanly before exercising local
                    // disconnect cleanup. Never tear down an external process.
                    self.disconnected();
                    self.exit = Some("simulated_disconnect");
                }
            }
            Err(_) => self.disconnected(),
        }
        Ok(true)
    }
    #[cfg(feature = "candidate")]
    async unsafe fn confirm_frame(&mut self) -> Result<()> {
        let seq = self.host.session.sequence();
        if self.confirmed_frame != Some(seq)
            && self.presented == Some(self.active == 0)
            && *self.host.session.phase() == Phase::Active
            && self.motion.is_none()
            && self.exit.is_none()
            && IsWindowVisible(self.active_hwnd()).as_bool()
            && !IsIconic(self.active_hwnd()).as_bool()
        {
            link::presented(&mut self.host, seq)
                .await
                .map_err(|e| Error::new(E_FAIL, e))?;
            self.confirmed_frame = Some(seq);
        }
        Ok(())
    }
    // Publish only a completed reveal, outside the frame callback and USER32 borrows.
    async unsafe fn remember_panel(&mut self) -> Result<()> {
        #[cfg(feature = "candidate")]
        self.confirm_frame().await?;
        let Some(mini) = self.presented.take() else {
            return Ok(());
        };
        if self.host.session.snapshot().options.last_mini == mini
            || *self.host.session.phase() != Phase::Active
        {
            return Ok(());
        }
        let key = openme_protocol::Preference::PresentedMini(mini);
        let saved = submit(&mut self.host, &mut self.state, Command::Preference(key)).await;
        if !saved && self.exit.is_none() {
            self.render(self.active)?;
            let _ = SetTimer(self.active_hwnd(), shell::NOTICE, 1800, None);
        }
        Ok(())
    }
    async unsafe fn start(&mut self) -> Result<()> {
        if self.state.candidate && self.host.session.snapshot().startup_clock_warning {
            self.state.notice = Some("检测到非零显卡偏移，请在自定义调校中核对");
        }
        self.reveal(self.active)
            .inspect_err(|_| eprintln!("Panel first render failed"))?;
        if DwmFlush().is_ok() {
            self.probe.flush = Some(now());
        }
        #[cfg(feature = "candidate")]
        self.confirm_frame().await?;
        self.drain().await?;
        if self.active == 1 && self.state.candidate {
            if !self.wake_updates().await {
                return Ok(());
            }
            if self.state.page.tracks_update() {
                self.render(1)?;
            }
            self.sync_update_timer();
        }
        self.probe.interactive = now();
        if self.probe.exit_ready {
            self.exit = Some("ready");
        }
        if self.exit.is_none() {
            self.advance_auto()?;
        }
        Ok(())
    }
}
// Only Channel::next can suspend. Its auto-reset event is the executor's
// wake source. While a continuation owns App, native callbacks enqueue shell
// events; they cannot borrow the suspended task or start another transaction.
fn drive<T>(handle: Option<HANDLE>, future: impl std::future::Future<Output = T>) -> Result<T> {
    use std::task::{Context, Poll, Waker};
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    let mut quit = None;
    let mut drain = None;
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            unsafe {
                if let Some(hwnd) = drain {
                    let _ = PostMessageW(hwnd, shell::DRAIN, WPARAM(0), LPARAM(0));
                }
                if let Some(code) = quit {
                    PostQuitMessage(code);
                }
            }
            return Ok(value);
        }
        let signal = handle.ok_or_else(|| Error::new(E_FAIL, "in-memory task suspended"))?;
        unsafe {
            let status = MsgWaitForMultipleObjectsEx(
                Some(&[signal]),
                u32::MAX,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
            if status == WAIT_FAILED {
                return Err(Error::from_win32());
            }
            if status == WAIT_OBJECT_0 {
                continue;
            }
            let mut msg = MSG::default();
            for _ in 0..32 {
                if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    break;
                }
                match msg.message {
                    WM_QUIT => quit = Some(msg.wParam.0 as i32),
                    shell::DRAIN => drain = Some(msg.hwnd),
                    _ => {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
        }
    }
}
// Do not hold a RefCell borrow across DispatchMessage. Return App even on error.
macro_rules! task {
    ($a:ident,$work:expr) => {{
        let mut $a = APP.take().unwrap();
        let handle = link::handle(&mut $a.host);
        let result = drive(handle, $work);
        APP.set(Some($a));
        result?
    }};
}
unsafe fn pump() -> Result<()> {
    let mut msg = MSG::default();
    uia::install_source(accessibility::snapshot);
    task!(a, a.start())?;
    'pump: loop {
        let busy = || APP.with(|c| link::busy(&mut c.borrow_mut().as_mut().unwrap().host));
        if !busy() && APP.with(|c| c.borrow().as_ref().unwrap().presented.is_some()) {
            task!(a, a.remember_panel())?;
        }
        if APP.with(|cell| {
            let guard = cell.borrow();
            let app = guard.as_ref().unwrap();
            app.exit.is_none()
                && !app
                    .state
                    .details
                    .data_dialog
                    .as_ref()
                    .is_some_and(|d| d.exit)
        }) {
            if APP.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .is_some_and(|a| a.tuning_read_pending && a.motion.is_none())
            }) {
                task!(a, a.read_presented_tuning(false))?;
            }
            if !busy() {
                let mut app = APP.take().unwrap();
                let result = app.start_reads();
                APP.set(Some(app));
                result?;
            }
            if !busy() {
                task!(a, a.reconcile_sampling())?;
            }
        }
        let (exit, moving, transitioning, presents) = APP.with(|cell| {
            let app = cell.borrow();
            let a = app.as_ref().unwrap();
            (
                a.exit.is_some(),
                a.moving(),
                a.motion.is_some(),
                a.gfx.presents,
            )
        });
        if exit {
            if task!(a, a.retire())? {
                break;
            }
            continue;
        }
        // Never hold a RefCell borrow across USER32 waits. Keep the pending
        // worker notification live across dispatch and asynchronous requests.
        let remote = loop {
            let (prior_brightness, event) = APP.with(|c| {
                let mut app = c.borrow_mut();
                let a = app.as_mut().unwrap();
                let host = &mut a.host;
                (
                    host.session.snapshot().brightness,
                    link::poll(host, a.state.page, a.navigation),
                )
            });
            match event {
                Ok(link::Poll::Progress) => continue,
                #[cfg(not(feature = "candidate"))]
                Ok(link::Poll::RestartPlugins) => {
                    APP.with(|cell| {
                        let mut guard = cell.borrow_mut();
                        let a = guard.as_mut().unwrap();
                        a.plugin_rows.clear();
                        a.reads.push_front(link::Read::Plugins(0));
                    });
                    continue 'pump;
                }
                Ok(link::Poll::Loaded(read, data)) => {
                    let mut app = APP.take().unwrap();
                    let result = app.loaded(read, data);
                    APP.set(Some(app));
                    result?;
                    continue 'pump;
                }
                #[cfg(not(feature = "candidate"))]
                Ok(link::Poll::Memory) => break false,
                // poll already checked the worker FIFO. During a crossfade
                // PeekMessage below drains input and DwmFlush paces the frame.
                // Even a zero-time USER32 wait may process synchronous work.
                Ok(link::Poll::Wait(_)) if transitioning => break true,
                Ok(link::Poll::Wait(handle)) => {
                    // Wake on the single sampler result alongside the pipe.
                    #[cfg(feature = "candidate")]
                    let sample = if busy() {
                        None
                    } else {
                        APP.with(|cell| cell.borrow().as_ref().unwrap().sampler.sample_handle())
                    };
                    #[cfg(not(feature = "candidate"))]
                    let sample: Option<HANDLE> = None;
                    let handles = [handle, sample.unwrap_or_default()];
                    let status = MsgWaitForMultipleObjectsEx(
                        Some(&handles[..1 + usize::from(sample.is_some())]),
                        if moving { 0 } else { u32::MAX },
                        QS_ALLINPUT,
                        MWMO_INPUTAVAILABLE,
                    );
                    if status == WAIT_FAILED {
                        return Err(Error::from_win32());
                    }
                    if sample.is_some() && status.0 == WAIT_OBJECT_0.0 + 1 {
                        continue 'pump;
                    }
                    if status != WAIT_OBJECT_0 {
                        break true;
                    }
                }
                Ok(link::Poll::Desktop(event)) => {
                    task!(a, a.desktop(event))?;
                    continue 'pump;
                }
                Ok(link::Poll::Wake(target)) => {
                    task!(a, a.wake(target))?;
                    continue 'pump;
                }
                Ok(link::Poll::Snapshot(topology_changed)) => {
                    APP.with(|c| {
                        let mut app = c.borrow_mut();
                        let a = app.as_mut().unwrap();
                        let snap = a.host.session.snapshot();
                        let cancel_preview =
                            a.state.candidate && snap.brightness != prior_brightness;
                        let topology = topology_changed
                            || snap.switching != a.state.switching
                            || snap.fans != a.state.details.fans
                            || snap.prefs.running_gpu != a.state.details.prefs.running_gpu
                            || (snap.profile == 2) != a.state.integrated;
                        let changed = topology
                            || snap.display != a.state.panel_id
                            || snap.mini != a.state.mini
                            || snap.lighting() != a.state.lighting;
                        if cancel_preview && !changed {
                            a.cancel_input();
                            a.release_capture();
                        }
                        if topology {
                            a.navigation = a.navigation.wrapping_add(1);
                            // A pending return still owns the old page's draft.
                            a.reads.retain(|r| *r == link::Read::Release);
                            #[cfg(not(feature = "candidate"))]
                            a.plugin_rows.clear();
                            a.tuning_read_pending = false;
                            a.silence();
                            a.cancel_inaccessible_tuning();
                        }
                        if changed {
                            a.cancel_input();
                            a.release_capture();
                            a.state.menu = None;
                            a.state.hover = None;
                        }
                        a.project_current();
                        if changed && a.active == 0 {
                            shell::fit_mini(a.active_hwnd(), &a.state, a.mini_temporary)?;
                        }
                        a.render(a.active)
                    })?;
                    continue 'pump;
                }
                Err(_) => {
                    APP.with(|c| c.borrow_mut().as_mut().unwrap().disconnected());
                    break 'pump;
                }
            }
        };
        for n in 0..32 {
            if remote || moving || n > 0 {
                if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    break;
                }
            } else {
                match GetMessageW(&mut msg, None, 0, 0).0 {
                    -1 => return Err(Error::from_win32()),
                    0 => msg.message = WM_QUIT,
                    _ => (),
                }
            }
            if msg.message == WM_QUIT {
                APP.with(|c| c.borrow_mut().as_mut().unwrap().exit = Some("quit"));
                continue 'pump;
            }
            // No App borrow across USER32 dispatch: sizing runs inside its own modal loop.
            if msg.message == WM_APP + 21
                && APP.with(|c| c.borrow().as_ref().unwrap().probe.cycles > 0)
            {
                task!(a, a.invoke(Action::Toggle(7)))?;
            } else if msg.message == WM_APP + 20 {
                APP.with(|cell| cell.borrow_mut().as_mut().unwrap().advance_auto())?;
            } else {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            task!(a, a.drain())?;
            let (done, drain_more) = APP.with(|cell| {
                let app = cell.borrow();
                let a = app.as_ref().unwrap();
                (a.exit.is_some(), a.moving())
            });
            if done {
                continue 'pump;
            }
            if !drain_more {
                break;
            }
        }
        let wait_for_compositor = APP.with(|cell| -> Result<bool> {
            let mut app = cell.borrow_mut();
            let a = app.as_deref_mut().unwrap();
            if a.motion.is_some() {
                a.tick()?;
            } else if a.moving() {
                if let Some(d) = &mut a.state.details.mini_edit {
                    d.tick_drag(
                        &a.layouts[1],
                        now(),
                        a.probe.hz,
                        a.animations && !a.state.details.options.panel.motion_off(),
                    );
                }
                a.gfx.interactive = a.state.board.pointer_pending();
                if let Some(order) = &mut a.state.draft {
                    a.state
                        .board
                        .tick(&a.layouts[1], order, now(), a.probe.hz, a.animations);
                }
                a.render(1)?;
                a.gfx.interactive = false;
            }
            // Pace only non-presenting
            // window motion and software frames, including pointer-only updates.
            Ok(a.gfx.presents == presents
                && a.exit.is_none()
                && (a.moving() || (!a.gfx.is_gpu() && a.state.board.drag.is_some())))
        })?;
        if wait_for_compositor && DwmFlush().is_err() {
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
    }
    task!(a, async {
        a.end_drag().await;
        a.cancel_drag();
        a.end_edit(EditEnd::Cancel, false).await;
        a.drain_sampler();
        if *a.host.session.phase() == Phase::Active && !matches!(a.finish_view().await, Ok(None)) {
            a.disconnected();
        }
        Ok::<(), Error>(())
    })?;
    APP.with(|cell| {
        let mut app = cell.borrow_mut();
        let a = app.as_mut().unwrap();
        a.probe.unknown = a.host.unknown.map(|id| id.0);
        a.probe
            .save(
                &a.gfx,
                &a.state,
                a.mica[a.active],
                a.exit.unwrap_or("quit"),
                &a.host.session,
            )
            .map_err(|e| Error::new(E_FAIL, e.to_string()))
    })
}
#[cfg(feature = "candidate")]
mod admission;
#[cfg(feature = "candidate")]
#[path = "../../../hardware/host/src/pairing.rs"]
mod pairing;
#[cfg(feature = "candidate")]
fn main() {
    let Ok(_pins) = admission::admit() else {
        std::process::exit(1)
    };
    application()
}
#[cfg(not(feature = "candidate"))]
fn main() {
    application()
}
fn application() {
    let main = now();
    let probe = match Probe::parse(main) {
        Ok(p) => p,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2)
        }
    };
    let interactive = probe.manual();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let result = CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .and_then(|_| {
                let result = App::new(probe).and_then(|app| {
                    APP.set(Some(Box::new(app)));
                    let result = pump();
                    if let Some(mut app) = APP.take() {
                        // Also release capture if the pump aborted before normal shutdown.
                        app.cancel_input();
                        app.cancel_drag();
                        app.release_capture();
                    }
                    result
                });
                CoUninitialize();
                result
            });
        if let Err(e) = result {
            #[cfg(feature = "candidate")]
            eprintln!("Panel initialization or event loop failed");
            if interactive && !cfg!(feature = "candidate") {
                MessageBoxW(
                    None,
                    &HSTRING::from(e.to_string()),
                    w!("Open-Me"),
                    MB_ICONERROR,
                );
            }
            std::process::exit(1);
        }
    }
}

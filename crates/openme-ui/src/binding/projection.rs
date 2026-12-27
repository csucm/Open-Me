#[cfg(test)]
use super::{choice, command, menu};
use openme_protocol::Snapshot;
#[cfg(all(test, feature = "candidate"))]
use openme_protocol::PANEL;
use openme_ui_core::view::{Action, State};

/// Only this projection writes confirmed business values to the view.
pub fn project(s: &mut State, v: &Snapshot) {
    if s.panel_id != v.display
        || s.hz != v.refresh
        || s.rates != v.rates
        || s.details.hardware != v.hardware
    {
        if s.menu
            .as_ref()
            .is_some_and(|m| m.owner == Action::ChangeRate)
        {
            s.menu = None;
            s.hover = None;
        }
    }
    s.details.icc_status = v.icc_status;
    s.details.active_theme = v.active_theme.clone();
    s.panel_id.clone_from(&v.display);
    s.panel_label = panel_label(&v.display);
    if s.mini != v.mini {
        s.mini.clone_from(&v.mini);
    }
    if s.details.plugins != v.plugins {
        s.details.catalogue.clear();
        if s.draft.is_some() {
            s.draft = None;
            s.board = Default::default();
            s.menu = None;
            s.hover = None;
        }
        s.details.plugins = v.plugins;
    }
    s.details.options = v.options;
    s.startup_access = v.startup_access;
    s.details.maintenance = v.maintenance;
    let fallback = v.switching.epoch > s.switching.epoch
        && v.switching.status == openme_protocol::GpuStatus::Balanced
        && v.mode == 1
        && s.mode == 3
        && s.selection.needs_discrete();
    if fallback {
        s.open_prompt(openme_protocol::CustomPrompt::Balanced);
    }
    #[cfg(feature = "candidate")]
    {
        s.candidate = true;
        // Only the Core can publish observed targets, including on a new UI lease.
        s.custom_targets.clone_from(&v.custom_targets);
    }
    #[cfg(not(feature = "candidate"))]
    {
        s.custom_targets.tgp = if v.tuning_access().discrete {
            crate::sampling::models::power(v.profile)
                .gpu
                .map(|(_, _, max)| max)
        } else {
            None
        };
    }
    if s.candidate
        && (v.mode_pending != s.mode_pending
            || (v.mode != s.mode && v.mode != 3)
            || v.toggles[6] != s.toggles[6]
            || v.switching != s.switching
            || v.prefs.running_gpu != s.details.prefs.running_gpu
            || v.fans != s.details.fans
            || (v.profile == 2) != s.integrated)
    {
        s.details.baseline = None;
        s.details.tune_unknown = true;
        s.fan_curve_skipped = false;
    }
    if v.mode != 3
        || v.custom.applied.is_none()
        || v.switching != s.switching
        || v.prefs.tuning != s.details.prefs.tuning
    {
        s.tuning_confirmed = false;
    }
    if s.candidate
        && s.mode == 3
        && v.mode == 3
        && s.selection.applied.is_none()
        && v.custom.applied.as_ref() == Some(v.book.current())
        && v.prefs.tuning.offsets() == v.book.saved.offsets()
        && v.prefs.tuning == s.details.prefs.tuning
        && v.switching == s.switching
        && v.prefs.tuning.offsets().is_some()
    {
        s.tuning_confirmed = true;
    }
    s.selection.clone_from(&v.custom);
    if v.switching != s.switching || v.prefs.running_gpu != s.details.prefs.running_gpu {
        s.igpu_confirm = None;
        s.readings.clear_gpu();
        s.switching = v.switching;
    }
    s.details.book.clone_from(&v.book);
    if s.menu
        .as_ref()
        .is_some_and(|m| m.owner == Action::PowerPlans)
        && (s.details.power.plans != v.power.plans
            || s.details.power.active_plan != v.power.active_plan)
    {
        s.menu = None;
        s.hover = None;
    }
    s.details.power.clone_from(&v.power);
    s.mrid = v.panel_route == Some(openme_protocol::PanelRoute::Mrid6);
    s.panel_mux = v.panel_mux;
    s.family_presets = v.family_presets;
    s.panel_wmi = v.panel_route.is_some_and(|r| r.wmi());
    s.panel_rpm = v.panel_route.is_some_and(|r| r.rpm());
    // Two declared RPM fields do not grant physical fan-curve controls.
    s.details.fans = v.fans;
    s.details.prefs = v.prefs;
    s.details.color_status = v.color_status;
    s.lighting = v.lighting();
    s.sync_zone();
    s.integrated = v.profile == 2;
    s.custom = !s.integrated && !v.declarative;
    s.gpu = v.gpu;
    s.mode = v.mode;
    s.declarative = v.declarative;
    s.details.hardware = v.hardware;
    if v.released() {
        s.details.baseline = None;
        s.details.tune_unknown = v.book.turbo.is_none();
        s.tuning_confirmed = false;
    }
    s.mode_pending = v.mode_pending;
    s.value = v.brightness;
    s.light = v.light;
    s.rainbow = v.rainbow;
    s.rgb = v.color;
    if let (Some(rgb), Some(picker)) = (s.picker_rgb(), &mut s.details.picker) {
        if !s.candidate || picker.preview().is_none() {
            picker.sync(rgb);
        }
    }
    project_charge(s, v.charge);
    s.limit = v
        .percent
        .and_then(|p| [60, 80, 100].iter().position(|v| *v == p));
    s.hz = v.refresh;
    s.rates.clone_from(&v.rates);
    s.low = v.low;
    s.toggle_caps = v.toggle_caps;
    s.toggles = v.toggles;
    s.name.clone_from(&v.name);
    s.named_mode = v.named_mode;
    s.tiles.clone_from(&v.tiles);
}

fn project_charge(s: &mut State, state: openme_protocol::ChargeState) {
    use openme_protocol::{ChargePhase::*, Signal};
    s.charge_reason = state.reason();
    s.charge_status = s.charge_reason.unwrap_or_else(|| match state.phase {
        RolledBack => "门控已回退",
        Failed => "未确认",
        Observing => "观测中",
        _ if state.reached == Signal::On => "已到限",
        _ if state.gate_active == Signal::On => "门控已启用",
        _ if !s.candidate => "模拟",
        _ => "未确认",
    });
    if !s.can_charge()
        && s.menu
            .as_ref()
            .is_some_and(|m| m.owner == Action::ChangeLimit)
    {
        s.menu = None
    }
}

fn panel_label(id: &str) -> String {
    let Some((code, w, h)) = openme_protocol::panel_info(id) else {
        return "内置屏".into();
    };
    let ratio = [(16, 10), (16, 9), (3, 2), (4, 3), (21, 9), (5, 4), (1, 1)]
        .into_iter()
        .find(|&(x, y)| u32::from(w) * y == u32::from(h) * x)
        .map_or_else(|| format!("{w}×{h}"), |(x, y)| format!("{x}:{y}"));
    if code == "-" {
        ratio
    } else {
        format!("{} · {ratio}", &code[..3])
    }
}

#[test]
fn q69_mini_closes_stale_limit_choices() {
    use openme_protocol::{ChargeRoute::*, ChargeState, PluginSlot};
    for route in [
        Pending,
        LegacyBlocked,
        ExternalPlugin(PluginSlot::Nuc),
        Unsupported,
    ] {
        let mut s = State::default();
        s.candidate = true;
        project_charge(&mut s, ChargeState::for_route(Confirmed));
        s.menu = menu(Action::ChangeLimit, &s);
        assert!(s.menu.is_some());
        project_charge(&mut s, ChargeState::for_route(route));
        assert!(s.menu.is_none() && menu(Action::ChangeLimit, &s).is_none());
        for i in 0..3 {
            assert!(
                command(&s, Action::Limit(i)).is_none()
                    && choice(Action::ChangeLimit, i, &s).is_none()
            );
        }
    }
}

#[cfg(all(test, feature = "candidate"))]
#[test]
fn compact_panel_identity() {
    assert_eq!(panel_label("lcd:1:BOE0A1F:2560:1600"), "BOE · 16:10");
    assert_eq!(panel_label("lcd:2:-:1920:1080"), "16:9");
    assert_eq!(panel_label("lcd:2:CSO1604:1366:768"), "CSO · 1366×768");
    assert_eq!(panel_label(PANEL), "内置屏");
}

#[test]
fn q74d_menu_commits_hz_and_current_dismisses() {
    let mut s = State {
        hz: 144,
        rates: vec![60, 120, 144, 240],
        ..Default::default()
    };
    let owner = Action::ChangeRate;
    let fly = menu(owner, &s).unwrap();
    assert_eq!(fly.selected, Some(2));
    assert_eq!(fly.rows[1].0, "120 Hz");
    assert!(choice(owner, 2, &s).is_none() && choice(owner, 4, &s).is_none());
    assert!(matches!(
        choice(owner, 3, &s),
        Some(openme_protocol::Command::BeginRefresh {
            expected_hz: 144,
            target_hz: 240,
            ..
        })
    ));
    for list in [vec![144], vec![60, 120], vec![]] {
        s.rates = list;
        assert!(menu(owner, &s).is_none() && choice(owner, 0, &s).is_none());
        assert!(command(&s, Action::LowRefresh).is_none());
        s.low = true;
        assert_eq!(
            command(&s, Action::LowRefresh),
            Some(openme_protocol::Command::LowRefresh(false))
        );
        s.low = false;
    }
}

#[test]
fn q74d_stale_rate_menu_closes_on_projection() {
    let lease = openme_protocol::OperationLease {
        generation: openme_protocol::SessionGeneration(1),
        serial: 2,
    };
    let h = openme_core_domain::SimHost::isolated(0, lease).unwrap();
    for k in 0..4 {
        let mut v = h.current().clone();
        let mut s = State::default();
        project(&mut s, &v);
        s.menu = menu(Action::ChangeRate, &s);
        assert!(s.menu.is_some());
        match k {
            0 => v.refresh = 60,
            1 => v.rates.push(240),
            2 => v.display = "lcd:2:-:1920:1080".into(),
            _ => v.hardware = openme_protocol::HardwareControl::Released,
        }
        project(&mut s, &v);
        assert!(s.menu.is_none());
    }
}

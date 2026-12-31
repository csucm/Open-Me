#[cfg(test)]
use super::{choice, command, menu};
use openme_protocol::Snapshot;
#[cfg(all(test, feature = "candidate"))]
use openme_protocol::PANEL;
use openme_ui_core::view::{Action, ChargeStatus, State};

/// Only this projection writes confirmed business values to the view.
pub fn project(s: &mut State, v: &Snapshot) {
    if s.menu
        .as_ref()
        .is_some_and(|m| m.owner == Action::TurboMenu)
        && (s.mode_revision != v.revision.0
            || s.turbo_submode != v.turbo_submode
            || s.mode != v.mode
            || s.details.hardware != v.hardware
            || s.details.power != v.power)
    {
        s.menu = None;
        s.hover = None;
        s.turbo_pressed = None;
        if s.notice == Some("选择后将切入狂暴") {
            s.notice = None;
        }
    }
    s.mode_revision = v.revision.0;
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
        && (v.native_modes != s.native_modes
            || v.custom_slot != s.custom_slot
            || v.mode_pending != s.mode_pending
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
    if v.mode != s.mode || v.mode_pending != s.mode_pending || v.hardware != s.details.hardware {
        s.readings.factory = Default::default();
    }
    if v.switching != s.switching || v.prefs.running_gpu != s.details.prefs.running_gpu {
        s.igpu_confirm = None;
        if v.switching.epoch != s.switching.epoch
            || v.switching.status != s.switching.status
            || v.prefs.running_gpu != s.details.prefs.running_gpu
            || v.hardware != s.details.hardware
        {
            s.readings.clear_gpu();
        }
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
    s.t140 = v.panel_route == Some(openme_protocol::PanelRoute::T140);
    s.mrid = v.panel_route == Some(openme_protocol::PanelRoute::Mrid6);
    s.panel_mux = v.panel_mux;
    s.native_modes = v.native_modes;
    s.custom_slot = v.custom_slot;
    s.panel_wmi = v.panel_route.is_some_and(|r| r.wmi());
    let reads = v.panel_read;
    s.panel_rpm = v.panel_route.is_some_and(|r| r.rpm()) || reads.sensors();
    s.shared_gpu = reads.integrated();
    s.panel_note.clear();
    if reads.sensors() && !v.released() {
        let mut items = Vec::new();
        if let Some(n) = reads
            .mode
            .and_then(|n| ["静音", "均衡", "狂暴"].get(n as usize))
        {
            items.push(n.to_string());
        }
        if let Some(n) = reads.white {
            items.push(format!("背光 {n}"));
        }
        if let Some(on) = reads.fn_lock {
            items.push(if on { "Fn 锁定" } else { "Fn 未锁定" }.into());
        }
        if let Some(on) = reads.mux {
            items.push(if on { "目标独显" } else { "目标混合" }.into());
        }
        s.panel_note = if items.is_empty() {
            "厂商通道只读 · 暂无已确认状态".into()
        } else {
            format!("只读快照 · {}", items.join(" · "))
        };
    }
    // Two declared RPM fields do not grant physical fan-curve controls.
    s.details.fans = v.fans;
    s.details.prefs = v.prefs;
    s.details.color_status = v.color_status;
    s.lighting = v.lighting();
    s.sync_zone();
    s.integrated = v.profile == 2;
    s.custom = !s.integrated
        && !v.declarative
        && (v.mode == 3 || !(v.turbo_submode.variant_changed || v.turbo_submode.pending));
    s.linked_fans_only = v.linked_fans_only;
    s.gpu = v.gpu;
    s.mode = v.mode;
    s.turbo_submode = v.turbo_submode;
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
    s.limit = v
        .percent
        .and_then(|p| [60, 80, 100].iter().position(|v| *v == p));
    project_charge(s, v.charge);
    s.hz = v.refresh;
    s.rates.clone_from(&v.rates);
    s.low = v.low;
    s.toggle_caps = v.toggle_caps;
    s.camera_note = match v.windows_camera {
        openme_protocol::CameraProbe::NoCamera => Some("未检测到相机"),
        openme_protocol::CameraProbe::VirtualOnly => Some("仅检测到虚拟相机"),
        openme_protocol::CameraProbe::Ambiguous => Some("检测到多台相机"),
        openme_protocol::CameraProbe::ExternalOrUnproven => Some("无法确认内置相机"),
        openme_protocol::CameraProbe::UnsupportedState => Some("设备不支持启停"),
        openme_protocol::CameraProbe::ProbeFailed => Some("相机状态读取失败"),
        _ => None,
    };
    s.toggles = v.toggles;
    s.name.clone_from(&v.name);
    s.named_mode = v.named_mode;
    s.tiles.clone_from(&v.tiles);
}

fn project_charge(s: &mut State, state: openme_protocol::ChargeState) {
    use openme_protocol::{ChargePhase::*, Signal};
    s.charge_reason = state.reason();
    let status = match (s.candidate, s.charge_reason, s.limit) {
        (false, _, _) => ChargeStatus::Message("仅演示"),
        (_, Some(reason), _) => ChargeStatus::Message(reason),
        _ if !s.can_charge() => ChargeStatus::Message("仅可查看"),
        _ if matches!(state.phase, Failed | RolledBack) => {
            ChargeStatus::Message("原生限充受限，未确认生效")
        }
        (_, _, None) if state.phase == NoLimit => ChargeStatus::NoLimit,
        (_, _, None) => ChargeStatus::Unknown,
        (_, _, Some(i)) => ChargeStatus::Set {
            percent: [60, 80, 100][i],
            confirmed: i != 2
                && (state.phase == Observed
                    || (state.phase == Unknown
                        && (state.reached == Signal::On || state.gate_active == Signal::On))),
        },
    };
    if !matches!((s.charge_status, status),
        (ChargeStatus::Set { percent: a, .. }, ChargeStatus::Set { percent: b, .. }) if a == b)
    {
        s.readings.charge_trend = Default::default();
    }
    s.charge_status = status;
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
fn charge_retry_keeps_both_controls_and_reports_only_observed_facts() {
    use openme_protocol::{ChargePhase::*, ChargeRoute, ChargeState, Command};
    let mut s = State::default();
    s.candidate = true;
    s.limit = None;
    project_charge(&mut s, ChargeState::for_route(ChargeRoute::Confirmed));
    assert_eq!(s.charge_status.text(&s.readings), "未能识别充电上限");
    assert!(s.can_charge() && s.limit.is_none());
    for (idx, n) in [(0, 60), (1, 80)] {
        s.limit = Some(idx);
        for phase in [Unknown, Observing, Failed, RolledBack] {
            project_charge(
                &mut s,
                ChargeState {
                    phase,
                    ..ChargeState::for_route(ChargeRoute::Confirmed)
                },
            );
            assert_eq!(
                s.charge_status.text(&s.readings),
                if matches!(phase, Failed | RolledBack) {
                    "充电上限：原生限充受限，未确认生效".to_owned()
                } else {
                    format!("充电上限 {n}%：已设置")
                }
            );
            assert!(matches!(command(&s,Action::Limit(idx)), Some(Command::Battery(v)) if v==n));
            assert!(
                matches!(choice(Action::ChangeLimit,idx,&s), Some(Command::Battery(v)) if v==n)
            );
        }
    }
}

#[test]
fn charge_status_uses_plain_effective_words() {
    use openme_protocol::{ChargePhase::*, ChargeRoute, ChargeState, Signal::*};
    let mut s = State {
        candidate: true,
        ..Default::default()
    };
    let base = ChargeState::for_route(ChargeRoute::Confirmed);
    for (limit, phase, gate_active, reached, expected) in [
        (Some(1), Observed, On, Off, "充电上限 80%：已生效"),
        (Some(0), Observed, Off, On, "充电上限 60%：已生效"),
        (
            Some(2),
            openme_protocol::ChargePhase::Unknown,
            On,
            Off,
            "充电上限 100%：已设置",
        ),
        (
            Some(2),
            openme_protocol::ChargePhase::Unknown,
            Off,
            On,
            "充电上限 100%：已设置",
        ),
        (
            None,
            NoLimit,
            Off,
            openme_protocol::Signal::Unknown,
            "不限充",
        ),
        (
            None,
            openme_protocol::ChargePhase::Unknown,
            On,
            openme_protocol::Signal::Unknown,
            "未能识别充电上限",
        ),
    ] {
        s.limit = limit;
        project_charge(
            &mut s,
            ChargeState {
                phase,
                gate_active,
                reached,
                ..base
            },
        );
        assert_eq!(s.charge_status.text(&s.readings), expected);
    }
    s.candidate = false;
    s.limit = Some(2);
    project_charge(&mut s, base);
    assert_eq!(s.charge_status.text(&s.readings), "充电上限：仅演示");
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

#[test]
fn r26_renamed_panel_shows_readings_without_switches() {
    use openme_protocol::{
        DisplayTopology, OperationLease, PanelRoute, SessionGeneration, VendorProtocol,
    };
    let mut v = openme_core_domain::SimHost::isolated(
        0,
        OperationLease {
            generation: SessionGeneration(1),
            serial: 2,
        },
    )
    .unwrap()
    .current()
    .clone();
    v.declarative = true;
    v.panel_route = Some(PanelRoute::External);
    v.panel_read.display = DisplayTopology::Integrated;
    v.panel_read.vendor = VendorProtocol::T140Read;
    v.panel_read.mode = Some(1);
    v.panel_read.white = Some(2);
    let mut s = State::default();
    project(&mut s, &v);
    assert!(s.shared_gpu && s.panel_rpm && !s.panel_wmi && !s.custom && !s.integrated);
    assert!(s.panel_note.contains("只读") && s.panel_note.contains("均衡"));
    v.panel_read = Default::default();
    project(&mut s, &v);
    assert!(!s.shared_gpu && !s.panel_rpm && s.panel_note.is_empty());
}

#[test]
fn camera_projection_explains_ambiguity_and_clears_it_on_reacquisition() {
    use openme_protocol::{CameraProbe, OperationLease, PanelRoute, SessionGeneration};
    let mut v = openme_core_domain::SimHost::isolated(
        2,
        OperationLease {
            generation: SessionGeneration(1),
            serial: 2,
        },
    )
    .unwrap()
    .current()
    .clone();
    v.declarative = true;
    v.panel_route = Some(PanelRoute::T140);
    v.windows_camera = CameraProbe::Ambiguous;
    v.toggle_caps[3] = false;
    v.toggles[3] = false;
    let mut s = State::default();
    project(&mut s, &v);
    assert!(s.t140 && s.panel_wmi);
    assert_eq!(s.camera_note, Some("检测到多台相机"));
    assert!(!s.toggle_caps[3]);
    v.windows_camera = CameraProbe::Available;
    v.toggle_caps[3] = true;
    project(&mut s, &v);
    assert!(s.camera_note.is_none() && s.toggle_caps[3] && !s.toggles[3]);
}

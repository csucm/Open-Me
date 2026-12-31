use super::*;
use openme_ui_core::view::{Action, TuneAction};

#[test]
fn mini_position_save_is_quiet_but_failures_are_visible() {
    let cmd = Command::Preference(openme_protocol::Preference::SaveMiniPosition(
        openme_protocol::MiniPosition {
            device: String::from(r"\\.\DISPLAY2").try_into().unwrap(),
            x: 5000,
            y: 2500,
        },
    ));
    for candidate in [false, true] {
        let quiet = quiet_save(candidate, &cmd);
        assert_eq!(
            save_notice(candidate, quiet, Outcome::ConfigurationSaved),
            None
        );
        assert_eq!(
            save_notice(candidate, quiet, Outcome::ConfigurationSaveFailed),
            Some("配置保存失败")
        );
    }
}

#[test]
fn ordinary_preferences_are_quiet_only_on_candidate_success() {
    use openme_protocol::Preference;
    use Outcome::*;
    for cmd in [
        command(&State::default(), Action::Theme).unwrap(),
        Command::Preference(Preference::AutoHide(false)),
    ] {
        assert_eq!(
            save_notice(true, quiet_save(true, &cmd), ConfigurationSaved),
            None
        );
        assert_eq!(
            save_notice(false, quiet_save(false, &cmd), ConfigurationSaved),
            Some("已保存模拟配置")
        );
        for candidate in [false, true] {
            assert_eq!(
                save_notice(
                    candidate,
                    quiet_save(candidate, &cmd),
                    ConfigurationSaveFailed
                ),
                Some("配置保存失败")
            );
        }
    }
    assert_eq!(
        save_notice(
            true,
            quiet_save(true, &Command::Brightness(60)),
            ConfigurationSaved
        ),
        Some("已保存配置")
    );
}

#[test]
fn policy_failure_keeps_warning_and_blocks_stale_toggles() {
    use openme_protocol::PolicyKey::*;
    let mut s = State::default();
    s.candidate = true;
    let p = &mut s.details.power.sleep[0];
    p.supported = true;
    p.enabled = None;
    assert!(matches!(
        command(&s, Action::Power(DisconnectNet)),
        Some(Command::Power(PowerCommand::SetPowerPolicy {
            enabled: true,
            ..
        }))
    ));
    for outcome in [Outcome::Unknown, Outcome::Rejected] {
        assert!(reread_policy(true, true, outcome));
        assert!(!reread_policy(false, true, outcome));
        assert!(!reread_policy(true, false, outcome));
        policy_failure(&mut s, outcome, false);
        assert!(s.notice.unwrap().contains("状态未确认"));
        assert!(command(&s, Action::Power(Master)).is_none());
        assert!(command(&s, Action::RefreshPlans).is_some());
        policy_failure(&mut s, outcome, true);
        assert!(s.notice.unwrap().contains(if outcome == Outcome::Rejected {
            "未执行"
        } else {
            "部分生效"
        }));
        assert!(command(&s, Action::Power(Master)).is_some());
    }
    assert!(!reread_policy(true, true, Outcome::Busy));
    assert!(!reread_policy(true, true, Outcome::Applied));
    for i in [0, 1, 3] {
        s.details.power.supply[i].supported = false;
        s.details.power.supply[i].enabled = None;
    }
    for k in [Usb, Recovery, Office] {
        assert!(command(&s, Action::Power(k)).is_none());
    }
}

#[test]
fn q68_native_supply_requires_confirmed_support() {
    use openme_protocol::PolicyKey;
    let mut s = State::default();
    s.candidate = true;
    for (i, key) in [PolicyKey::Usb, PolicyKey::Recovery]
        .into_iter()
        .enumerate()
    {
        for current in [true, false] {
            s.details.power.supply[i].supported = true;
            s.details.power.supply[i].enabled = Some(current);
            s.details.power_unconfirmed = true;
            assert!(command(&s, Action::Power(key)).is_none());
            s.details.power_unconfirmed = false;
            assert_eq!(
                command(&s, Action::Power(key)),
                Some(Command::Power(PowerCommand::SetPowerPolicy {
                    key,
                    enabled: !current,
                    expected: s.details.power.active_plan.clone(),
                }))
            );
        }
    }
}

#[test]
fn q52_office_command_uses_confirmed_policy_and_scheme() {
    use openme_protocol::PolicyKey::Office;
    let mut s = State::default();
    s.candidate = true;
    for active in [false, true] {
        s.details.power.supply[3].supported = true;
        s.details.power.supply[3].enabled = Some(active);
        assert_eq!(
            command(&s, Action::Power(Office)),
            Some(Command::Power(PowerCommand::SetPowerPolicy {
                key: Office,
                enabled: !active,
                expected: s.details.power.active_plan.clone(),
            }))
        );
    }
}

#[test]
fn confirmed_level_clears_only_stale_level_warning_and_keeps_step() {
    let mut notice = Some(LEVEL_UNKNOWN);
    apply_notice(&mut notice, None, false);
    assert_eq!(notice, Some(LEVEL_UNKNOWN));
    apply_notice(&mut notice, None, true);
    assert_eq!(notice, None);
    notice = Some("配置保存失败");
    apply_notice(&mut notice, None, true);
    assert_eq!(notice, Some("配置保存失败"));
    #[cfg(feature = "candidate")]
    {
        apply_notice(&mut notice, Some(openme_protocol::BRIGHTNESS_STEP), true);
        assert_eq!(notice, Some(openme_protocol::BRIGHTNESS_STEP));
    }
    apply_notice(&mut notice, Some(LEVEL_UNKNOWN), false);
    assert_eq!(notice, Some(LEVEL_UNKNOWN));
}

#[test]
fn unlock_requires_second_action_and_current_epoch() {
    use openme_ui_core::view::Page;
    let mut s = State::default();
    s.page = Page::Display;
    s.details.fans = openme_protocol::FanTopology::Dual;
    s.switching = openme_protocol::GpuSwitch::soft(false, true);
    assert!(unlock(&mut s, Action::IgpuConfirm).is_none());
    for stop in [Action::IgpuCancel, Action::ReadGpu] {
        assert!(unlock(&mut s, Action::IgpuOpen).is_none() && s.confirming_unlock());
        assert!(unlock(&mut s, stop).is_none() && !s.confirming_unlock());
    }
    unlock(&mut s, Action::IgpuOpen);
    s.page = Page::Overview;
    assert!(unlock(&mut s, Action::IgpuConfirm).is_none());
    s.page = Page::Display;
    unlock(&mut s, Action::IgpuOpen);
    s.switching.epoch += 1;
    assert!(unlock(&mut s, Action::IgpuConfirm).is_none());
    unlock(&mut s, Action::IgpuOpen);
    assert!(matches!(
        unlock(&mut s, Action::IgpuConfirm),
        Some(Command::SetIgpuUnlock(true))
    ));
    assert!(unlock(&mut s, Action::IgpuConfirm).is_none());
    s.switching = openme_protocol::GpuSwitch::soft(true, true);
    assert!(matches!(
        unlock(&mut s, Action::IgpuRelock),
        Some(Command::SetIgpuUnlock(false))
    ));
}

#[test]
fn add_menu_offers_only_missing_active_plugin_tiles() {
    use openme_protocol::{PluginEdit::*, PluginId::*};
    let mut s = State::default();
    s.draft = Some(s.tiles.clone());
    assert!(menu(Action::AddTile, &s).is_none());
    for op in [
        Grant(Notes, true),
        Enable(Iris, true),
        Enable(Mint, true),
        Grant(Mint, true),
    ] {
        s.details.plugins.edit(op, &mut s.tiles).unwrap()
    }
    let add = menu(Action::AddTile, &s).unwrap();
    assert_eq!(add.rows, [(Mint.name().to_owned(), None)]);
    s.draft = s.tiles.add(Mint.tile());
    assert!(menu(Action::AddTile, &s).is_none());
    s.draft = Some(s.tiles.clone());
    s.details
        .plugins
        .edit(Grant(Mint, false), &mut s.tiles)
        .unwrap();
    assert!(menu(Action::AddTile, &s).is_none());
}

#[test]
fn zone_input_targets_one_declared_slider_and_cannot_cross_tabs() {
    use openme_protocol::{LightingCapabilities, LightingSample, ZoneEdit, ZoneId::*};
    let mut s = State::default();
    s.lighting = LightingCapabilities::example(LightingSample::WhiteWithFrontLogo);
    s.details.zone = Some(Front);
    let a = Action::ZoneLevel(Front);
    let (old, range) = a.range(&s).unwrap();
    assert_eq!(old, 2);
    assert!(matches!(
        slider(&s, a, range.at(0.75)),
        Some(Command::Zone(Front, ZoneEdit::Level(3)))
    ));
    assert!(matches!(
        slider(&s, a, old - range.2),
        Some(Command::Zone(Front, ZoneEdit::Level(1)))
    ));
    assert!(slider(&s, a, old).is_none() && slider(&s, a, 5).is_none());
    assert!(matches!(
        command(&s, Action::ZonePower(Front)),
        Some(Command::Zone(Front, ZoneEdit::Power(false)))
    ));
    s.details.zone = Some(Logo);
    assert!(slider(&s, a, 3).is_none());
    assert!(command(&s, Action::ZonePower(Front)).is_none());
    assert!(s.picker_rgb().is_none());
}

#[test]
fn tuning_more_routes_file_commands_after_conditional_rows() {
    let mut s = State::default();
    s.page = openme_ui_core::view::Page::Tuning;
    for expected in [
        vec!["重命名", "恢复内置", "导入", "导出"],
        vec![
            "重命名",
            "恢复内置",
            "恢复默认预设",
            "导入",
            "导出",
            "重新读取",
        ],
    ] {
        let m = menu(Action::Tuning(TuneAction::More), &s).unwrap();
        assert_eq!(
            m.rows.iter().map(|row| &row.0[..]).collect::<Vec<_>>(),
            expected
        );
        let tools = s.details.tools(s.tuning_access(), s.candidate);
        for (label, command) in [("导入", TuneAction::Import), ("导出", TuneAction::Export)] {
            let i = m.rows.iter().position(|row| row.0 == label).unwrap();
            assert!(m.enabled(i));
            assert_eq!(tools[i].0, command);
        }
        s.details.book.remove_selected();
        s.details.tune_unknown = true;
    }
}
#[test]
fn candidate_read_is_always_in_more_even_with_confirmed_baseline() {
    let mut s = State::default();
    s.candidate = true;
    s.page = openme_ui_core::view::Page::Tuning;
    s.details.tune_unknown = false;
    let m = menu(Action::Tuning(TuneAction::More), &s).unwrap();
    let i = m.rows.iter().position(|row| row.0 == "重新读取").unwrap();
    assert!(m.enabled(i));
    assert_eq!(
        s.details.tools(s.tuning_access(), true)[i].0,
        TuneAction::Read
    );
}
#[test]
fn repeated_apply_is_blocked_and_unknown_state_keeps_read_in_more() {
    let mut s = State::default();
    s.page = openme_ui_core::view::Page::Tuning;
    s.mode = 3;
    s.selection.applied = Some(s.details.book.current().clone());
    s.details.tuning_draft = s.details.prefs.tuning;
    s.details.book.saved = s.details.prefs.tuning;
    assert!(command(&s, Action::Apply).is_none());
    s.mode = 1;
    assert!(command(&s, Action::Apply).is_some());
    s.mode = 3;
    s.details.tuning_draft.set_power(0, 30);
    assert!(command(&s, Action::Apply).is_some());
    s.details.tune_unknown = true;
    assert!(command(&s, Action::Apply).is_none());
    let m = menu(Action::Tuning(TuneAction::More), &s).unwrap();
    let i = m.rows.iter().position(|row| row.0 == "重新读取").unwrap();
    assert!(m.enabled(i));
    assert_eq!(
        s.details.tools(s.tuning_access(), s.candidate)[i].0,
        TuneAction::Read
    );
}

#[test]
fn sleeping_presets_skip_disabled_rows_for_pointer_keyboard_and_apply() {
    use openme_ui_core::view::{Layout, Page};
    let mut s = State::default();
    s.page = Page::Tuning;
    s.details.prefs.running_gpu = 0;
    let owner = Action::Tuning(TuneAction::Presets);
    let mut m = menu(owner, &s).unwrap();
    let l = Layout::new(true, 1180., 850., &s);
    assert_eq!(m.cursor, Some(2));
    for i in [0, 1, 3] {
        let r = m.row(&l, i);
        assert!(m.rows[i].0.ends_with("需开启独显"));
        assert!(!m.enabled(i) && m.at(&l, r.x + 3., r.y + 3.).is_none());
    }
    for delta in [-1, 1] {
        m.step(delta);
        assert_eq!(m.cursor, Some(2));
    }
    assert!(command(&s, Action::Apply).is_none());
    assert!(l.area(Action::Tuning(TuneAction::New)).w > 0.);
    s.details.book.active = "preset_quiet".into();
    s.details.tuning_draft = openme_protocol::Tuning::preset(2);
    let Some(Command::ApplyTuning(t)) = command(&s, Action::Apply) else {
        panic!()
    };
    assert_eq!(t.values[0], 70);
    assert_eq!(t.values[4..8], s.details.prefs.tuning.values[4..8]);
    assert!(!t.turbo);
    assert!(s.details.book.create("纯 CPU".into(), t));
    let mut m = menu(owner, &s).unwrap();
    assert_eq!(m.cursor, Some(4));
    m.step(1);
    assert_eq!(m.cursor, Some(2));
    m.step(-1);
    assert_eq!(m.cursor, Some(4));
    assert!(command(&s, Action::Apply).is_some());
    s.details.prefs.running_gpu = 1;
    assert!((0..5).all(|i| menu(owner, &s).unwrap().enabled(i)));
}

#[test]
fn title_theme_is_an_intent_and_reopened_panels_project_host_options() {
    use openme_protocol::{OperationLease, Preference, SessionGeneration, ThemeChoice};
    let lease = OperationLease {
        generation: SessionGeneration(1),
        serial: 2,
    };
    let h = openme_core_domain::SimHost::isolated(0, lease).unwrap();
    for (dark, target) in [(true, ThemeChoice::Light), (false, ThemeChoice::Dark)] {
        let mut state = State::default();
        state.dark = dark;
        let cmd = command(&state, Action::Theme).unwrap();
        assert!(matches!(cmd,Command::Preference(Preference::Theme(value)) if value==target));
        assert_eq!(state.dark, dark);
        let mut snapshot = cmd.apply(h.current()).unwrap();
        for key in [
            Preference::AutoHide(false),
            Preference::RememberMiniPosition(true),
            Preference::SaveMiniPosition(openme_protocol::MiniPosition {
                device: String::from(r"\\.\DISPLAY2").try_into().unwrap(),
                x: 1000,
                y: 500,
            }),
            Preference::Motion(3),
            Preference::Scope(1),
            Preference::LogLevel(2),
            Preference::Module(3),
        ] {
            snapshot = Command::Preference(key).apply(&snapshot).unwrap();
        }
        let mut reopened = State::default();
        project(&mut reopened, &snapshot);
        let panel = reopened.details.options.panel;
        assert_eq!(
            panel.theme.dark(|| panic!("explicit theme queried system")),
            !dark
        );
        assert!(panel.motion_off() && !panel.auto_hide);
        assert!(panel.remember_mini_position);
        assert_eq!(panel.mini_position.unwrap().x, 1000);
        assert_eq!((panel.scope, panel.log_level, panel.module), (1, 2, 3));
    }
}

#[cfg(all(test, feature = "candidate"))]
#[test]
fn startup_custom_readback_survives_reopen_without_selecting_or_applying() {
    use openme_protocol::{OperationLease, SessionGeneration};
    let lease = OperationLease {
        generation: SessionGeneration(1),
        serial: 2,
    };
    let host = openme_core_domain::SimHost::isolated(0, lease).unwrap();
    let mut v = host.current().clone();
    v.mode = 3;
    v.book.project_turbo(None, None);
    v.custom = Default::default();
    v.custom_targets.pl1 = Some(75);
    v.custom_targets.tgp = Some(140);
    v.custom_targets.matched_name = Some("均衡电竞".into());
    assert!(v.valid());
    let mut s = State::default();
    project(&mut s, &v);
    assert_eq!(s.custom_targets, v.custom_targets);
    assert_eq!(s.selection, Default::default());
    assert!(!s.tuning_confirmed && s.details.baseline.is_none());
    let balanced = Command::Mode(1).apply(&v).unwrap();
    project(&mut s, &balanced);
    assert_eq!(s.custom_targets, Default::default());
}

#[cfg(all(test, feature = "candidate"))]
#[test]
fn q50_resume_projects_only_confirmed_offsets_without_replacing_draft() {
    use openme_protocol::{OperationLease, SessionGeneration};
    let lease = OperationLease {
        generation: SessionGeneration(1),
        serial: 2,
    };
    let host = openme_core_domain::SimHost::isolated(0, lease).unwrap();
    let mut v = Command::ApplyTuning(host.current().book.saved)
        .apply(host.current())
        .unwrap();
    v.prefs.tuning.turbo = true;
    v.prefs.tuning.boost = false;
    v.prefs.tuning.values[6..8].copy_from_slice(&[1, 5]);
    v.book.saved = v.prefs.tuning;
    let mut s = State::default();
    s.candidate = true;
    project(&mut s, &v);
    s.tuning_confirmed = true;
    let mut sleep = v.clone();
    sleep.custom.applied = None;
    project(&mut s, &sleep);
    assert!(!s.tuning_confirmed);
    let draft = s.details.tuning_draft;
    project(&mut s, &v);
    assert!(s.tuning_confirmed);
    assert_eq!(s.details.tuning_draft, draft);
    sleep.mode_pending = true;
    project(&mut s, &sleep);
    assert!(!s.tuning_confirmed && s.mode_pending);
}

#[cfg(all(test, feature = "candidate"))]
#[test]
fn custom_tgp_tracks_only_confirmed_gpu_targets() {
    use openme_protocol::{
        CpuFans, CpuFansFacts, CpuThermal, GpuPower, OperationLease, SessionGeneration,
    };
    let lease = OperationLease {
        generation: SessionGeneration(1),
        serial: 2,
    };
    let host = openme_core_domain::SimHost::isolated(0, lease).unwrap();
    let mut turbo = Command::PrepareCustomTurbo.apply(host.current()).unwrap();
    let mut s = State::default();
    for (gpu_power, watts) in [
        (GpuPower::Super, Some(140)),
        (GpuPower::Dynamic(15), Some(130)),
        (GpuPower::Dynamic(25), Some(140)),
        (GpuPower::Base, Some(115)),
        (GpuPower::Keep, None),
    ] {
        let t = &mut turbo.book.saved;
        t.values[4] = 115;
        t.values[5] = if let GpuPower::Dynamic(w) = gpu_power {
            w.into()
        } else {
            25
        };
        t.turbo = gpu_power == GpuPower::Super;
        t.boost = matches!(gpu_power, GpuPower::Dynamic(_));
        let cmd = Command::ApplyCpuFans {
            active: turbo.book.active.clone(),
            baseline_id: 1,
            pl1: 45,
            pl2: 65,
            pl4: 100,
            thermal: CpuThermal::Keep,
            fans: CpuFans::KeepFactory,
            gpu_power,
            offsets: gpu_power.clock_target(t),
            ramp_smooth: true,
            ramp_ms: 300,
        };
        let mut facts = CpuFansFacts::requested(&cmd).unwrap();
        for (recovery, restored, words) in [
            (0, Some(false), "频偏恢复未确认"),
            (0, Some(true), "频偏已恢复"),
            (1, None, "强冷保护已确认"),
            (2, None, "强冷未确认"),
            (1, Some(true), "频偏已恢复"),
            (2, Some(true), "强冷未确认"),
        ] {
            let mut refused = facts.clone();
            refused.recovery = recovery;
            refused.prior_clocks_restored = restored;
            let notice = protection_notice(&refused).unwrap();
            assert!(notice.contains(words) && notice.contains("本方案未应用"));
        }
        facts.attempted = true;
        let mut custom = cmd.apply(&turbo).unwrap();
        project(&mut s, &custom);
        assert_eq!(s.custom_targets.tgp, watts);
        assert_eq!(s.custom_targets.pl1, Some(45));
        if gpu_power == GpuPower::Super {
            // A later CPU-only application can carry this exact GPU image.
            turbo.prefs.tuning = custom.prefs.tuning;
        }
        project_tuning_result(&mut s, true, Some(&facts));
        assert_eq!(s.custom_targets.tgp, watts, "{gpu_power:?}");
        custom.book.saved = Default::default();
        project(&mut s, &custom);
        assert_eq!(s.custom_targets.tgp, watts);
        let changed = Command::ReadGpu.apply(&custom).unwrap();
        project(&mut s, &changed);
        assert_eq!(s.custom_targets.tgp, None);
        project(&mut s, &custom);
        assert_eq!(s.custom_targets.tgp, watts);
        project_tuning_result(&mut s, true, Some(&facts));
        project_tuning_result(&mut s, false, Some(&facts));
        assert_eq!(s.custom_targets.tgp, None);
        project_tuning_result(&mut s, true, Some(&facts));
        project(&mut s, &turbo);
        assert_eq!(s.custom_targets.tgp, None);
    }
}

#[test]
fn confirmed_fallback_is_shown_once_and_retires_only_gpu_fields() {
    use openme_protocol::{CustomPrompt, OperationLease, SessionGeneration, Tuning};
    let lease = OperationLease {
        generation: SessionGeneration(1),
        serial: 2,
    };
    let h = openme_core_domain::SimHost::hot_switch(lease, false).unwrap();
    let active = Command::ApplyTuning(Tuning::default())
        .apply(h.current())
        .unwrap();
    let mut s = State::default();
    project(&mut s, &active);
    s.readings.temp = [Some(50), Some(70)];
    s.readings.rpm = [Some(1100), Some(1250)];
    s.readings.mhz = [Some(3600), Some(1200), Some(5000)];
    s.readings.factory.tgp = Some(100);
    let off = active.select_gpu(0).apply(&active).unwrap();
    project(&mut s, &off);
    assert_eq!(s.prompt, Some(CustomPrompt::Balanced));
    assert_eq!(s.mode, 1);
    assert_eq!(s.readings.temp, [Some(50), None]);
    assert_eq!(s.readings.rpm, [Some(1100), Some(1250)]);
    assert_eq!(s.readings.mhz, [Some(3600), None, None]);
    assert_eq!(s.readings.factory.tgp, None);
    assert_eq!(s.custom_targets.tgp, None);
    s.prompt = None;
    project(&mut s, &off);
    assert_eq!(s.prompt, None);
    project(&mut s, &off.select_gpu(1).apply(&off).unwrap());
    // Restoring a route is not a power reading. Only the isolated model
    // declares a fixed wattage without an authenticated sample.
    #[cfg(not(feature = "candidate"))]
    assert_eq!(s.custom_targets.tgp, Some(115));
    #[cfg(feature = "candidate")]
    assert_eq!(s.custom_targets.tgp, None);
    assert!(s.tuning_access().discrete);
}

#[test]
fn plan_choices_keep_ids_and_switches_require_caps() {
    let mut s = State::default();
    s.toggle_caps = [false; 9];
    for i in 0..9 {
        assert!(command(&s, Action::Toggle(i)).is_none())
    }
    let mut p = openme_protocol::PowerSnapshot::system(
        openme_protocol::Scheme::ALL.map(|v| v.plan()).into(),
        "balanced".into(),
        false,
    );
    assert!(p.valid(0));
    p.plans[1].name = p.plans[0].name.clone();
    s.details.power = p.clone();
    assert_eq!(menu(Action::PowerPlans, &s).unwrap().selected, Some(0));
    assert!(choice(Action::PowerPlans, 0, &s).is_none());
    assert!(
        matches!(choice(Action::PowerPlans,1,&s),Some(Command::Power(PowerCommand::SelectPowerPlan{scheme,expected}))if scheme=="performance"&&expected=="balanced")
    );
    for (busy, stale) in [(true, false), (false, true)] {
        s.repairing_plans = busy;
        s.details.power_unconfirmed = stale;
        assert!(menu(Action::PowerPlans, &s).is_none());
        assert!(choice(Action::PowerPlans, 1, &s).is_none());
    }
    s.repairing_plans = false;
    s.details.power_unconfirmed = false;
    s.details.power.plans.truncate(1);
    let only = menu(Action::PowerPlans, &s).unwrap();
    assert_eq!((only.rows.len(), only.selected), (1, Some(0)));
    assert!(choice(Action::PowerPlans, 0, &s).is_none());
    assert!(choice(Action::PowerPlans, 1, &s).is_none());
    s.details.power.plans.clear();
    assert!(menu(Action::PowerPlans, &s).is_none());
    p.plans[1].id = p.plans[0].id.clone();
    assert!(!p.valid(0));
    p.plans[1].id = "BAD/ID".into();
    assert!(!p.valid(0));
    p.plans[1].id = "new-id".into();
    p.plans[1].name = "x".repeat(161);
    assert!(!p.valid(0));
    p.plans[1].name = "\0".into();
    assert!(!p.valid(0));
}

#[test]
fn q40_custom_prepares_turbo_and_keeps_unverified_curves_local() {
    use openme_protocol::{CpuFans, TuningBaseline};
    let mut s = State::default();
    s.candidate = true;
    s.native_modes = true;
    s.custom_slot = true;
    s.details.prefs.running_gpu = 1;
    s.details.tune_unknown = false;
    let mut baseline = TuningBaseline::simulated(12, Some([130, 130, 200]));
    let o = baseline.sample.as_mut().unwrap();
    o.standard = true;
    o.custom_active = Some(false);
    o.isolated = Some(false);
    o.thermal_verified = true;
    o.keep_safe = true;
    o.supply = serde_json::from_str(r#""AcWithAdapterBit""#).unwrap();
    o.custom = serde_json::from_str(r#""Uninitialized""#).unwrap();
    o.tables = serde_json::from_str(r#""NoProfile""#).unwrap();
    o.office = serde_json::from_str(r#"{"Observed":[45,45,100]}"#).unwrap();
    o.balance = serde_json::from_str(r#"{"Observed":[75,75,125]}"#).unwrap();
    s.details.book.project_turbo(o.reference(), None);
    s.details.book.project_factory(Some(*o));
    for item in s.details.book.items.clone() {
        s.details.book.active = item.id.clone();
        s.details.book.saved = s.details.book.default_for(&item).unwrap();
        s.details.reload();
        s.mode = 1;
        s.details.baseline = Some(baseline);
        assert!(s.can_apply_tuning(), "{}", item.id);
        assert!(command(&s, Action::Mode(3)).is_none());
        assert!(command(&s, Action::Apply).is_none());
        s.mode = 2;
        assert!(command(&s, Action::Apply).is_none());
        let b = s.details.baseline.as_mut().unwrap();
        b.id = 14;
        b.sample.as_mut().unwrap().classic_turbo = true;
        s.mode_pending = true;
        assert!(command(&s, Action::Apply).is_none());
        s.mode_pending = false;
        assert!(matches!(
            command(&s, Action::Apply),
            Some(Command::ApplyCpuFans {
                fans: CpuFans::KeepFactory,
                baseline_id: 14,
                gpu_power: openme_protocol::GpuPower::Keep,
                ..
            })
        ));
        let saved_baseline = s.details.baseline;
        s.mode = 3;
        let obs = s
            .details
            .baseline
            .as_mut()
            .unwrap()
            .sample
            .as_mut()
            .unwrap();
        obs.observed_mode = Some(3);
        obs.classic_turbo = false;
        obs.custom_active = Some(true);
        obs.custom = serde_json::from_str(r#"{"Observed":[45,75,100]}"#).unwrap();
        assert!(matches!(
            command(&s, Action::Apply),
            Some(Command::ApplyCpuFans {
                baseline_id: 14,
                ..
            })
        ));
        s.mode = 1;
        assert!(command(&s, Action::Apply).is_none());
        s.details.baseline = saved_baseline;
        s.mode = 2;
        assert_eq!(
            s.details.book.saved.custom_fans,
            item.id != "preset_balance"
        );
    }
    let mut sample = s.details.baseline.unwrap().sample.unwrap();
    sample.tables = serde_json::from_str(r#""ProfileOnly""#).unwrap();
    sample.table_ready = true;
    sample.forced = Some(false);
    sample.gpu = serde_json::from_str(r#"{"Awake":{"floor":115,"base_max":115,"boost_max":25,"configurable_base":false,"base":null,"boost":null}}"#).unwrap();
    sample.gpu_power_ready = true;
    s.details.book.project_factory(Some(sample));
    for item in s.details.book.items.clone() {
        s.details.book.active = item.id.clone();
        s.details.book.saved = s.details.book.default_for(&item).unwrap();
        s.details.reload();
        s.details.baseline.as_mut().unwrap().sample = Ok(sample);
        s.details.baseline.as_mut().unwrap().clock_khz = None;
        assert!(matches!(
            command(&s, Action::Apply),
            Some(Command::ApplyCpuFans {
                gpu_power: openme_protocol::GpuPower::Ranged {
                    floor: 115,
                    maximum: 115,
                    allowance: 25,
                    ..
                },
                offsets: None,
                ..
            })
        ));
        s.details.baseline.as_mut().unwrap().clock_khz = Some([0, 0]);
        let Some(Command::ApplyCpuFans {
            fans,
            gpu_power,
            offsets,
            ..
        }) = command(&s, Action::Apply)
        else {
            panic!("blocked {}", item.id);
        };
        assert_eq!(offsets, None);
        assert_eq!(
            gpu_power,
            openme_protocol::GpuPower::Ranged {
                floor: 115,
                maximum: 115,
                allowance: 25,
                base: 115,
                boost: if item.id == "preset_quiet" { 10 } else { 25 },
                super_perf: item.id != "preset_quiet",
            }
        );
        assert_eq!(
            matches!(fans, CpuFans::Curve(_)),
            item.id != "preset_balance"
        );
    }
    s.details.tuning_draft.custom_fans = true;
    s.details.baseline.as_mut().unwrap().sample = Ok(sample);
    assert!(matches!(
        command(&s, Action::Apply),
        Some(Command::ApplyCpuFans {
            fans: CpuFans::Curve(_),
            ..
        })
    ));
    sample.forced = Some(true);
    s.details.baseline.as_mut().unwrap().sample = Ok(sample);
    assert!(!s.can_apply_tuning());
    sample.forced = Some(false);
    sample.supply = serde_json::from_str(r#""Battery""#).unwrap();
    s.details.baseline.as_mut().unwrap().sample = Ok(sample);
    assert!(!s.can_apply_tuning());
    s.mode = 3;
    s.tuning_confirmed = true;
    s.selection.applied = Some(s.details.book.current().clone());
    s.details.prefs.tuning = s.details.book.saved;
    s.details.tuning_draft = s.details.book.saved;
    s.details.tuning_draft.smooth ^= true;
    assert!(!s.tuning_is_applied());
    assert!(s.saved_tuning_is_applied());
    s.details.book.saved.smooth ^= true;
    assert!(!s.saved_tuning_is_applied());
}

#[test]
fn r33_tuning_refusal_names_the_failed_check_without_echoing_arbitrary_text() {
    for (reason, expected) in [
        ("显卡运行模式未确认", "显卡运行模式"),
        ("GPU 功耗能力或设备状态已变化", "显卡功耗"),
        ("未确认本机风扇恢复依据", "风扇恢复"),
        ("设备或供电已变化，请重新读取", "供电"),
        ("调校基线已失效，请重新读取", "调校基线"),
    ] {
        let notice = tuning_refusal(Some(reason));
        assert!(
            notice.contains(expected) && notice.contains("本方案未应用"),
            "{notice}"
        );
    }
    assert_eq!(
        tuning_refusal(Some("unexpected payload")),
        tuning_refusal(None)
    );
    assert_eq!(
        tuning_refusal(None),
        "调校条件已变化，本方案未应用，请重新读取"
    );
}

#[test]
fn clock_refusal_preserves_only_editing_and_never_confirms_apply() {
    let mut s = State::default();
    let baseline = openme_protocol::TuningBaseline::simulated(42, Some([130, 130, 200]));
    s.details.baseline = Some(baseline);
    s.details.tune_unknown = false;
    for reason in ["频偏恢复未确认", "频偏能力或双路读数未确认"] {
        s.tuning_confirmed = true;
        assert!(clock_refusal(&mut s, Outcome::Rejected, Some(reason)));
        assert!(!s.tuning_confirmed && !s.details.tune_unknown);
        assert_eq!(s.details.baseline, Some(baseline));
        assert!(s.notice.unwrap().contains("未应用"));
        assert!(!clock_refusal(&mut s, Outcome::Unknown, Some(reason)));
    }
    assert!(!clock_refusal(
        &mut s,
        Outcome::Rejected,
        Some("调校基线已失效")
    ));
}

#[test]
fn q40_review_mode_change_invalidates_only_stale_baseline() {
    use openme_protocol::{GpuStatus, OperationLease, SessionGeneration, TuningBaseline};
    let lease = OperationLease {
        generation: SessionGeneration(1),
        serial: 2,
    };
    let host = openme_core_domain::SimHost::hot_switch(lease, false).unwrap();
    let mut snapshot = host.current().clone();
    let mut s = State::default();
    s.candidate = true;
    for (from, to) in [(2, 1), (3, 1), (1, 3), (2, 2)] {
        snapshot.mode = from;
        project(&mut s, &snapshot);
        let baseline = TuningBaseline::simulated(42, snapshot.book.turbo);
        s.details.baseline = Some(baseline);
        s.details.tune_unknown = false;
        snapshot.mode = to;
        project(&mut s, &snapshot);
        let invalidated = from != to && to != 3;
        assert_eq!(s.details.baseline, (!invalidated).then_some(baseline));
        assert_eq!(s.details.tune_unknown, invalidated);
    }
    for status in [GpuStatus::BalanceFailed, GpuStatus::Unconfirmed] {
        s.switching.status = status;
        assert!(!s.can_apply_tuning());
        assert!(s.candidate_block_reason().is_some());
    }
}

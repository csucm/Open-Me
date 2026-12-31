use super::*;

#[test]
fn dc_power_is_disabled_after_release_for_native_and_wmi() {
    for declarative in [false, true] {
        let mut s = State {
            candidate: true,
            declarative,
            panel_wmi: declarative,
            page: Page::Settings,
            ..Default::default()
        };
        s.details.hardware = openme_model::service::HardwareControl::Released;
        let l = Layout::at_dpi(true, 1180., 850., &s, 96);
        assert!(!shown(&l, Pref(Preference::BatteryPerformance)));
        assert!(l
            .descriptions
            .iter()
            .any(|(k, _, _)| *k == "BatteryPerformanceOwner"));
    }
}

#[test]
fn q64_declared_keyboard_has_only_confirmed_levels() {
    for maximum in [2, 3] {
        let s = State {
            candidate: true,
            declarative: true,
            mode: openme_model::MODE_UNKNOWN,
            mode_pending: true,
            page: Page::Devices,
            lighting: openme_model::LightingCapabilities {
                keyboard: openme_model::KeyboardCapability::White,
                monochrome: Some(openme_model::MonochromeLevels { maximum }),
                ..Default::default()
            },
            ..Default::default()
        };
        for dpi in [96, 144] {
            let l = Layout::at_dpi(true, 1180., 850., &s, dpi);
            assert!(l.area(Action::Lamp).w > 0.);
            assert!(l.area(Action::Light).w > 0.);
            assert_eq!(l.area(Action::Mode(0)).w, 0.);
            assert_eq!(l.area(Action::Toggle(2)).w, 0.);
        }
    }
}

#[test]
fn q64_declared_fn_lock_is_independent_of_backlight() {
    let mut s = State {
        candidate: true,
        declarative: true,
        mode: openme_model::MODE_UNKNOWN,
        mode_pending: true,
        page: Page::Overview,
        value: -1,
        light: 0,
        toggle_caps: [false, false, true, false, false, true, false, false, false],
        ..Default::default()
    };
    s.mini.effective.quick[0] = Some(openme_model::mini::QuickAction::Fn);
    for dpi in [96, 144] {
        s.page = Page::Overview;
        for enabled in [true, false] {
            s.toggle_caps[2] = enabled;
            for (full, width) in [(true, 1180.), (false, 420.)] {
                let l = Layout::at_dpi(full, width, 850., &s, dpi);
                assert_eq!(l.area(Action::Toggle(2)).w > 0., enabled);
                assert_eq!(l.area(Action::Lamp).w, 0.);
                assert_eq!(l.area(Action::Light).w, 0.);
            }
        }
        s.toggle_caps[2] = true;
        s.page = Page::Devices;
        let l = Layout::at_dpi(true, 1180., 850., &s, dpi);
        assert!(l.descriptions.iter().any(|(k, _, _)| *k == "PanelOnly"));
        assert_eq!(l.area(Action::Lamp).w, 0.);
        assert_eq!(l.area(Action::Light).w, 0.);
    }
}

#[test]
fn q74_main_and_mini_allow_three_presets_without_tuning_or_mux() {
    let mut s = State {
        candidate: true,
        declarative: true,
        panel_wmi: true,
        panel_rpm: true,
        integrated: true,
        mode: 1,
        mode_pending: false,
        custom: false,
        value: -1,
        ..Default::default()
    };
    s.details.hardware = openme_model::service::HardwareControl::Active;
    s.details.fans = openme_model::FanTopology::Unknown;
    s.toggle_caps[3] = false;
    for dpi in [96, 144, 192] {
        for full in [false, true] {
            let l = Layout::at_dpi(full, 1180., 850., &s, dpi);
            for i in 0..3 {
                assert!(l.area(Action::Mode(i)).w > 0., "{full} {i}");
            }
            s.details.hardware = openme_model::service::HardwareControl::Released;
            assert!(!s.interactive(Action::Mode(1)));
            s.details.hardware = openme_model::service::HardwareControl::Active;
            assert_eq!(s.details.fans, openme_model::FanTopology::Unknown);
            assert!(l.demand.has(openme_model::mini::Demand::CPU_FAN));
            if full {
                assert!(l.demand.has(openme_model::mini::Demand::SECOND_FAN));
            }
            for a in [
                Action::Mode(3),
                Action::Gpu(0),
                Action::Apply,
                Action::Toggle(3),
            ] {
                assert_eq!(l.area(a).w, 0., "{a:?}");
            }
        }
    }
}
#[test]
fn q63_declarative_keeps_settings_and_suppresses_device_actions() {
    let mut s = State {
        candidate: true,
        declarative: true,
        mode: openme_model::MODE_UNKNOWN,
        mode_pending: true,
        page: Page::Settings,
        ..Default::default()
    };
    for dpi in [96, 144] {
        s.page = Page::Overview;
        s.value = -1;
        s.toggle_caps = [false; 9];
        for full in [false, true] {
            let l = Layout::at_dpi(full, 1180., 850., &s, dpi);
            for a in [
                Action::Gear,
                Action::Mode(0),
                Action::Gpu(1),
                Action::Slider,
                Action::LowRefresh,
                Action::Toggle(6),
                Action::Plan,
                Action::ChangeLimit,
            ] {
                assert_eq!(l.area(a).w, 0., "{a:?}");
            }
        }
        s.page = Page::Settings;
        let l = Layout::at_dpi(true, 1180., 850., &s, dpi);
        assert!(shown(&l, RememberMiniPosition));
        assert!(l
            .descriptions
            .iter()
            .any(|(k, _, v)| *k == "HardwareOwner" && v.contains("未接管")));
        for a in [
            Action::RefreshPlans,
            Action::RepairPlans,
            A(Pref(Preference::RestoreMode)),
            A(Pref(Preference::BatteryPerformance)),
        ] {
            assert_eq!(l.area(a).w, 0.);
        }
        for page in [
            Page::Devices,
            Page::Power,
            Page::Tuning,
            Page::Sleep,
            Page::Display,
            Page::Color,
        ] {
            s.page = page;
            let l = Layout::at_dpi(true, 1180., 850., &s, dpi);
            assert!(l.area(Action::Go(Page::Overview)).w > 0.);
            assert!(l.descriptions.iter().any(|(k, _, _)| *k == "PanelOnly"));
            for a in [
                Action::ReadGpu,
                Action::ReadIcc,
                Action::Filter,
                Action::Apply,
                Action::Lamp,
            ] {
                assert_eq!(l.area(a).w, 0.);
            }
        }
    }
    assert_eq!(s.performance_name(), "基础面板");
}

#[test]
fn q53_plan_repair_requires_a_current_candidate_and_no_existing_job() {
    let mut s = State {
        page: Page::Settings,
        ..Default::default()
    };
    for (candidate, busy, stale, visible) in [
        (false, false, false, false),
        (true, false, false, true),
        (true, true, false, false),
        (true, false, true, false),
    ] {
        s.candidate = candidate;
        s.repairing_plans = busy;
        s.details.power_unconfirmed = stale;
        let l = Layout::at_dpi(true, 1180., 850., &s, 96);
        assert_eq!(l.area(Action::RepairPlans).w > 0., visible);
    }
}
#[test]
fn q44_startup_requires_an_installed_readback_and_tray_is_available() {
    use openme_model::service::StartupAccess::*;
    let mut s = State {
        candidate: true,
        page: Page::Settings,
        ..Default::default()
    };
    s.details.options.startup = true;
    for (access, label) in [
        (NotInstalled, "未安装"),
        (Unconfirmed, "状态未知"),
        (Ready, "登录后驻留托盘，不打开面板。"),
    ] {
        s.startup_access = access;
        let l = Layout::at_dpi(true, 1180., 850., &s, 96);
        assert_eq!(shown(&l, Pref(Preference::Startup)), access == Ready);
        assert!(shown(&l, TrayLive));
        assert!(text_rect(&l, label).w > 0.);
    }
}

fn text_rect(l: &Layout, title: &str) -> Box2 {
    l.cmd
        .iter()
        .find_map(|c| match c {
            Cmd::Text(r, t, ..) if t == title => Some(*r),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing {title}"))
}
fn shown(l: &Layout, a: ServiceAction) -> bool {
    l.area(A(a)).w > 0.
}
#[test]
fn viewport_breakpoint_and_full_span_across_dpi_and_themes() {
    let mut s = State::default();
    s.page = Page::Settings;
    for (w, h) in [(920., 600.), (960., 600.), (961., 600.), (1180., 850.)] {
        for dpi in [96, 120, 144, 192] {
            for (dark, hc) in [(false, false), (true, false), (true, true)] {
                s.dark = dark;
                s.contrast = hc;
                for compact in [true, false] {
                    s.compact = Some(compact);
                    let l = Layout::at_dpi(true, w, h, &s, dpi);
                    let cards: Vec<_> = l
                        .cmd
                        .iter()
                        .filter_map(|cmd| match cmd {
                            Cmd::Panel(r, 17., _, Some(_)) if r.x >= l.body_x => Some(*r),
                            _ => None,
                        })
                        .collect();
                    assert_eq!(cards.len(), 5);
                    let toggle = l.area(A(RememberMiniPosition));
                    assert!(toggle.w > 0. && toggle.y > l.area(A(AutoHide)).y);
                    assert!(toggle.y + toggle.h <= l.area(A(MotionSpeed)).y);
                    assert_eq!(cards[0].h, rows(8));
                    let (a, b, c, d, about) = (cards[0], cards[1], cards[2], cards[3], cards[4]);
                    assert_eq!(a.x, about.x);
                    assert_eq!(d.y + d.h + 16., about.y);
                    if w > 960. {
                        assert_eq!(a.y, b.y);
                        assert_eq!(a.x + a.w + 16., b.x);
                        assert_eq!(c.y, d.y);
                        assert_eq!(about.w, 2. * a.w + 16.);
                    } else {
                        assert_eq!(a.y + a.h + 16., b.y);
                        assert_eq!(a.w, about.w);
                    }
                    for title in [
                        "外观与面板",
                        "运行与设备",
                        "Windows 基础电源方案",
                        "数据与诊断",
                        "关于",
                    ] {
                        assert!(text_rect(&l, title).w > 0.);
                    }
                    assert_eq!(about.y + about.h + 24., h + l.max_scroll);
                    assert!(l.cmd.iter().any(|c|matches!(c,Cmd::Panel(r,0.,edge,None) if *edge==s.palette().edge && (r.h*l.pixel_scale-1.).abs()<0.001)));
                    assert!(!shown(&l, Single) && !shown(&l, Example));
                    assert!(l
                        .descriptions
                        .iter()
                        .any(|(k, _, note)| *k == "DisabledRepair" && note.contains("不写入")));
                    for page in [Page::Diagnostics, Page::Storage, Page::OsdSettings] {
                        assert_eq!(page.parent(), Some(Page::Settings));
                        assert!(l.area(Action::Go(page)).w > 0.);
                    }
                }
            }
        }
    }
}
#[test]
fn ui_preferences_do_not_overflow_speed_or_bypass_host() {
    let mut s = State::default();
    for i in [2, 3, 42, 1, 0] {
        let before = s.details.options;
        let key = MotionSpeed.select(&s, i);
        assert_eq!(s.details.options, before);
        if i >= 4 {
            assert!(key.is_none());
            continue;
        }
        s.details.options.apply(key.unwrap());
        let p = s.details.options.panel;
        assert!(p.speed() < DURATION.len());
        assert_eq!(p.motion_off(), i == 3);
        assert_eq!(MotionSpeed.choices(&s).unwrap().1, i);
    }
    for i in [1, 2, 0] {
        let before = s.details.options;
        let key = ThemeMode.select(&s, i).unwrap();
        assert_eq!(s.details.options, before);
        s.details.options.apply(key);
        let theme = s.details.options.panel.theme;
        assert_eq!(theme, ThemeChoice::ALL[i]);
        for system in [true, false] {
            assert_eq!(theme.dark(|| system), [system, false, true][i]);
        }
    }
    let toggle = AutoHide.press(&s.details).unwrap();
    assert_eq!(AutoHide.on(&s.details), Some(true));
    s.details.options.apply(toggle);
    assert_eq!(AutoHide.on(&s.details), Some(false));
    for on in [false, true] {
        assert_eq!(RememberMiniPosition.on(&s.details), Some(on));
        let key = RememberMiniPosition.press(&s.details).unwrap();
        assert_eq!(key, Preference::RememberMiniPosition(!on));
        s.details.options.apply(key);
    }
    let wake = WakeTarget;
    let initial = s.details.options;
    let i = wake.choices(&s).unwrap().1;
    assert_eq!(wake.select(&mut s, i), None);
    for (row, mode) in WakeMode::ALL.into_iter().enumerate() {
        assert_eq!(
            wake.select(&mut s, row),
            (row != i).then_some(Preference::Wake(mode))
        );
    }
    assert_eq!(s.details.options, initial);
}
#[test]
fn candidate_pages_and_live_slots_use_actual_sources() {
    use Page::*;
    let mut s = State::default();
    assert!(s.capability().contains("模拟"));
    s.candidate = true;
    s.core_connected = true;
    s.details.hardware = openme_model::service::HardwareControl::Active;
    for page in [
        Overview,
        MiniLayout,
        Display,
        Power,
        Devices,
        Plugins,
        Settings,
        Storage,
        Diagnostics,
        OsdSettings,
        Sleep,
        Color,
        Tuning,
    ] {
        s.page = page;
        for (full, w, h) in [(true, 1180., 850.), (true, 920., 600.), (false, 386., 695.)] {
            if !full && page != Overview {
                continue;
            }
            let mut l = Layout::new(full, w, h, &s);
            let clean = |t: &str| {
                assert!(
                    !["隔离", "未接管", "模拟", "样例", "真实产品"]
                        .iter()
                        .any(|v| t.contains(v)),
                    "{page:?} {t}"
                )
            };
            for cmd in &l.cmd {
                if let Cmd::Text(_, t, ..) = cmd {
                    clean(t);
                }
            }
            for (_, _, t) in &l.descriptions {
                clean(t);
            }
            if page == Overview {
                let count = l.cmd.len();
                for (value, reference) in [(Some(43), true), (Some(70), false), (None, false)] {
                    s.readings.temp[0] = value;
                    s.readings.cpu_temp_thermal_zone = reference;
                    l.refresh_live(&s);
                    assert_eq!(count, l.cmd.len());
                    assert_eq!(s.readings.cpu_temp_thermal_zone, reference);
                    for cmd in &l.cmd {
                        if let Cmd::Text(_, t, ..) = cmd {
                            assert!(!t.contains("系统热区") && !t.contains("温区"));
                        }
                    }
                    let label = value.map_or("—".to_owned(), |v| v.to_string());
                    let spoken = l
                        .spoken()
                        .map(|(_, slot)| slot.name(&s.readings, s.factory_discrete()))
                        .collect::<Vec<_>>();
                    assert!(spoken.iter().all(|t| !t.contains("系统热区")));
                    assert!(spoken.iter().all(|t| !t.contains("温区")));
                    assert!(spoken
                        .iter()
                        .any(|t| t.contains("CPU") && t.contains(&label)));
                    if !full {
                        let expected = value.map_or_else(
                            || "CPU — · fans —".into(),
                            |v| format!("CPU {v}°C · fans —"),
                        );
                        assert!(l
                            .cmd
                            .iter()
                            .any(|c| matches!(c,Cmd::Text(_,t,..) if t==&expected)));
                    }
                }
            }
        }
    }
}
#[test]
fn display_distinguishes_low_levels_from_unavailable() {
    let mut s = State::default();
    s.page = Page::Display;
    s.candidate = true;
    for level in -1..=10 {
        s.value = level;
        for full in [true, false] {
            let (w, h) = if full { (1180., 850.) } else { (386., 695.) };
            let l = Layout::new(full, w, h, &s);
            let value = if level < 0 {
                "—".into()
            } else {
                level.to_string()
            };
            let text = if full {
                value
            } else if level < 0 {
                "屏幕亮度：—".into()
            } else {
                format!("屏幕亮度：{value}%")
            };
            assert!(
                l.cmd
                    .iter()
                    .any(|c| matches!(c,Cmd::Text(_,t,..) if t==&text)),
                "{full} {level}"
            );
            for a in [Action::Slider, Action::Preset(25)] {
                assert_eq!(l.area(a).w > 0., level >= 0);
            }
            assert_eq!(Action::Slider.range(&s).is_some(), level >= 0);
        }
    }
}
#[test]
fn q45_installed_updates_and_caption() {
    let mut s = State {
        candidate: true,
        page: Page::Settings,
        startup_access: StartupAccess::Ready,
        ..Default::default()
    };
    for full in [false, true] {
        let l = Layout::new(full, if full { 1180. } else { 400. }, 850., &s);
        assert_eq!(text_rect(&l, "Open-Me").x, 38.);
        for c in &l.cmd {
            if let Cmd::Text(_, t, ..) = c {
                assert!(
                    !["候选", "冷切", "测试版", "内测"]
                        .iter()
                        .any(|word| t.contains(word)),
                    "{t}"
                );
            }
        }
    }
    let l = Layout::new(true, 1180., 850., &s);
    for op in [
        Sponsor,
        ChatGroup,
        Check,
        Releases,
        Pref(Preference::Automatic),
    ] {
        assert!(shown(&l, op));
    }
    assert!(text_rect(&l, "从 GitHub 检查更新，下载并校验安装包。").w > 0.);
    assert!(!l.cmd.iter().any(|c| matches!(c, Cmd::Text(_, t, ..)
        if t.contains("国内镜像") || t.contains("Gitee"))));
    assert!(!shown(&l, Notes));
    s.community.key = "0.7.7-sha".into();
    for phase in [Phase::Available, Phase::Downloading, Phase::Retry] {
        s.community.phase = phase;
        let l = Layout::new(true, 920., 600., &s);
        assert!(shown(&l, Notes));
        assert_eq!(shown(&l, Stop), phase == Phase::Downloading);
        assert_eq!(shown(&l, Download), phase == Phase::Retry);
        assert_eq!(shown(&l, Check), phase != Phase::Downloading);
    }
}
#[test]
fn q45_uninstalled_has_no_update_controls_or_simulated_results() {
    let mut s = State::default();
    s.candidate = true;
    s.details.update.stage = Stage::Downloading;
    for page in [Page::Settings, Page::Diagnostics] {
        s.page = page;
        let l = Layout::new(true, 1180., 850., &s);
        assert_eq!(
            l.descriptions
                .iter()
                .any(|(_, _, t)| t.contains(NO_UPDATES)),
            page == Page::Settings
        );
        assert!(!l.descriptions.iter().any(|(k, _, _)| *k == "UpdateSources"));
        for action in [
            Check,
            Download,
            Stop,
            Refresh,
            Example,
            Pref(Preference::Automatic),
        ] {
            assert!(action.update_action() && !shown(&l, action));
        }
        assert!(!l.update_visible());
    }
}
#[test]
fn inline_progress_and_dual_sources_are_visible_only_in_view() {
    let mut s = State::default();
    s.page = Page::Settings;
    let v = &mut s.details.update;
    v.scenario = Scenario::FailOver;
    s.details.scenario = v.scenario;
    v.sources = v.scenario.sources();
    v.stage = Stage::Downloading;
    v.percent = 37;
    let top = Layout::new(true, 920., 600., &s);
    assert!(!top.update_visible());
    s.scroll[1] = top.max_scroll;
    let l = Layout::new(true, 920., 600., &s);
    assert!(l.update_visible() && shown(&l, Refresh) && shown(&l, Stop));
    assert!(!shown(&l, Check) && !shown(&l, Download));
    assert!(l
        .descriptions
        .iter()
        .any(|(k, _, text)| *k == "UpdateSources"
            && text.contains("Gitee · 读取失败")
            && text.contains("GitHub · 发现新版")));
    assert!(l.cmd.iter().any(|c|matches!(c,Cmd::Panel(r,_,color,_) if r.h==4. && *color==s.palette().accent && (r.w-text_rect(&l,"正在模拟下载，关闭面板不会取消。  37%").w*0.37).abs()<0.01)));
    s.page = Page::Storage;
    assert!(!Layout::new(true, 920., 600., &s).update_visible());
    assert_eq!(s.details.update.stage, Stage::Downloading);
    s.page = Page::Diagnostics;
    s.scroll[1] = 0.;
    assert!(Layout::new(true, 1180., 850., &s).update_visible());
    s.page = Page::Settings;
    s.details.update.stage = Stage::Cancelled;
    let l = Layout::new(true, 920., 600., &s);
    assert!(shown(&l, Check) && shown(&l, Download) && !shown(&l, Stop));
    s.details.scenario = Scenario::Offline;
    assert!(!shown(&Layout::new(true, 920., 600., &s), Download));
}
#[test]
fn storage_confirm_must_match_and_cannot_replay() {
    let mut s = State::default();
    s.page = Page::Storage;
    for (task, wrong) in [
        (Maintenance::Migrate, Maintenance::Reset),
        (Maintenance::Reset, Maintenance::Migrate),
    ] {
        let l = Layout::new(true, 920., 600., &s);
        let first = l.area(A(Request(task)));
        assert!(first.w > 0. && !shown(&l, Confirm(task)));
        assert!(!s.details.confirm_maintenance(task));
        s.details.request_maintenance(task);
        let l = Layout::new(true, 920., 600., &s);
        let confirm = l.area(A(Confirm(task)));
        assert!(confirm.w > 0. && confirm.x + confirm.w < first.x);
        assert!(shown(&l, Cancel) && !shown(&l, Confirm(wrong)));
        assert!(!s.details.confirm_maintenance(wrong));
        assert!(s.details.confirm_maintenance(task));
        assert!(!s.details.confirm_maintenance(task));
    }
}
#[test]
fn q65a_candidate_diagnostics_has_three_full_width_cards() {
    let mut s = State {
        candidate: true,
        page: Page::Diagnostics,
        ..Default::default()
    };
    for (w, h) in [(920., 600.), (1180., 850.)] {
        for dpi in [96, 144, 192] {
            for access in [StartupAccess::NotInstalled, StartupAccess::Ready] {
                s.startup_access = access;
                let l = Layout::at_dpi(true, w, h, &s, dpi);
                let cards: Vec<_> = l
                    .cmd
                    .iter()
                    .filter_map(|c| match c {
                        Cmd::Panel(r, 17., _, Some(_)) if r.x >= l.body_x => Some(*r),
                        _ => None,
                    })
                    .collect();
                assert_eq!(cards.len(), 3);
                for (i, title) in ["诊断报告", "更新与安装日志", "额外调试日志"]
                    .iter()
                    .enumerate()
                {
                    let r = cards[i];
                    assert_eq!(r.h, rows([3, 1, 3][i]));
                    assert_eq!(r.w, cards[0].w);
                    let t = text_rect(&l, title);
                    assert!(t.y >= r.y && t.y + t.h <= r.y + r.h);
                }
                assert!(!l.cmd.iter().any(|c| matches!(c, Cmd::Text(_, t, ..)
                    if ["服务状态", "电源方案", "更新服务", "隔离样例"].iter().any(|v| t.contains(v)))));
                assert!(!l.descriptions.iter().any(|(k, _, _)| matches!(
                    *k,
                    "PlanStatus" | "BusyScenario" | "UpdateSources"
                )));
            }
        }
    }
    s.candidate = false;
    let l = Layout::new(true, 1180., 850., &s);
    assert!(text_rect(&l, "隔离样例调试").w > 0.);
    assert!(shown(&l, Single) && shown(&l, Example));
}

#[test]
fn q65a_only_installed_failures_appear_in_update_log() {
    let mut s = State {
        candidate: true,
        page: Page::Diagnostics,
        ..Default::default()
    };
    assert!(s.page.tracks_update());
    for access in [
        StartupAccess::NotInstalled,
        StartupAccess::Ready,
        StartupAccess::Unconfirmed,
    ] {
        s.startup_access = access;
        let installed = access != StartupAccess::NotInstalled;
        for phase in [
            Phase::Idle,
            Phase::Checking,
            Phase::Latest,
            Phase::Available,
            Phase::Downloading,
            Phase::Cancelling,
            Phase::Cancelled,
            Phase::Verified,
            Phase::Failed,
            Phase::Retry,
        ] {
            s.community.phase = phase;
            let l = Layout::new(true, 1180., 850., &s);
            let expected = if installed && matches!(phase, Phase::Failed | Phase::Retry) {
                s.community.message()
            } else {
                "暂无更新失败记录。".into()
            };
            let log: Vec<_> = l
                .descriptions
                .iter()
                .filter(|(k, _, _)| matches!(*k, "UpdateLog" | "CandidateUpdate"))
                .map(|(_, _, t)| t.as_str())
                .collect();
            assert_eq!(log, [expected.as_str()]);
            assert_eq!(l.update_visible(), installed);
        }
    }
}

#[test]
fn r27_t140_restore_requires_confirmed_mode_except_when_disabling() {
    let mut s = State {
        candidate: true,
        declarative: true,
        panel_wmi: true,
        page: Page::Settings,
        ..Default::default()
    };
    let available = |s: &State| {
        shown(
            &Layout::new(true, 1180., 850., s),
            Pref(Preference::RestoreMode),
        )
    };
    s.details.hardware = openme_model::service::HardwareControl::Active;
    s.mode_pending = false;
    assert!(!available(&s));
    s.t140 = true;
    assert!(available(&s));
    s.mode_pending = true;
    assert!(!available(&s));
    s.mode_pending = false;
    s.details.hardware = openme_model::service::HardwareControl::Released;
    assert!(!available(&s));
    s.details.options.restore_mode = true;
    assert!(available(&s));
}

#[test]
fn q67_storage_path_layout_and_header() {
    let mut s = State {
        candidate: true,
        page: Page::Storage,
        ..Default::default()
    };
    let root = format!("D:\\OpenMe\\build-out\\{}\\candidate-data", "f".repeat(32));
    let path = format!("{root}\\maintenance\\config-backups");
    let text = |l: &Layout, label: &str| {
        l.cmd
            .iter()
            .any(|cmd| matches!(cmd,Cmd::Text(_,t,..) if t == label))
    };
    let normal = Layout::new(true, 920., 600., &s);
    assert!(!text(&normal, "已连接"));
    s.declarative = true;
    let basic = Layout::new(true, 920., 600., &s);
    assert!(text(&basic, "基础面板"));
    assert!(text_rect(&normal, "数据存储管理").w > text_rect(&basic, "数据存储管理").w);
    s.panel_wmi = true;
    let wmi = Layout::new(true, 920., 600., &s);
    assert_eq!(
        text_rect(&normal, "数据存储管理").w,
        text_rect(&wmi, "数据存储管理").w
    );
    for page in [
        Page::Settings,
        Page::Storage,
        Page::Diagnostics,
        Page::OsdSettings,
    ] {
        s.page = page;
        let layout = Layout::new(true, 1180., 720., &s);
        assert!(!layout
            .cmd
            .iter()
            .any(|c| matches!(c, Cmd::Text(_, t, ..) if t.contains(concat!("设备", "控制")))));
    }
    s.page = Page::Storage;
    s.panel_wmi = false;
    s.declarative = false;
    s.candidate = false;
    assert!(text(&Layout::new(true, 920., 600., &s), "隔离模拟"));
    s.candidate = true;
    s.focus = A(DialogClose);
    s.details.data_dialog = Some(DataDialog {
        title: "本机存储位置",
        rows: vec![
            ("数据目录", root.clone()),
            ("配置文件", format!("{root}\\data\\openme-config.json")),
            ("备份目录", path.clone()),
        ],
        picture: None,
        return_to: StoragePath,
        confirm: None,
        exit: false,
    });
    unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
        let fonts = Fonts::new(&factory).unwrap();
        for (dark, contrast) in [(false, false), (true, false), (true, true)] {
            s.dark = dark;
            s.contrast = contrast;
            for (w, h) in [(920., 600.), (1180., 850.)] {
                for dpi in [96, 144, 192] {
                    let l = Layout::at_dpi(true, w, h, &s, dpi);
                    assert!(shown(&l, DialogClose) && !shown(&l, ReloadStorage));
                    use openme_model::service::OpenTarget::*;
                    assert_eq!(l.actions.len(), 4);
                    for target in [DataRoot, ConfigDir, BackupDir] {
                        let rect = l.area(A(OpenFolder(target)));
                        assert!(rect.w > 0. && rect.x + rect.w < l.area(A(DialogClose)).x);
                        assert_eq!(l.hit(rect.x + 3., rect.y + 3.), Some(A(OpenFolder(target))));
                    }
                    let mut rendered = String::new();
                    for cmd in &l.cmd {
                        if let Cmd::Text(rect, t, crate::view::MODEL_TEXT, _, _) = cmd {
                            let mut metrics = DWRITE_TEXT_METRICS::default();
                            let utf: Vec<_> = t.encode_utf16().collect();
                            factory
                                .CreateTextLayout(
                                    &utf,
                                    &fonts.0[crate::view::MODEL_TEXT],
                                    2048.,
                                    64.,
                                )
                                .unwrap()
                                .GetMetrics(&mut metrics)
                                .unwrap();
                            assert!(
                                (metrics.width * l.pixel_scale).ceil() / l.pixel_scale <= rect.w
                            );
                            assert!(rect.x + rect.w <= w && rect.y + rect.h <= h);
                            rendered.push_str(t);
                        }
                    }
                    assert!(rendered.contains(&path));
                    let filename = format!("{path}\\before-change.json");
                    let (a, b) = dialog::lines(&filename);
                    assert_eq!(a + &b, filename);
                }
            }
        }
    }
}

#[test]
fn q66_storage_availability_neutral_buttons_and_dpi() {
    use DataAction::*;
    let mut s = State {
        candidate: true,
        page: Page::Storage,
        ..Default::default()
    };
    for status in [
        ConfigStatus::Loaded,
        ConfigStatus::Migrated,
        ConfigStatus::ReadOnly(11),
        ConfigStatus::Quarantined,
        ConfigStatus::NoSource,
    ] {
        let info = openme_model::service::StorageInfo {
            root: format!("D:\\OpenMe\\build-out\\{}\\candidate-data", "a".repeat(32)),
            status,
            manual: true,
            before: true,
            ticket: 1,
        };
        s.details.storage = Some(info.clone());
        for (w, h) in [(920., 600.), (1180., 850.)] {
            for dpi in [96, 144, 192] {
                let l = Layout::at_dpi(true, w, h, &s, dpi);
                assert!(shown(&l, StoragePath) && shown(&l, ReloadStorage));
                for action in [Backup, Reset, RestoreManual, RestoreBefore] {
                    let button = Manage(action);
                    assert_eq!(shown(&l, button), info.allows(action));
                    if shown(&l, button) {
                        let r = l.area(A(button));
                        let p = s.palette();
                        assert!(r.x >= 0. && r.x + r.w <= w);
                        assert!(l.cmd.iter().any(|c| matches!(c, Cmd::Panel(b, _, fill, Some(edge))
                            if b.x == r.x && b.y == r.y && b.w == r.w && b.h == r.h && *fill == p.card && *edge == p.edge)));
                    }
                }
            }
        }
    }
}
#[test]
fn about_community_and_neutral_controls() {
    let mut s = State {
        candidate: true,
        page: Page::Settings,
        ..Default::default()
    };
    let project = "Open-Me 0.7.7";
    let metrics = unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
        let fonts = Fonts::new(&factory).unwrap();
        let text: Vec<_> = project.encode_utf16().collect();
        let mut metrics = DWRITE_TEXT_METRICS::default();
        factory
            .CreateTextLayout(&text, &fonts.0[0], 1024., 64.)
            .unwrap()
            .GetMetrics(&mut metrics)
            .unwrap();
        metrics
    };
    for (w, h) in [(920., 600.), (1180., 850.)] {
        for dpi in [96, 144, 192] {
            for access in [StartupAccess::NotInstalled, StartupAccess::Ready] {
                s.startup_access = access;
                let l = Layout::at_dpi(true, w, h, &s, dpi);
                let note = text_rect(&l, project);
                let control = l.area(A(Sponsor));
                let group = l.area(A(ChatGroup));
                assert!(control.w > 0. && control.x + control.w < group.x);
                assert!(group.w > 0. && group.x + group.w <= w);
                assert_eq!(shown(&l, Releases), access == StartupAccess::Ready);
                assert!(!l.cmd.iter().any(|c| matches!(c, Cmd::Text(_, t, ..)
                    if t == "打开仓库" || t.contains("github.com/"))));
                let end = note.x + (metrics.width * l.pixel_scale).ceil() / l.pixel_scale;
                assert!(metrics.height <= note.h);
                assert!(end <= note.x + note.w && note.x + note.w <= w);
                assert!(end <= control.x || note.y >= control.y + control.h);
            }
        }
    }
    s.toggles[5] = true;
    s.community.phase = Phase::Retry;
    for (page, op, label) in [
        (Page::Settings, Check, "检查更新"),
        (Page::Settings, Download, "继续下载"),
        (Page::Diagnostics, Report, "选择位置并导出"),
        (Page::OsdSettings, TestOsd, "桌面试弹"),
    ] {
        s.page = page;
        let l = Layout::new(true, 920., 600., &s);
        let r = l.area(A(op));
        let p = s.palette();
        assert!(r.w > 0.);
        assert!(l.cmd.iter().any(|c| matches!(c, Cmd::Panel(b, _, fill, Some(edge))
            if b.x == r.x && b.y == r.y && b.w == r.w && b.h == r.h && *fill == p.card && *edge == p.edge)));
        assert!(l
            .cmd
            .iter()
            .any(|c| matches!(c, Cmd::Text(_, t, _, color, _) if t == label && *color == p.text)));
    }
}

#[test]
fn about_community_dialog_is_local_and_modal() {
    let mut s = State {
        candidate: true,
        page: Page::Settings,
        ..Default::default()
    };
    for (op, tab, key, description, ratio) in [
        (Sponsor, None, "sponsor-wechat", "微信赞助码", 1267. / 1723.),
        (
            Sponsor,
            Some(Alipay),
            "sponsor-alipay",
            "支付宝赞助码",
            1188. / 1782.,
        ),
        (ChatGroup, None, "group", "交流群二维码", 1.),
    ] {
        let mut d = DataDialog::community(op).unwrap();
        assert!(!op.update_action() && d.return_to == op);
        if let Some(tab) = tab {
            assert!(tab.dialog_control() && d.select_sponsor(tab));
        } else if op == ChatGroup {
            assert!(!d.select_sponsor(Alipay));
        }
        assert_eq!(d.description(), description);
        s.details.data_dialog = Some(d);
        for (w, h) in [(920., 600.), (1180., 850.)] {
            for dpi in [96, 144, 192] {
                let l = Layout::at_dpi(true, w, h, &s, dpi);
                assert_eq!(l.actions.len(), if op == Sponsor { 3 } else { 1 });
                assert!(shown(&l, DialogClose) && !shown(&l, op));
                assert_eq!(shown(&l, WeChat) && shown(&l, Alipay), op == Sponsor);
                let image = l
                    .cmd
                    .iter()
                    .find_map(|c| match c {
                        Cmd::Icon(r, name) if name == key => Some(*r),
                        _ => None,
                    })
                    .unwrap();
                assert!(image.h > 0. && (image.w / image.h - ratio).abs() < 0.001);
                assert!(image.y + image.h < l.area(A(DialogClose)).y);
                if op == Sponsor {
                    let t = l.area(A(WeChat));
                    assert!(image.y > t.y + t.h);
                    assert_eq!(Alipay.on(&s.details), Some(tab == Some(Alipay)));
                }
            }
        }
    }
}

#[test]
fn q65_feedback_and_reporting_are_explicit_and_independent_of_installation() {
    for startup_access in [
        StartupAccess::NotInstalled,
        StartupAccess::Ready,
        StartupAccess::Unconfirmed,
    ] {
        let mut s = State {
            candidate: true,
            startup_access,
            page: Page::Diagnostics,
            ..Default::default()
        };
        for (scope, level) in [(0, 0), (1, 3)] {
            s.details.options.panel.scope = scope;
            s.details.options.panel.log_level = level;
            let l = Layout::new(true, 920., 900., &s);
            for op in [Report, Feedback, Scope, LogLevel, Module, StopLog] {
                assert!(shown(&l, op), "{op:?}");
            }
            assert!(!Feedback.update_action());
            assert!(Feedback.label(&s).contains("不上传"));
            let text = l
                .cmd
                .iter()
                .filter_map(|c| match c {
                    Cmd::Text(_, t, ..) => Some(t.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ");
            assert!(
                text.contains(if level == 0 {
                    "已关闭。开启后"
                } else {
                    "内存记录中"
                }),
                "{text}"
            );
            assert!(
                text.contains(if scope == 0 {
                    "不含事件日志"
                } else {
                    "近期审计"
                }),
                "{text}"
            );
            assert!(!text.contains("仅导出三行"));
        }
        s.candidate = false;
        assert!(!shown(&Layout::new(true, 920., 900., &s), Feedback));
    }
}
#[test]
fn diagnostic_preferences_wait_for_confirmation() {
    let mut s = State::default();
    s.page = Page::Diagnostics;
    for scope in [0, 1] {
        if let Some(key) = Scope.select(&s, scope) {
            s.details.options.apply(key)
        }
        assert_eq!(Scope.choices(&s).unwrap().1, scope);
        let l = Layout::new(true, 920., 600., &s);
        for op in [Report, Single, Example, LogLevel, Module, StopLog] {
            assert!(shown(&l, op))
        }
        assert!(!shown(&l, Check));
        assert!(s.details.export_status.is_none());
    }
    for (op, i) in [(LogLevel, 3), (Module, 2)] {
        let key = op.select(&s, i).unwrap();
        assert_eq!(op.choices(&s).unwrap().1, 0);
        s.details.options.apply(key);
        assert_eq!(op.choices(&s).unwrap().1, i);
    }
    let stop = StopLog.press(&s.details).unwrap();
    assert_eq!(LogLevel.choices(&s).unwrap().1, 3);
    s.details.options.apply(stop);
    assert_eq!(LogLevel.choices(&s).unwrap().1, 0);
    assert_eq!(Module.choices(&s).unwrap().1, 2);
    s.details.update.stage = Stage::Downloading;
    assert!(!shown(&Layout::new(true, 1180., 850., &s), Example));
}
#[test]
fn osd_preview_tracks_toggle_style_size_and_position_without_demand() {
    let mut s = State::default();
    s.page = Page::OsdSettings;
    for (w, h) in [(920., 600.), (961., 600.), (1180., 850.)] {
        for enabled in [false, true] {
            s.toggles[5] = enabled;
            for style in 0..3 {
                if let Some(k) = OsdStyle.select(&mut s, style) {
                    s.details.options.apply(k);
                }
                let mut last = 0.;
                for size in 0..4 {
                    if let Some(k) = OsdSize.select(&mut s, size) {
                        s.details.options.apply(k);
                    }
                    let mut ys = vec![];
                    for pos in 0..3 {
                        if let Some(k) = OsdPosition.select(&mut s, pos) {
                            s.details.options.apply(k);
                        }
                        let l = Layout::new(true, w, h, &s);
                        assert_eq!(l.demand.0, 0);
                        assert!(l.live.is_empty());
                        assert!(l.area(Action::Toggle(5)).w > 0.);
                        let (_, rect, summary) =
                            l.descriptions.iter().find(|d| d.0 == "OsdPreview").unwrap();
                        assert!(l
                            .cmd
                            .iter()
                            .any(|c| matches!(c, Cmd::Gradient(_, picker::Gradient::Desktop(_)))));
                        if !enabled {
                            assert_eq!(summary, "OSD 已关闭；重新开启后显示效果。");
                            assert!(text_rect(&l, "OSD 已关闭").w > 0.);
                            assert!(!l.cmd.iter().any(|c| matches!(c, Cmd::Caps(..))));
                            continue;
                        }
                        assert!(summary.contains("Caps 已锁定"));
                        assert!(l.cmd.iter().any(
                            |c| matches!(c,Cmd::Caps(r,0xefa6c5) if (r.w-28.*19./34.).abs()<0.01)
                        ));
                        assert_eq!(
                            l.cmd
                                .iter()
                                .any(|c| matches!(c, Cmd::Gradient(_, picker::Gradient::Feather))),
                            style == 1
                        );
                        assert_eq!(
                            l.cmd.iter().any(
                                |c| matches!(c,Cmd::Panel(r,_,0xe11d48|0xf43f5e,_) if r.w==3.)
                            ),
                            style == 1
                        );
                        assert_eq!(
                            l.cmd
                                .iter()
                                .any(|c| matches!(c, Cmd::Translucent(_, _, 0x243145, _))),
                            style == 2
                        );
                        assert!(!l
                            .cmd
                            .iter()
                            .any(|c| matches!(c, Cmd::Panel(_, _, 0x181a20, _))));
                        for op in [OsdStyle, OsdSize, OsdPosition] {
                            let (choices, i) = op.choices(&s).unwrap();
                            assert!(summary.contains(choices[i]));
                        }
                        assert!(rect.x + rect.w <= w && rect.w > last);
                        ys.push(rect.y);
                        if pos == 2 {
                            last = rect.w
                        }
                    }
                    if enabled {
                        assert!(ys[0] < ys[2] && ys[2] < ys[1]);
                    }
                }
            }
        }
    }
}

#[test]
fn toggle_hover_and_keyboard_focus_are_distinct() {
    let mut s = State::default();
    s.page = Page::OsdSettings;
    let a = Action::Toggle(5);
    s.hover = Some(a);
    s.focus = a;
    for (dark, hc) in [(true, false), (false, false), (true, true)] {
        s.dark = dark;
        s.contrast = hc;
        for on in [true, false] {
            s.toggles[5] = on;
            for keyboard in [true, false] {
                s.keyboard = keyboard;
                let l = Layout::new(true, 1180., 850., &s);
                let p = s.palette();
                let stroke = l
                    .cmd
                    .iter()
                    .find_map(|c| match c {
                        Cmd::Panel(r, 12., _, Some(edge)) if r.w == 40. => Some(*edge),
                        _ => None,
                    })
                    .unwrap();
                assert_eq!(stroke == p.text, hc);
                assert!(l.cmd.iter().any(
                    |c| matches!(c,Cmd::Panel(r,_,_,None) if r.w==if hc{16.}else{17.} && r.h==r.w)
                ));
                assert_eq!(
                    l.cmd
                        .iter()
                        .any(|c| matches!(c, Cmd::Stroke(_, _, _, 0.11, 4.))),
                    keyboard && !hc
                );
                assert_eq!(
                    l.cmd
                        .iter()
                        .any(|c| matches!(c, Cmd::Stroke(_, _, _, 1., 2.))),
                    keyboard && hc
                );
            }
        }
    }
}

#[test]
fn power_plan_flyout_fits_the_control_or_the_widest_label() {
    let factory: IDWriteFactory =
        unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap() };
    let fonts = unsafe { Fonts::new(&factory).unwrap() };
    let mut s = State {
        page: Page::Settings,
        candidate: true,
        ..Default::default()
    };
    s.details.power = openme_model::power::PowerSnapshot::system(
        vec![openme_model::power::PowerPlan {
            id: "id0".into(),
            name: "平衡".into(),
        }],
        "id0".into(),
        false,
    );
    let fit = |labels: &[&str]| {
        let mut menu = Flyout::new(Action::PowerPlans, labels, 0);
        unsafe { fonts.fit_plan_menu(&mut menu) };
        menu
    };
    for dpi in [96, 120, 144, 192] {
        let l = Layout::at_dpi(true, 920., 850., &s, dpi);
        let control = l.area(Action::PowerPlans);
        assert_eq!(control.w, CONTROL_W);
        for labels in [&["平衡"][..], &["节能", "高性能", "iiiiiiiiii"]] {
            let r = fit(labels).bounds(&l);
            assert_eq!((r.x, r.w), (control.x, control.w));
        }
        let mut labels = ["平衡"; 11];
        labels[10] = "自定义高性能方案";
        let mut menu = fit(&labels);
        let r = menu.bounds(&l);
        assert!(r.w > control.w && r.w < 320.);
        assert_eq!(r.x + r.w, control.x + control.w);
        menu.page_plans(true);
        let row = menu.row(&l, 10);
        assert_eq!(row.w - Flyout::LABEL_PAD, menu.plan_label_width);
        assert_eq!(menu.at(&l, r.x + 6., row.y + 1.), Some(10));
        let huge = fit(&[&"超长方案".repeat(80)]).bounds(&l);
        assert_eq!((huge.x, huge.w), (8., l.width - 16.));
    }
}

#[test]
fn restore_and_system_plan_layout_follow_capabilities() {
    let mut s = State::default();
    s.page = Page::Settings;
    s.candidate = true;
    for dpi in [96, 120, 144, 192] {
        for width in [920., 1180.] {
            for count in [0, 1, 2, 64] {
                let plans = (0..count)
                    .map(|i| openme_model::power::PowerPlan {
                        id: format!("id{i}"),
                        name: "设备".repeat(80),
                    })
                    .collect();
                s.details.power = openme_model::power::PowerSnapshot::system(
                    plans,
                    if count == 0 {
                        String::new()
                    } else {
                        "id0".into()
                    },
                    false,
                );
                let l = Layout::at_dpi(true, width, 600., &s, dpi);
                let start = text_rect(&l, "开机自动启动");
                let restore = text_rect(&l, "开机恢复性能档");
                let device = text_rect(&l, "硬件接管");
                assert!(start.y + start.h <= restore.y && restore.y + restore.h <= device.y);
                assert!(shown(&l, Pref(Preference::RestoreMode)));
                assert!(shown(&l, Pref(Preference::BatteryPerformance)));
                assert_eq!(l.area(Action::PowerPlans).w > 0., count > 0);
                assert!(l.area(Action::RefreshPlans).w > 0.);
                if count > 0 {
                    let plan = l.area(Action::PowerPlans);
                    let refresh = l.area(Action::RefreshPlans);
                    assert_eq!((plan.x, plan.w, plan.h), (refresh.x, refresh.w, refresh.h));
                    let name = text_rect(&l, s.details.power.active_name());
                    assert!(name.x >= plan.x && name.x + name.w <= plan.x + plan.w - 24.);
                } else {
                    assert!(l
                        .descriptions
                        .iter()
                        .any(|(k, _, _)| *k == "PlanUnavailable"));
                }
                if count == 64 {
                    let mut menu =
                        crate::controls::Flyout::new(Action::PowerPlans, &["plan"; 64], 63);
                    for i in 0..64 {
                        menu.step(1);
                        let row = menu.row(&l, i);
                        assert!(row.h >= 24. && row.y + row.h <= 600.);
                        assert_eq!(menu.at(&l, row.x + 1., row.y + 1.), Some(i));
                    }
                    menu.page_plans(false);
                    assert!(menu.row(&l, 50).h > 0.);
                }
            }
        }
    }
}

#[test]
fn q72_settings_switch_and_period_menu() {
    use openme_model::service::HardwareControl::*;
    let mut s = State {
        page: Page::Settings,
        ..Default::default()
    };
    for (authority, candidate) in [(Unavailable, false), (Active, true), (Released, true)] {
        s.candidate = candidate;
        s.details.hardware = authority;
        for width in [920., 1180.] {
            for dpi in [96, 144, 192] {
                for contrast in [false, true] {
                    s.contrast = contrast;
                    let l = Layout::at_dpi(true, width, 1100., &s, dpi);
                    assert_eq!(shown(&l, HardwareOwner), candidate);
                    assert!(shown(&l, SampleInterval));
                    assert!(shown(&l, RememberMiniPosition));
                    assert_eq!(HardwareOwner.on(&s.details), Some(authority == Active));
                }
            }
        }
    }
    for (i, ms) in [500, 1000, 2000, 5000].into_iter().enumerate() {
        s.details
            .options
            .apply(SampleInterval.select(&s, i).unwrap());
        assert_eq!(s.details.options.panel.sample_ms, ms);
        assert_eq!(SampleInterval.choices(&s).unwrap().1, i);
    }
}

#[test]
fn q74b_panel_controls_do_not_require_a_native_profile() {
    use openme_model::service::{HardwareControl, PanelAction::*};
    let mut s = State {
        candidate: true,
        declarative: true,
        mode: openme_model::MODE_UNKNOWN,
        mode_pending: true,
        value: 45,
        hz: 165,
        mrid: true,
        panel_wmi: true,
        ..Default::default()
    };
    s.details.hardware = HardwareControl::Active;
    s.panel_mux.selected_discrete = Some(false);
    for dpi in [96, 144, 192] {
        for width in [920., 1180.] {
            s.page = Page::Display;
            let l = Layout::at_dpi(true, width, 850., &s, dpi);
            for a in [
                Action::Slider,
                Action::Panel(ReadMux),
                Action::Panel(SetMux(true)),
                Action::Panel(SetMux(false)),
            ] {
                assert!(l.area(a).w > 0., "{a:?}");
            }
            for a in [Action::ReadGpu, Action::Gpu(0), Action::IgpuOpen] {
                assert_eq!(l.area(a).w, 0.);
            }
            s.page = Page::Devices;
            let l = Layout::at_dpi(true, width, 850., &s, dpi);
            for op in [
                Cooling(false),
                Cooling(true),
                FnLock(false),
                FnLock(true),
                Cycle,
                LightOff,
                Level(3),
                Fixed(SWATCHES[0].1),
            ] {
                assert!(l.area(Action::Panel(op)).w > 0., "{op:?}");
            }
            s.page = Page::Power;
            let l = Layout::at_dpi(true, width, 850., &s, dpi);
            assert!(l.area(Action::Go(Page::Sleep)).w > 0.);
            assert_eq!(l.area(Action::ChangeLimit).w, 0.);
            s.page = Page::Settings;
            let l = Layout::at_dpi(true, width, 850., &s, dpi);
            assert!(l.area(Action::RefreshPlans).w > 0.);
            assert_eq!(l.area(Action::RepairPlans).w, 0.);
            s.page = Page::Color;
            let l = Layout::at_dpi(true, width, 850., &s, dpi);
            assert!(l.area(A(Pref(Preference::RestoreFilter))).w > 0.);
        }
    }
    s.details.hardware = HardwareControl::Released;
    for a in [
        Action::Slider,
        Action::Panel(Cooling(true)),
        Action::Panel(SetMux(true)),
        Action::ChangeRate,
    ] {
        assert!(!s.interactive(a));
    }
}

#[test]
fn q74c_family_main_and_mini_switch_without_mux_or_fan_evidence() {
    let mut s = State {
        candidate: true,
        native_modes: true,
        custom: false,
        mode: 1,
        ..Default::default()
    };
    s.details.hardware = openme_model::service::HardwareControl::Active;
    s.details.fans = openme_model::FanTopology::Unknown;
    s.switching.status = openme_model::GpuStatus::Unconfirmed;
    for full in [false, true] {
        let layout = Layout::at_dpi(full, 1180., 850., &s, 144);
        for n in 0..3 {
            assert!(layout.area(Action::Mode(n)).w > 0.);
        }
        assert!(!s.interactive(Action::Mode(3)));
    }
    s.mode_pending = true;
    assert!(!s.interactive(Action::Mode(1)));
    s.mode_pending = false;
    s.details.hardware = openme_model::service::HardwareControl::Released;
    assert!(!s.interactive(Action::Mode(1)));
}

#[test]
fn camera_follows_device_capability_even_without_vendor_modes() {
    use openme_model::service::HardwareControl;
    let mut s = State {
        candidate: true,
        declarative: true,
        mode: openme_model::MODE_UNKNOWN,
        mode_pending: true,
        ..Default::default()
    };
    for full in [true, false] {
        for dpi in [96, 144, 192] {
            s.details.hardware = HardwareControl::Active;
            s.toggle_caps[3] = true;
            let layout = Layout::at_dpi(full, 1180., 850., &s, dpi);
            assert!(layout.area(Action::Toggle(3)).w > 0., "{full} {dpi}");
            s.details.hardware = HardwareControl::Released;
            assert!(!s.interactive(Action::Toggle(3)));
            s.details.hardware = HardwareControl::Active;
            s.toggle_caps[3] = false;
            assert_eq!(
                Layout::at_dpi(full, 1180., 850., &s, dpi)
                    .area(Action::Toggle(3))
                    .w,
                0.
            );
        }
    }
}

#[test]
fn v71_missing_slot_has_three_presets_and_unknown_is_read_only() {
    let mut s = State {
        candidate: true,
        native_modes: true,
        custom_slot: false,
        mode: 1,
        ..Default::default()
    };
    s.details.hardware = openme_model::service::HardwareControl::Active;
    for full in [false, true] {
        let layout = Layout::at_dpi(full, 1180., 850., &s, 144);
        for n in 0..3 {
            assert!(layout.area(Action::Mode(n)).w > 0.);
        }
        assert!(!s.interactive(Action::Apply));
    }
    s.mode = openme_model::MODE_UNKNOWN;
    s.mode_pending = true;
    assert!(!s.interactive(Action::Mode(2)));
    s.details.hardware = openme_model::service::HardwareControl::Released;
    assert!(!s.interactive(Action::Mode(1)));
}

#[test]
fn r27_settings_control_text_fits_at_fractional_dpi() {
    let factory: IDWriteFactory =
        unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap() };
    let fonts = unsafe { Fonts::new(&factory).unwrap() };
    let measure = |label: &str, slot: usize| {
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            factory
                .CreateTextLayout(
                    &label.encode_utf16().collect::<Vec<_>>(),
                    &fonts.0[slot],
                    1024.,
                    64.,
                )
                .unwrap()
                .GetMetrics(&mut m)
                .unwrap();
        }
        m.widthIncludingTrailingWhitespace
    };
    let state = State::default();
    let mut longest = 0f32;
    for op in [
        ThemeMode,
        WakeTarget,
        MotionSpeed,
        SampleInterval,
        Scope,
        LogLevel,
        Module,
        OsdStyle,
        OsdSize,
        OsdPosition,
    ] {
        for label in op.choices(&state).unwrap().0 {
            longest = longest.max(measure(label, 1));
        }
    }
    let action = ["恢复手动备份", "恢复自动备份", "关闭调试日志", "打开发布页"]
        .into_iter()
        .map(|v| measure(v, 1))
        .fold(0f32, f32::max);
    let wide = measure("在 GitHub 提交 Bug", 1).max(measure("选择位置并导出", 1));
    let status = measure("隔离不可用", 0);
    eprintln!(
        "settings DirectWrite DIP: choice={longest}, action={action}, wide={wide}, status={status}"
    );
    for scale in [1., 1.25, 1.5, 2.] {
        let pixels = |n: f32| (n * scale).ceil();
        assert!(pixels(longest) <= pixels(CONTROL_W - 38.));
        assert!(pixels(action) + pixels(24.) <= pixels(CONTROL_W));
        assert!(pixels(wide) + pixels(24.) <= pixels(WIDE_CONTROL_W));
        assert!(pixels(status) <= pixels(CONTROL_W - SWITCH_W - 8.));
    }
}

#[test]
fn r27_settings_align_links_controls_badges_and_switches() {
    let mut s = State {
        candidate: true,
        page: Page::Settings,
        startup_access: StartupAccess::Unconfirmed,
        ..Default::default()
    };
    s.toggles[5] = true;
    s.details.storage = Some(openme_model::service::StorageInfo {
        root: r"D:\OpenMe".into(),
        status: ConfigStatus::Loaded,
        manual: true,
        before: true,
        ticket: 1,
    });
    let end = |r: Box2| r.x + r.w;
    for width in [920., 960., 961., 1180.] {
        for dpi in [96, 120, 144, 192] {
            for compact in [true, false] {
                s.compact = Some(compact);
                let draw = |s: &mut State, page| {
                    s.page = page;
                    Layout::at_dpi(true, width, 850., s, dpi)
                };
                let same = |l: &Layout, actions: &[Action], w: f32| {
                    let first = l.area(actions[0]);
                    for &op in actions {
                        let r = l.area(op);
                        assert_eq!((r.x, r.w), (first.x, w), "{op:?} at {width}/{dpi}");
                        assert!(r.x >= l.body_x && end(r) <= width - 18.);
                    }
                };
                let l = draw(&mut s, Page::Settings);
                same(
                    &l,
                    &[A(ThemeMode), A(WakeTarget), A(MotionSpeed)],
                    CONTROL_W,
                );
                same(
                    &l,
                    &[
                        Action::Go(Page::OsdSettings),
                        A(TrayOpen),
                        Action::Go(Page::MiniLayout),
                    ],
                    LINK_W,
                );
                same(
                    &l,
                    &[Action::Go(Page::Storage), Action::Go(Page::Diagnostics)],
                    LINK_W,
                );
                same(&l, &[Action::RefreshPlans, Action::RepairPlans], CONTROL_W);
                same(&l, &[A(Check), A(Releases), A(ChatGroup)], CONTROL_W);
                assert_eq!(end(l.area(A(Sponsor))) + PAIR_GAP, l.area(A(ChatGroup)).x);
                assert_eq!(end(l.area(A(TrayOpen))), end(l.area(A(ThemeMode))));
                let badge = text_rect(&l, "状态未知");
                assert_eq!((badge.x, badge.w), (l.area(A(SampleInterval)).x, CONTROL_W));
                let plan = l.area(Action::PowerPlans);
                assert_eq!(plan.w, CONTROL_W);
                assert_eq!(end(plan), end(l.area(Action::RefreshPlans)));
                assert!(end(text_rect(&l, "当前方案")) <= plan.x);
                let choice = l.area(A(ThemeMode));
                let label = text_rect(
                    &l,
                    ThemeMode.choices(&s).unwrap().0[s.details.options.panel.theme as usize],
                );
                let arrow = l
                    .cmd
                    .iter()
                    .find_map(|c| match c {
                        Cmd::Icon(r, key)
                            if key.starts_with("utility-chevron")
                                && r.y >= choice.y
                                && r.y < choice.y + choice.h
                                && r.x >= choice.x
                                && r.x < end(choice) =>
                        {
                            Some(*r)
                        }
                        _ => None,
                    })
                    .unwrap();
                assert!(
                    label.x >= choice.x + 8.
                        && end(label) + 4. <= arrow.x
                        && end(arrow) <= end(choice) - 8.
                );
                s.candidate = false;
                let isolated = draw(&mut s, Page::Settings);
                let hint = text_rect(&isolated, "隔离不可用");
                assert_eq!(
                    end(hint) + 8. + SWITCH_W,
                    end(isolated.area(A(SampleInterval)))
                );
                assert_eq!(
                    end(isolated.area(A(TrayLive))) - 2.,
                    end(isolated.area(A(SampleInterval)))
                );
                s.candidate = true;
                let l = draw(&mut s, Page::Diagnostics);
                same(
                    &l,
                    &[A(Scope), A(LogLevel), A(Module), A(StopLog)],
                    CONTROL_W,
                );
                same(&l, &[A(Report), A(Feedback)], WIDE_CONTROL_W);
                let l = draw(&mut s, Page::Storage);
                same(
                    &l,
                    &[
                        A(ReloadStorage),
                        A(StoragePath),
                        A(Manage(DataAction::Backup)),
                        A(Manage(DataAction::RestoreBefore)),
                        A(Manage(DataAction::RestoreManual)),
                        A(Manage(DataAction::Reset)),
                    ],
                    CONTROL_W,
                );
                let l = draw(&mut s, Page::OsdSettings);
                same(&l, &[A(OsdStyle), A(OsdPosition), A(OsdSize)], CONTROL_W);
                let preview = l.area(A(TestOsd));
                assert_eq!(preview.w, CONTROL_W);
                assert_eq!(end(preview), width - 24. - 18.);
                assert!(text_rect(&l, "效果预览").x + 4. * 16. + 8. <= preview.x);
            }
        }
    }
}

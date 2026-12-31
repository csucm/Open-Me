use super::*;

#[test]
fn r34_notice_centers_on_the_visible_body() {
    for (full, w, compact, left) in [
        (false, MINI.0, false, 0.),
        (true, 920., true, 64.),
        (true, 1180., false, 156.),
        (true, 1280., false, 174.),
    ] {
        let s = State {
            compact: Some(compact),
            notice: Some("限充写入未确认，请检查当前上限"),
            ..Default::default()
        };
        for dpi in [96, 144, 192] {
            let layout = Layout::at_dpi(full, w, 850., &s, dpi);
            let i = layout
                .cmd
                .iter()
                .position(
                    |cmd| matches!(cmd, Cmd::Text(_, t, _, _, 1) if Some(t.as_str()) == s.notice),
                )
                .unwrap();
            let [Cmd::Panel(panel, ..), Cmd::Text(text, ..)] = &layout.cmd[i - 1..=i] else {
                panic!("notice panel and caption")
            };
            for r in [panel, text] {
                assert_eq!(r.x + r.w / 2., (w + left) / 2.);
                assert_eq!(r.y, layout.height - 55. - layout.footer);
            }
        }
    }
}

#[test]
fn r34_mini_restart_title_fits_beside_live_gpu_values() {
    let factory: IDWriteFactory =
        unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap() };
    let fonts = unsafe { Fonts::new(&factory).unwrap() };
    let mut s = State {
        candidate: true,
        ..Default::default()
    };
    s.details.hardware = openme_model::service::HardwareControl::Active;
    s.details.fans = openme_model::FanTopology::Dual;
    s.switching.status = openme_model::GpuStatus::Ready;
    s.mini.effective.top = vec![openme_model::mini::MiniCard::Gpu];
    for (run, target) in [(0, 1), (0, 2), (1, 0), (1, 2), (2, 0), (2, 1)] {
        s.details.prefs.running_gpu = run;
        s.gpu = target;
        let label = format!("{} → {} · 待重启", GPU[run], GPU[target]);
        for (w, dpi) in [(360., 96), (MINI.0, 120), (MINI.0, 144), (MINI.0, 192)] {
            s.readings = Readings::default();
            let mut layout = Layout::at_dpi(false, w, MINI.1, &s, dpi);
            s.readings.temp[1] = Some(100);
            s.readings.rpm[1] = Some(12345);
            let damage = layout.refresh_live(&s);
            let title = layout
                .cmd
                .iter()
                .find(|cmd| matches!(cmd, Cmd::Text(_, t, ..) if t == &label))
                .unwrap();
            let &(slot, _) = layout
                .live
                .iter()
                .find(|(_, f)| matches!(f, Field::Mini(1) | Field::Rpm(1, _)))
                .unwrap();
            let mut end = 0.;
            for cmd in [title, &layout.cmd[slot]] {
                let Cmd::Text(r, text, font, _, align) = cmd else {
                    panic!("GPU text")
                };
                let mut metrics = DWRITE_TEXT_METRICS::default();
                unsafe {
                    factory
                        .CreateTextLayout(
                            &text.encode_utf16().collect::<Vec<_>>(),
                            &fonts.0[*font],
                            1024.,
                            r.h,
                        )
                        .unwrap()
                        .GetMetrics(&mut metrics)
                        .unwrap();
                }
                assert!(
                    metrics.width.ceil() <= r.w,
                    "{text} {} > {}",
                    metrics.width,
                    r.w
                );
                if *align == 0 {
                    end = r.x + r.w;
                } else {
                    assert!(end > 0. && end + 6. <= r.x && text.contains("12345 RPM"));
                    assert!(run == 0 || text.contains("100°C"));
                }
            }
            assert!(!damage.0.is_empty());
            assert!(damage
                .0
                .iter()
                .all(|r| r.left as f32 >= end * dpi as f32 / 96.));
        }
    }
}

#[test]
fn turbo_icon_uses_only_confirmed_native_state() {
    use openme_model::{service::HardwareControl, TurboSubmode::*, TurboSubmodeState};
    let initial = || State {
        candidate: true,
        core_connected: true,
        mode: 2,
        integrated: false,
        turbo_submode: TurboSubmodeState {
            supported: true,
            variant_changed: false,
            active: Some(High),
            saved: Some(Silent),
            pending: false,
        },
        ..Default::default()
    };
    let mut s = initial();
    s.details.hardware = HardwareControl::Active;
    for (variant, tag) in [(High, "high"), (Silent, "silent")] {
        s.turbo_submode.active = Some(variant);
        for (dark, contrast, theme) in [
            (true, false, "dark"),
            (false, false, "light"),
            (true, true, "mask"),
        ] {
            s.dark = dark;
            s.contrast = contrast;
            for (full, (w, h), size) in [(false, MINI, 28.), (true, FULL, 24.)] {
                let layout = Layout::new(full, w, h, &s);
                let key = format!("mode-performance-{tag}-{theme}-compact");
                assert!(
                    layout.cmd.iter().any(|cmd| matches!(cmd, Cmd::Icon(r, name)
                    if *name == key && r.w == size && r.h == size)),
                    "{key} full={full}"
                );
                assert!(layout
                    .cmd
                    .iter()
                    .any(|cmd| matches!(cmd, Cmd::Text(_, t, ..) if t == "狂暴")));
                assert!(layout
                    .cmd
                    .iter()
                    .any(|cmd| matches!(cmd, Cmd::Text(_, t, ..) if t.contains(variant.label()))));
            }
        }
    }
    for case in 0..10 {
        let mut other = initial();
        other.details.hardware = HardwareControl::Active;
        match case {
            0 => other.turbo_submode.active = None,
            1 => other.turbo_submode.supported = false,
            2 => other.turbo_submode.pending = true,
            3 => other.mode_pending = true,
            4 => other.mode = 1,
            5 => other.details.hardware = HardwareControl::Released,
            6 => other.core_connected = false,
            7 => other.declarative = true,
            8 => other.integrated = true,
            _ => {
                other.custom = true;
                other.mode = 3;
                other.custom_targets.matched_name = Some("静音狂暴".into());
            }
        }
        assert_eq!(other.confirmed_turbo(), None);
        let l = Layout::new(false, MINI.0, MINI.1, &other);
        assert!(!l.cmd.iter().any(|c| matches!(c, Cmd::Icon(_, k) if
            k.starts_with("mode-performance-high-") || k.starts_with("mode-performance-silent-"))));
    }
}

#[test]
fn r28_turbo_chevron_has_its_own_hit_target_and_anchored_rows() {
    use crate::controls::Flyout;
    let mut s = State {
        candidate: true,
        native_modes: true,
        custom_slot: true,
        core_connected: true,
        mode: 1,
        integrated: false,
        switching: openme_model::GpuSwitch::simulated(0),
        ..Default::default()
    };
    s.details.hardware = openme_model::service::HardwareControl::Active;
    s.details.fans = openme_model::FanTopology::Dual;
    for custom in [false, true] {
        s.custom = custom;
        for dpi in [96, 120, 144, 192] {
            for (full, (w, h)) in [(false, MINI), (true, FULL)] {
                s.turbo_submode.supported = false;
                let original = Layout::at_dpi(full, w, h, &s, dpi);
                assert_eq!(original.area(Action::TurboMenu).w, 0.);
                s.turbo_submode.supported = true;
                let layout = Layout::at_dpi(full, w, h, &s, dpi);
                let main = layout.area(Action::Mode(2));
                assert_eq!(main.w, original.area(Action::Mode(2)).w);
                let corner = layout.area(Action::TurboMenu);
                assert_eq!((corner.w, corner.h), (23., 23.));
                assert_eq!((corner.x, corner.y), (main.x + main.w - 24., main.y + 1.));
                assert_eq!(
                    layout.hit(corner.x + 1., corner.y + 1.),
                    Some(Action::TurboMenu)
                );
                assert_eq!(
                    layout.hit(corner.x - 1., corner.y + 1.),
                    Some(Action::Mode(2))
                );
                let fly = Flyout::new(Action::TurboMenu, &["高能狂暴", "静音狂暴"], 0);
                let r = fly.bounds(&layout);
                assert_eq!((r.w, r.h), (144., 74.));
                assert!(r.y >= 36. && r.y + r.h <= h - 6.);
                assert!(r.y >= main.y + main.h + 4. || r.y + r.h <= main.y - 4.);
                for i in 0..2 {
                    let item = fly.row(&layout, i);
                    assert_eq!(fly.at(&layout, item.x + 1., item.y + 1.), Some(i));
                }
            }
        }
    }
}

fn mini_texts(s: &State) -> Vec<String> {
    Layout::new(false, 386., 695., s)
        .cmd
        .into_iter()
        .filter_map(|c| match c {
            Cmd::Text(_, text, ..) => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn mini_footer_uses_machine_number_and_safe_fallbacks() {
    let mut s = State {
        candidate: true,
        machine_model: "GM6IQ0C".into(),
        ..Default::default()
    };
    let texts = mini_texts(&s);
    assert!(texts.iter().any(|text| text == "GM6IQ0C"));
    s.page = Page::MiniLayout;
    let preview = Layout::new(true, 1180., 850., &s);
    assert!(preview
        .cmd
        .iter()
        .any(|c| matches!(c, Cmd::Text(_, t, ..) if t == "GM6IQ0C")));

    s.machine_model.clear();
    let texts = mini_texts(&s);
    assert!(texts.iter().any(|text| text == "机型待读取"));

    s.mini.source = openme_model::mini::MiniSource::Fallback {
        reason: openme_model::mini::LayoutIssue::Malformed,
        source_version: None,
    };
    let texts = mini_texts(&s);
    assert!(texts
        .iter()
        .any(|text| text == "布局无法识别 · 已使用默认布局"));

    s.candidate = false;
    s.mini.source = openme_model::mini::MiniSource::Default;
    let capability = s.capability().to_owned();
    let texts = mini_texts(&s);
    assert!(texts.iter().any(|text| text == &capability));
}

#[test]
fn connection_label_reflects_core_session_and_hardware_takeover() {
    use openme_model::service::HardwareControl::{Active, Released, Unavailable};
    let mut s = State {
        candidate: true,
        page: Page::Settings,
        ..Default::default()
    };
    for (connected, hardware, full, mini) in [
        (true, Active, "● 已连接核心", "● 已连接"),
        (true, Released, "● 未接管硬件", "● 未接管"),
        (true, Active, "● 已连接核心", "● 已连接"),
        (true, Unavailable, "● 未接管硬件", "● 未接管"),
        (false, Active, "● 未连接核心", "● 未连接"),
    ] {
        s.core_connected = connected;
        s.details.hardware = hardware;
        let layout = Layout::new(true, 1180., 850., &s);
        let sidebar = layout.cmd.iter().filter_map(|c| match c {
            Cmd::Text(r, t, ..) if r.x < layout.body_x && t.starts_with('●') => Some(t.as_str()),
            _ => None,
        });
        assert!(sidebar.eq([full]), "{connected} {hardware:?}");
        assert!(mini_texts(&s).iter().any(|t| t == mini));
    }
}

#[test]
fn candidate_custom_is_an_explicit_ui_action() {
    let s = State {
        candidate: true,
        native_modes: true,
        custom_slot: true,
        ..Default::default()
    };
    assert!(s.interactive(Action::Mode(3)));
    assert!(!s.interactive(Action::Mode(4)));
    assert!(
        s.interactive(Action::Mode(2))
            && !s.interactive(Action::Gpu(0))
            && !s.interactive(Action::Apply)
    );
    assert!(s.interactive(Action::Close));
}

#[test]
fn r31_gpu_current_line_stays_anchored_when_the_target_changes() {
    let mut s = State {
        candidate: true,
        page: Page::Display,
        ..Default::default()
    };
    s.details.hardware = openme_model::service::HardwareControl::Active;
    s.switching.writable = 7;
    let factory: IDWriteFactory =
        unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap() };
    let fonts = unsafe { Fonts::new(&factory).unwrap() };
    for dpi in [96, 120, 144, 168, 192] {
        for compact in [false, true] {
            s.compact = Some(compact);
            let mut anchor = None;
            for run in 0..3 {
                s.details.prefs.running_gpu = run;
                for target in 0..3 {
                    s.gpu = target;
                    let l = Layout::at_dpi(true, 1180., 850., &s, dpi);
                    let label = format!("当前运行：{}", GPU[run]);
                    let (r, text) = l
                        .cmd
                        .iter()
                        .find_map(|cmd| match cmd {
                            Cmd::Text(r, t, 0, _, 0) if t == &label => Some((r, t)),
                            _ => None,
                        })
                        .unwrap();
                    let mut metrics = DWRITE_TEXT_METRICS::default();
                    unsafe {
                        factory
                            .CreateTextLayout(
                                &text.encode_utf16().collect::<Vec<_>>(),
                                &fonts.0[0],
                                r.w,
                                r.h,
                            )
                            .unwrap()
                            .GetMetrics(&mut metrics)
                            .unwrap();
                    }
                    assert!(metrics.width <= r.w);
                    let xy = (r.x + metrics.left, r.y + metrics.top, r.w, r.h);
                    assert_eq!(*anchor.get_or_insert(xy), xy);
                    let (_, _, spoken) = l
                        .descriptions
                        .iter()
                        .find(|(key, _, _)| *key == "gpu/status")
                        .unwrap();
                    assert!(spoken.starts_with(&label));
                    assert_eq!(spoken.contains("待重启"), target != run);
                    if target != run {
                        let expected = format!("·  目标：{}  ·  待重启", GPU[target]);
                        assert!(spoken.ends_with(&expected));
                        assert!(l.cmd.iter().any(|cmd| matches!(cmd,
                            Cmd::Text(note, t, 0, _, 0) if t == &expected
                                && note.x >= r.x + r.w && note.y == r.y)));
                    }
                }
            }
        }
    }
}

#[test]
fn r31_gpu_targets_follow_hardware_on_both_surfaces() {
    use openme_model::{GpuSwitch, IgpuLock, MODE_UNKNOWN};
    let mut s = State {
        candidate: true,
        page: Page::Display,
        mode: MODE_UNKNOWN,
        mode_pending: true,
        gpu: 1,
        ..Default::default()
    };
    s.details.prefs.running_gpu = 1;
    s.details.hardware = openme_model::service::HardwareControl::Active;
    for compact in [false, true] {
        s.compact = Some(compact);
        for (full, width) in [
            (true, 920.),
            (true, 1180.),
            (true, 1540.),
            (false, 386.),
            (false, 361.),
        ] {
            for caps in [
                GpuSwitch {
                    writable: 6,
                    igpu_lock: IgpuLock::Hard,
                    ..Default::default()
                },
                GpuSwitch::soft(false, true),
                GpuSwitch::soft(true, true),
                GpuSwitch {
                    writable: 7,
                    paths: GpuSwitch::HYBRID,
                    ..Default::default()
                },
            ] {
                s.switching = caps;
                let l = Layout::new(full, width, 850., &s);
                let cards: Vec<_> = l
                    .actions
                    .iter()
                    .filter_map(|(a, r)| match a {
                        Action::Gpu(i) => Some((*i, *r)),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    cards.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
                    if caps.writable == 7 {
                        vec![0, 1, 2]
                    } else {
                        vec![1, 2]
                    }
                );
                for &(i, r) in &cards {
                    assert_eq!(l.hit(r.x + r.w / 2., r.y + r.h / 2.), Some(Action::Gpu(i)));
                }
                let hard = caps.igpu_lock == IgpuLock::Hard;
                assert_eq!(
                    l.cmd.iter().any(
                        |cmd| matches!(cmd,Cmd::Icon(_,name) if name.starts_with("gpu-integrated"))
                    ),
                    !hard
                );
                if hard {
                    let (a, b) = (cards[0].1, cards[1].1);
                    let center = if full {
                        (l.body_x + l.width) / 2.
                    } else {
                        l.width / 2.
                    };
                    assert!(
                        ((a.x + b.x + b.w) / 2. - center).abs() < 0.01,
                        "{width} {compact} {full} {center} {} {}",
                        a.x,
                        b.x + b.w
                    );
                    assert!(a.x + a.w < b.x && a.w == b.w);
                    if full {
                        assert!(a.w >= 264.);
                    }
                    assert!(!l
                        .descriptions
                        .iter()
                        .any(|(key, _, _)| *key == "gpu/locked-i"));
                }
                if full {
                    for (action, lock) in [
                        (Action::IgpuOpen, IgpuLock::SoftLocked),
                        (Action::IgpuRelock, IgpuLock::SoftUnlocked),
                    ] {
                        assert_eq!(
                            l.actions.iter().any(|(a, _)| *a == action),
                            caps.igpu_lock == lock
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn unavailable_monitor_controls_keep_geometry_without_actions() {
    for full in [false, true] {
        for (dark, contrast) in [(false, false), (true, false), (true, true)] {
            let s = State {
                candidate: true,
                page: Page::Display,
                hz: 0,
                low: false,
                value: -1,
                dark,
                contrast,
                ..Default::default()
            };
            let l = Layout::new(
                full,
                if full { 1180. } else { 386. },
                if full { 850. } else { 695. },
                &s,
            );
            assert!(!l.actions.iter().any(|(a, _)| matches!(
                a,
                Action::Slider | Action::Preset(_) | Action::ChangeRate | Action::LowRefresh
            )));
            for &label in if full {
                &["25%", "60%", "100%", "10 %", "100 %", "—"][..]
            } else {
                &["暗光25%", "室内60%", "户外100%", "拔电低刷", "不可用"][..]
            } {
                assert!(
                    l.cmd
                        .iter()
                        .any(|c| matches!(c,Cmd::Text(_,t,..) if t==label)),
                    "{full} {label}"
                );
            }
            assert!(l
                .cmd
                .iter()
                .any(|c| matches!(c,Cmd::Panel(r,8.,_,None) if r.w==16. && r.h==16.)));
            if full {
                assert!(l
                    .cmd
                    .iter()
                    .any(|c| matches!(c,Cmd::Panel(r,12.,_,Some(_)) if r.w==40. && r.h==23.)));
            }
        }
    }
}

#[test]
fn q56_full_brightness_preview_matches_rebuilt_control() {
    let mut s = State::default();
    s.page = Page::Display;
    s.candidate = true;
    s.value = 53;
    s.hover = Some(Action::Slider);
    for dpi in [96, 144] {
        let build = |s: &State| Layout::at_dpi(true, 1100., 860., s, dpi);
        let mut l = build(&s);
        let bar = l.area(Action::Slider);
        assert!(bar.w > 20.);
        for value in [10, 67, 100, 11] {
            let x = bar.x + 10. + (bar.w - 20.) * BRIGHTNESS_RANGE.ratio(value);
            assert_eq!(l.brightness_at(x), Some(value));
            let dirty = l.preview_brightness(value).unwrap();
            assert!(dirty.contains(x, bar.y + bar.h / 2.));
            s.value = value;
            let reference = build(&s);
            let parts = |l: &Layout| {
                let (a, b) = l.brightness_parts.unwrap();
                let Cmd::Panel(fill, ..) = l.cmd[a] else {
                    panic!()
                };
                let Cmd::Panel(thumb, ..) = l.cmd[b] else {
                    panic!()
                };
                let Cmd::Text(_, ref text, ..) = l.cmd[l.brightness_text.unwrap()] else {
                    panic!()
                };
                (fill.w, thumb.x, text.clone())
            };
            assert_eq!(parts(&l), parts(&reference));
        }
        assert!(l.preview_brightness(9).is_none());
        assert!(Layout::new(false, 360., 760., &s)
            .preview_brightness(60)
            .is_none());
    }
}

#[test]
fn mini_brightness_presets_and_thumb_have_balanced_clearance() {
    assert_eq!(MINI, (386., 695.));
    for dpi in [96, 120, 144, 192] {
        for (dark, contrast) in [(false, false), (true, false), (true, true)] {
            for value in [-1, 100] {
                let s = State {
                    candidate: true,
                    dark,
                    contrast,
                    value,
                    ..Default::default()
                };
                let l = Layout::at_dpi(false, MINI.0, MINI.1, &s, dpi);
                let text = |name: &str| {
                    l.cmd
                        .iter()
                        .find_map(|cmd| match cmd {
                            Cmd::Text(r, t, ..) if t == name => Some(*r),
                            _ => None,
                        })
                        .unwrap()
                };
                let title = text(if value == 100 {
                    "屏幕亮度：100%"
                } else {
                    "屏幕亮度：—"
                });
                let top = title.y - 8.;
                let mut right = title.x + title.w;
                for name in ["暗光25%", "室内60%", "户外100%"] {
                    let r = text(name);
                    assert!(r.x >= right + 4. && r.w >= 64. && r.h == 24. && r.y == title.y);
                    right = r.x + r.w;
                }
                assert!(right <= MINI.0 - 20.);
                let thumb = l
                    .cmd
                    .iter()
                    .find_map(|cmd| match cmd {
                        Cmd::Panel(r, 8., _, None)
                            if r.w == 16. && r.h == 16. && r.y > title.y && r.y < top + 68. =>
                        {
                            Some(*r)
                        }
                        _ => None,
                    })
                    .unwrap();
                assert!(
                    thumb.y - (title.y + title.h) >= 8. && top + 68. - (thumb.y + thumb.h) >= 7.
                );
                assert_eq!(
                    l.actions.iter().any(|(a, _)| *a == Action::Slider),
                    value == 100
                );
            }
        }
    }
}

#[test]
fn mode_focus_follows_button_corners() {
    for focus in [Action::Mode(1), Action::Gpu(1)] {
        for contrast in [true, false] {
            let s = State {
                keyboard: true,
                focus,
                contrast,
                ..Default::default()
            };
            let l = Layout::new(false, MINI.0, MINI.1, &s);
            let area = l.area(focus);
            assert!(area.w > 0.);
            assert!(l
                .cmd
                .iter()
                .any(|c| matches!(c,Cmd::Panel(r,9.,_,_) if r.x==area.x && r.y==area.y)));
            assert!(
                matches!(l.cmd.last(),Some(Cmd::Stroke(r,rad,_,_,_)) if r.x+rad==area.x+9. && r.y+rad==area.y+9.)
            );
        }
    }
}

#[test]
fn retained_hover_matches_fresh_panels_without_layout_or_grid() {
    let mut s = State::default();
    let mut l = Layout::at_dpi(true, 1180., 850., &s, 144);
    for hover in [
        Some(Action::Nav(1)),
        Some(Action::Nav(2)),
        Some(Action::Mode(0)),
        None,
    ] {
        let before = layout_counts();
        assert!(l.patch_hover(hover));
        assert_eq!(before, layout_counts());
        assert!(l.take_hover_region().is_some());
        s.hover = hover;
        let fresh = Layout::at_dpi(true, 1180., 850., &s, 144);
        for &(_, i, ..) in &l.fills {
            let (Cmd::Panel(r, _, fill, _), Cmd::Panel(_, _, expected, _)) =
                (&l.cmd[i], &fresh.cmd[i])
            else {
                panic!()
            };
            assert_eq!(fill, expected);
            assert_eq!(l.hit(r.x + 5., r.y + 5.), fresh.hit(r.x + 5., r.y + 5.));
        }
    }
    assert!(!l.patch_hover(Some(Action::Close)));
}

#[test]
fn h5_root_clear_tracks_surface_across_overlays_and_theme_changes() {
    use openme_model::{
        plugin_package::{static_theme, ThemeColor, STATIC_SURFACES},
        plugins::{PluginEdit, PluginId},
    };
    let colors = STATIC_SURFACES
        .into_iter()
        .enumerate()
        .flat_map(|(i, surface)| {
            [("light", 0xfafaf0), ("dark", 0x101010)].map(|(mode, base)| ThemeColor {
                surface: surface.into(),
                mode: mode.into(),
                token: "background".into(),
                value: format!("{:06x}", base + i),
            })
        })
        .collect::<Vec<_>>();
    let theme = static_theme(
        "ocean",
        &"A".repeat(64),
        &["ui.theme".into()],
        "",
        "",
        false,
        &colors,
    )
    .unwrap();
    for full in [false, true] {
        let layout =
            |s: &State| Layout::at_dpi(full, if full { 1180. } else { 386. }, 695., s, 144);
        let mut s = State {
            candidate: true,
            ..Default::default()
        };
        s.details.active_theme = Some(theme.clone());
        for (dark, base) in [(false, 0xfafaf0), (true, 0x101010)] {
            s.dark = dark;
            for i in 0..4 {
                assert_eq!(s.palette_for(i).bg, base + i as u32);
            }
            let bg = base + u32::from(!full);
            assert_eq!(layout(&s).clear_bg, bg);
            s.menu = Some(Flyout::new(Action::ChangeLimit, &["60%", "80%"], 1));
            assert_eq!(layout(&s).clear_bg, bg);
            s.open_prompt(openme_model::CustomPrompt::First);
            let modal = layout(&s);
            assert!(modal.area(Action::ResolveCustom(false)).w > 0.);
            assert_eq!(modal.clear_bg, bg);
            s.prompt = None;
            s.contrast = true;
            assert_eq!(layout(&s).clear_bg, Palette::new(dark, true).bg);
            s.contrast = false;
        }
        s.details.active_theme = None;
        let builtin = Palette::new(s.dark, false).bg;
        assert_eq!(layout(&s).clear_bg, builtin);
        let mut tiles = TileOrder::default();
        let id = PluginId::Mint;
        let plugins = &mut s.details.plugins;
        plugins
            .edit(PluginEdit::Enable(id, true), &mut tiles)
            .unwrap();
        plugins
            .edit(PluginEdit::Grant(id, true), &mut tiles)
            .unwrap();
        let lease = plugins.lease(id, 1, 1).unwrap();
        plugins
            .edit(PluginEdit::ApplyTheme(lease), &mut tiles)
            .unwrap();
        assert_eq!(s.palette().accent, id.colors(s.dark).unwrap().0);
        assert_eq!(layout(&s).clear_bg, builtin);
    }
}

#[test]
fn q74d_rate_layout_and_mouse_pages() {
    for dpi in [96, 144, 192] {
        for (full, w, h) in [
            (true, 920., 600.),
            (true, 1180., 850.),
            (false, 386., 156.),
            (false, 386., 695.),
        ] {
            let mut s = State {
                candidate: true,
                hz: 240,
                rates: vec![
                    24, 30, 40, 48, 50, 59, 60, 72, 75, 90, 100, 120, 144, 165, 200, 240,
                ],
                contrast: dpi == 192,
                ..Default::default()
            };
            let l = Layout::at_dpi(full, w, h, &s, dpi);
            let mut menu = Flyout::new(Action::ChangeRate, &["Hz"; 16], 15);
            menu.fit_rates(h);
            assert!(menu.row(&l, 15).h >= 24.);
            assert_eq!(menu.row(&l, 0).h, 0.);
            let mut seen = vec![];
            for page in menu.rate_pages() {
                let (r, _, _) = menu.page_info(&l, page);
                assert_eq!(menu.at(&l, r.x + 1., r.y + 1.), Some(page));
                assert!(menu.turn_rate_page(page));
                for i in 0..16 {
                    let rect = menu.row(&l, i);
                    if rect.h > 0. {
                        assert!(rect.y >= 32. && rect.y + rect.h <= h && rect.h >= 24.);
                        assert_eq!(menu.at(&l, rect.x + 1., rect.y + 1.), Some(i));
                        seen.push(i);
                    }
                }
            }
            assert_eq!(seen, (0..16).collect::<Vec<_>>());
            menu.rate_edge(false);
            assert_eq!(menu.cursor, Some(0));
            menu.step(-1);
            assert_eq!(menu.cursor, Some(15));
            menu.step(1);
            assert_eq!(menu.cursor, Some(0));
            menu.rate_edge(true);
            assert!(menu.row(&l, 15).h > 0.);
            s.menu = Some(menu);
            assert!(s.blocks_wheel());
            Layout::at_dpi(full, w, h, &s, dpi);
        }
    }
}
#[test]
fn q74d_all_entries_reflect_real_rates() {
    for (full, page, w) in [
        (true, Page::Display, 920.),
        (true, State::default().page, 1180.),
        (false, Page::Display, 386.),
    ] {
        for (hz, list, enabled, lower) in [
            (144, vec![60, 144], true, true),
            (60, vec![60, 120], true, false),
            (120, vec![120], false, false),
            (144, vec![60, 120], false, false),
            (0, vec![], false, false),
        ] {
            let mut s = State {
                candidate: true,
                page,
                hz,
                rates: list,
                low: false,
                ..Default::default()
            };
            let l = Layout::new(full, w, 850., &s);
            assert_eq!(
                l.area(Action::ChangeRate).w > 0.,
                enabled,
                "{full} {w} {hz}"
            );
            assert_eq!(l.area(Action::LowRefresh).w > 0., lower);
            if enabled {
                let rate = l.area(Action::ChangeRate);
                assert!(
                    l.cmd.iter().any(|c| matches!(c, Cmd::Icon(r, name)
                    if name.starts_with("utility-chevron-")
                        && rate.contains(r.x + r.w / 2., r.y + r.h / 2.))),
                    "missing refresh rate chevron: {full} {page:?} {hz}"
                );
            }
            s.details.hardware = openme_model::service::HardwareControl::Released;
            s.low = true;
            let l = Layout::new(full, w, 850., &s);
            assert!(l.area(Action::ChangeRate).w == 0. && l.area(Action::LowRefresh).w > 0.);
        }
    }
}

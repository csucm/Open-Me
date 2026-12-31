use openme_protocol::{Command, Effect, PowerCommand, PANEL};
use openme_ui_core::{
    controls::Flyout,
    view::{Action, State, TuneAction},
};

const SAMPLES: [openme_protocol::LightingSample; 6] = openme_protocol::LightingSample::ALL;

pub fn menu(action: Action, s: &State) -> Option<Flyout> {
    Some(match action {
        #[cfg(feature = "candidate")]
        Action::TurboMenu if s.can_select_turbo() => {
            use openme_protocol::TurboSubmode::*;
            let selected = s.confirmed_turbo().map(|v| usize::from(v == Silent));
            let mut flyout = Flyout::new(
                action,
                &[High.label(), Silent.label()],
                selected.unwrap_or(0),
            );
            flyout.selected = selected;
            flyout.cursor = selected;
            flyout
        }
        Action::PowerPlans if !s.repairing_plans && !s.details.power_unconfirmed => {
            let p = &s.details.power;
            Flyout::new(
                action,
                &p.plans
                    .iter()
                    .map(|plan| plan.name.as_str())
                    .collect::<Vec<_>>(),
                p.plans.iter().position(|id| id.id == p.active_plan)?,
            )
        }
        Action::AddTile => {
            let labels = s
                .draft
                .as_ref()?
                .missing(s.details.plugins.prefs)
                .map(|id| openme_ui_core::view::tile_title(id, s.integrated))
                .collect::<Vec<_>>();
            if labels.is_empty() {
                return None;
            }
            let mut menu = Flyout::new(action, &labels, 0);
            menu.selected = None;
            menu
        }
        Action::Tuning(TuneAction::Presets) => {
            let book = &s.details.book;
            let labels = book
                .items
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>();
            let mut menu = Flyout::new(
                action,
                &labels,
                book.items.iter().position(|p| p.id == book.active)?,
            );
            for (i, item) in book.items.iter().enumerate() {
                if !s.tuning_access().allows(item) {
                    menu.disable(i, " · 需开启独显");
                }
            }
            if menu.cursor.is_none() {
                menu.step(1);
            }
            menu
        }
        Action::Tuning(TuneAction::More) => {
            let labels = s
                .details
                .tools(s.tuning_access(), s.candidate)
                .into_iter()
                .map(|row| row.1)
                .collect::<Vec<_>>();
            let mut menu = Flyout::new(action, &labels, 0);
            menu.selected = None;
            menu
        }
        Action::ColorPreset => {
            let color = &s.details.prefs.color;
            let labels = color.ids().map(|id| id.name()).collect::<Vec<_>>();
            let selected = color.ids().position(|id| id == color.selected)?;
            Flyout::new(action, &labels, selected)
        }
        Action::ChangeLimit if s.can_charge() => {
            let mut m = Flyout::new(action, &["60%", "80%", "100%"], s.limit.unwrap_or(0));
            m.selected = s.limit;
            m.cursor = s.limit;
            m
        }
        Action::ChangeRate if s.rate_enabled(action) => {
            let labels: Vec<_> = s.rates.iter().map(|hz| format!("{hz} Hz")).collect();
            Flyout::new(
                action,
                &labels.iter().map(String::as_str).collect::<Vec<_>>(),
                s.rates.binary_search(&s.hz).ok()?,
            )
        }
        Action::LightingExample if s.candidate => return None,
        Action::IccPreset => {
            let entries = &s.details.icc_catalog.as_ref()?.entries;
            let labels = entries.iter().map(|e| e.label.text()).collect::<Vec<_>>();
            if entries.is_empty() {
                return None;
            }
            let selected = entries.iter().position(|e| e.active);
            let mut menu = Flyout::new(
                action,
                &labels.iter().map(String::as_str).collect::<Vec<_>>(),
                selected.unwrap_or(0),
            );
            menu.selected = selected;
            menu
        }
        Action::LightingExample => {
            let mut menu = Flyout::new(
                action,
                &[
                    "四区 RGB",
                    "逐键 RGB · 三灯区",
                    "单区 RGB · 转轴",
                    "白光两档 · 灯条与标志",
                    "无背光 · 标志",
                    "能力未知",
                ],
                0,
            );
            menu.selected = SAMPLES.iter().position(|k| {
                openme_protocol::LightingCapabilities::example(*k).keyboard == s.lighting.keyboard
                    && openme_protocol::LightingCapabilities::example(*k).monochrome
                        == s.lighting.monochrome
            });
            menu.cursor = Some(menu.selected.unwrap_or(0));
            menu
        }
        Action::Rgb(0) if s.lighting.rgb() && !s.lighting.rainbow() => {
            Flyout::new(action, &["静态单色", "关闭背光"], usize::from(s.light == 0))
        }
        Action::Rgb(0) if s.lighting.rgb() => Flyout::new(
            action,
            &["静态单色", "彩虹循环", "关闭背光"],
            if s.light == 0 {
                2
            } else {
                usize::from(s.rainbow)
            },
        ),
        Action::Rgb(1) if s.lighting.rgb() && (!s.rainbow || s.light == 0) => {
            Flyout::colors(s.details.prefs.custom_rgb.is_none().then_some(s.rgb))
        }
        _ => return None,
    })
}

fn rate(s: &State, target_hz: u16) -> Option<Command> {
    let expected_hz = s.hz;
    (target_hz != expected_hz).then(|| Command::BeginRefresh {
        display: if s.candidate {
            s.panel_id.clone()
        } else {
            PANEL.into()
        },
        expected_hz,
        target_hz,
    })
}

pub fn choice(owner: Action, index: usize, s: &State) -> Option<Command> {
    Some(match owner {
        #[cfg(feature = "candidate")]
        Action::TurboMenu if s.can_select_turbo() => {
            use openme_protocol::TurboSubmode::*;
            Command::TurboSubmode {
                target: *[High, Silent].get(index)?,
                expected: openme_protocol::Revision(s.mode_revision),
            }
        }
        Action::PowerPlans => {
            let p = &s.details.power;
            let plan = p.plans.get(index)?;
            if s.repairing_plans || s.details.power_unconfirmed || plan.id == p.active_plan {
                return None;
            }
            Command::Power(PowerCommand::SelectPowerPlan {
                scheme: plan.id.clone(),
                expected: p.active_plan.clone(),
            })
        }
        Action::ColorPreset => Command::SelectColor(s.details.prefs.color.ids().nth(index)?),
        Action::LightingExample => Command::MockLighting(*SAMPLES.get(index)?),
        Action::Rgb(0) if !s.lighting.rainbow() => {
            Command::Lighting([Effect::Static, Effect::Off].get(index)?.clone())
        }
        Action::Rgb(0) => Command::Lighting(
            [Effect::Static, Effect::Rainbow, Effect::Off]
                .get(index)?
                .clone(),
        ),
        Action::Rgb(1) => Command::Color(index),
        Action::ChangeLimit if s.can_charge() => Command::Battery(*[60, 80, 100].get(index)?),
        Action::ChangeRate if s.rate_enabled(owner) => rate(s, *s.rates.get(index)?)?,
        Action::IccPreset => {
            Command::SelectIcc(s.details.icc_catalog.as_ref()?.entries.get(index)?.id)
        }
        _ => return None,
    })
}

pub fn unlock(s: &mut State, a: Action) -> Option<Command> {
    let confirmed = s.confirming_unlock();
    s.igpu_confirm = None;
    match (s.soft_lock(), a) {
        (Some(false), Action::IgpuOpen) => {
            s.igpu_confirm = Some(s.switching.epoch);
            s.focus = Action::IgpuCancel;
        }
        (Some(false), Action::IgpuConfirm) if confirmed => {
            return Some(Command::SetIgpuUnlock(true))
        }
        (Some(true), Action::IgpuRelock) => return Some(Command::SetIgpuUnlock(false)),
        _ => s.focus = Action::ReadGpu,
    }
    None
}

pub fn command(s: &State, a: Action) -> Option<Command> {
    Some(match a {
        #[cfg(feature = "candidate")]
        Action::Panel(action) if s.mrid && !s.released() && action.valid() => Command::Panel {
            action,
            expected: s.panel_mux,
        },
        Action::Theme => Command::Preference(openme_protocol::Preference::Theme(if s.dark {
            openme_protocol::ThemeChoice::Light
        } else {
            openme_protocol::ThemeChoice::Dark
        })),
        Action::Limit(n) if s.can_charge() => Command::Battery(*[60, 80, 100].get(n)?),
        Action::Mode(3..) if s.candidate => return None,
        Action::Mode(2) if s.mode == 2 && s.turbo_submode.supported => return None,
        Action::Mode(n) => Command::Mode(n),
        Action::Gpu(i) if s.integrated || (s.candidate && !s.switching.candidate_target(i)) => {
            return None
        }
        Action::Gpu(target) => Command::Gpu {
            target,
            expected: s.gpu,
            running: s.details.prefs.running_gpu,
            epoch: s.switching.epoch,
        },
        Action::LowRefresh if s.rate_enabled(a) => Command::LowRefresh(!s.low),
        Action::LowRefresh => return None,
        Action::Preset(v @ 10..=100) if s.brightness_available() => Command::Brightness(v),
        Action::Toggle(n) if s.toggle_caps.get(n) == Some(&true) => Command::Toggle(n),
        Action::ReadGpu => Command::ReadGpu,
        Action::Power(key) => {
            if s.details.power_unconfirmed {
                return None;
            }
            let p = s.details.power.policy(key).filter(|p| p.supported)?;
            Command::Power(PowerCommand::SetPowerPolicy {
                key,
                enabled: p.enabled != Some(true),
                expected: s.details.power.active_plan.clone(),
            })
        }
        Action::RefreshPlans => Command::Power(PowerCommand::ReadPower),
        Action::RestoreIcc => Command::RestoreIcc,
        Action::ReadIcc if s.details.icc_status.stage == openme_protocol::IccStage::Unconfirmed => {
            Command::ReadIcc
        }
        Action::Acm
            if s.details.icc_catalog.is_some()
                && s.details.icc_status.ready()
                && s.details.icc_status.acm.writable() =>
        {
            Command::SetAcm(!s.details.icc_status.acm.enabled)
        }
        Action::Filter => Command::Filter(
            !s.details.prefs.filter && !(s.candidate && s.details.color_unconfirmed),
        ),
        Action::ResetColor => Command::ResetColor(s.details.prefs.color.selected),
        Action::Zone(id, op) if s.details.zone == Some(id) => Command::Zone(id, op),
        Action::ZonePower(id) if s.details.zone == Some(id) => {
            Command::Zone(id, openme_protocol::ZoneEdit::Power(s.zone(id)?.level == 0))
        }
        Action::Lamp if s.lighting.white() => Command::White(if s.light > 0 {
            0
        } else {
            s.details.prefs.last_white_level
        }),
        Action::Lamp if s.lighting.rgb() => Command::Lighting(if s.light > 0 {
            Effect::Off
        } else if s.rainbow {
            Effect::Rainbow
        } else {
            Effect::Static
        }),
        Action::Effect(i) => Command::Lighting(if i == 0 {
            Effect::Static
        } else {
            Effect::Rainbow
        }),
        Action::Swatch(i) => Command::Swatch(i),
        Action::Apply if s.candidate => {
            let sample = s.details.baseline?.sample.ok()?;
            if !s.can_apply_tuning()
                || s.mode_pending
                || !sample.direct_custom(
                    s.mode,
                    s.details.tuning_draft.custom_fans && !sample.missing_factory_tables(),
                )
            {
                return None;
            }
            let t = s
                .tuning_access()
                .merge(s.details.tuning_draft, s.details.prefs.tuning);
            let curve = t.custom_fans && !sample.missing_factory_tables();
            if (curve && !s.fan_curve_writable())
                || sample
                    .check_scope(
                        sample.temperature_writable(),
                        curve,
                        false,
                        s.details.options.battery_performance,
                    )
                    .is_some()
            {
                return None;
            }
            let gpu_power = sample.gpu_request(&t)?;
            if gpu_power == openme_protocol::GpuPower::Keep && t.offsets().is_some() {
                return None;
            }
            Command::ApplyCpuFans {
                active: s.details.book.active.clone(),
                baseline_id: s.details.baseline?.id,
                gpu_power,
                offsets: gpu_power.clock_target(&t),
                pl1: t.values[0].try_into().ok()?,
                pl2: t.values[1].try_into().ok()?,
                pl4: t.values[2].try_into().ok()?,
                thermal: if !sample.temperature_writable() {
                    openme_protocol::CpuThermal::Keep
                } else if t.temp_limit {
                    openme_protocol::CpuThermal::Target(t.values[3].try_into().ok()?)
                } else {
                    openme_protocol::CpuThermal::Factory
                },
                fans: if curve {
                    openme_protocol::CpuFans::Curve(t.fans)
                } else {
                    openme_protocol::CpuFans::KeepFactory
                },
                ramp_smooth: t.smooth,
                ramp_ms: t.values[8].try_into().ok()?,
            }
        }
        Action::Apply if s.can_apply_tuning() => Command::ApplyTuning(
            s.tuning_access()
                .merge(s.details.tuning_draft, s.details.prefs.tuning),
        ),
        _ => return None,
    })
}

pub fn slider(s: &State, a: Action, v: i32) -> Option<Command> {
    match a {
        Action::Knob(openme_ui_core::view::Knob::Color(index)) => Some(Command::Calibrate {
            preset: s.details.prefs.color.selected,
            index,
            value: v,
        }),
        Action::ZoneLevel(id)
            if s.details.zone == Some(id)
                && a.range(s)?.1.valid(v)
                && v != s.zone(id)?.level as i32 =>
        {
            Some(Command::Zone(
                id,
                openme_protocol::ZoneEdit::Level(u8::try_from(v).ok()?),
            ))
        }
        Action::Slider if s.brightness_available() && (10..=100).contains(&v) && v != s.value => {
            Some(Command::Brightness(v))
        }
        Action::Light if v != s.light && s.lighting.max_level().is_some() => {
            Some(if s.lighting.white() {
                Command::White(v)
            } else {
                Command::RgbLevel(v)
            })
        }
        _ => None,
    }
}

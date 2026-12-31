//! Immutable, UI-independent projection. Never stores an HWND or App pointer.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Scalar {
    pub value: i32,
    pub min: i32,
    pub max: i32,
    pub step: i32,
    pub scale: i32,
    pub readonly: bool,
}
impl Scalar {
    pub fn units(self, x: i32) -> f64 {
        x as f64 / self.scale as f64
    }
    pub fn convert(self, v: f64) -> Option<i32> {
        if self.readonly || !v.is_finite() || v < self.units(self.min) || v > self.units(self.max) {
            return None;
        }
        if v == self.units(self.value) {
            return Some(self.value);
        }
        let n = ((v * self.scale as f64 - self.min as f64) / self.step as f64).round() as i32;
        Some(self.min + n.min((self.max - self.min) / self.step) * self.step)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Role {
    Button,
    Disclosure(bool),
    Toggle(Option<bool>),
    Choice(bool),
    Menu(Option<bool>),
    Range(Scalar),
    FocusOnly,
    Scroll {
        offset: i32,
        max: i32,
        viewport: i32,
    },
    Text,
}
impl Role {
    pub fn focusable(self) -> bool {
        !matches!(
            self,
            Self::Text | Self::Scroll { .. } | Self::Range(Scalar { readonly: true, .. })
        )
    }
    pub fn accepts(self, op: Op) -> bool {
        match op {
            Op::Focus => self.focusable(),
            Op::Invoke => matches!(
                self,
                Self::Button
                    | Self::Disclosure(_)
                    | Self::Menu(_)
                    | Self::Choice(_)
                    | Self::Toggle(_)
            ),
            Op::Set(v) => {
                matches!(self, Self::Scroll{max,..} if (0..=max).contains(&v))
                    || matches!(self,Self::Range(r) if !r.readonly && (r.min..=r.max).contains(&v) && (v==r.value || (v-r.min)%r.step==0))
            }
        }
    }
}

fn role(a: Action, s: &State) -> Role {
    use Role::*;
    if let Some((value, openme_model::Range(min, max, step))) = a.range(s) {
        let scale = if matches!(a,Action::Knob(Knob::Color(i)) if i!=0) {
            openme_model::UNIT
        } else {
            1
        };
        return Range(Scalar {
            value: if s.candidate && a == Action::Slider {
                value.clamp(min, max)
            } else {
                value
            },
            min,
            max,
            step,
            scale,
            readonly: min == max,
        });
    }
    match a {
        Action::TurboMenu => Disclosure(s.menu.as_ref().is_some_and(|m| m.owner == a)),
        Action::Plugin(crate::view::PluginControl::Enabled(id)) => {
            Toggle(Some(s.details.plugins.prefs.access(id).enabled))
        }
        Action::Plugin(crate::view::PluginControl::NativeEnabled(i)) => {
            Toggle(s.details.native_catalogue.get(i).map(|item| item.active))
        }
        Action::Service(op) if op.on(&s.details).is_some() => Toggle(op.on(&s.details)),
        Action::Toggle(i) if i < 8 => Toggle(Some(s.toggles[i])),
        Action::LowRefresh => Toggle(Some(s.low)),
        Action::Theme => Toggle(Some(s.dark)),
        Action::Filter => Toggle(Some(s.details.prefs.filter)),
        Action::Acm => Toggle(Some(s.details.icc_status.acm.enabled)),
        Action::ZoneTab(id) => Choice(s.details.zone == id),
        Action::ZonePower(id) => Toggle(s.zone(id).map(|z| z.level > 0)),
        Action::Zone(id, op) => Choice(s.zone(id).is_some_and(|z| {
            z.level > 0
                && match op {
                    openme_model::ZoneEdit::Preset(i) => {
                        !z.cycling && z.custom_rgb.is_none() && z.color == i
                    }
                    openme_model::ZoneEdit::Effect(cycle) => z.cycling == cycle,
                    _ => false,
                }
        })),
        Action::Lamp => Toggle(Some(s.light > 0)),
        Action::TuneOption(k) => Toggle(Some(*k.flag(&mut s.details.tuning_draft.clone()))),
        Action::Power(k) => Toggle(s.details.power.policy(k).and_then(|p| p.enabled)),
        Action::Mode(i) => Choice(!s.mode_pending && s.mode == i),
        Action::Gpu(i) => Choice(s.gpu == i),
        Action::Nav(i) => Choice(s.page.nav() == i),
        Action::Limit(i) => Choice(s.limit == Some(i)),
        Action::Effect(i) => Choice(s.light > 0 && s.rainbow == (i != 0)),
        Action::Swatch(i) => {
            Choice(s.light > 0 && !s.rainbow && s.rgb == i && s.details.prefs.custom_rgb.is_none())
        }
        Action::Tuning(TuneAction::Tab(b)) => Choice(s.details.fan_tab == b),
        Action::Mini(crate::view::MiniAction::Library(quick)) => Choice(
            s.details
                .mini_edit
                .as_ref()
                .is_some_and(|d| d.quick == quick),
        ),
        Action::Move(_) => FocusOnly,
        Action::Pick(p) => s
            .details
            .picker
            .as_ref()
            .and_then(|picker| picker.scalar(p))
            .map_or(FocusOnly, |(value, max)| {
                Range(Scalar {
                    value,
                    min: 0,
                    max,
                    step: 1,
                    scale: 1,
                    readonly: false,
                })
            }),
        Action::Fan(_, 7) => Range(Scalar {
            value: 100,
            min: 0,
            max: 100,
            scale: 1,
            step: 1,
            readonly: true,
        }),
        Action::Slider | Action::Light | Action::Fan(..) | Action::Knob(_) => Text,
        _ => Button,
    }
}
#[derive(Clone)]
pub(super) struct Node {
    pub key: String,
    pub name: String,
    pub live: Option<telemetry::Spoken>,
    pub role: Role,
    pub rect: Box2,
    pub target: Option<Target>,
}
#[derive(Clone)]
pub(super) struct Tree {
    pub readings: Readings,
    pub factory_discrete: bool,
    pub nodes: Vec<Node>,
    pub focus: Option<usize>,
    pub title: String,
    pub modal: bool,
    pub editing: bool,
    pub full: bool,
    pub page: Page,
    pub lease: Lease,
    pub dpi: u32,
    pub bounds: Box2,
}
fn clipped(r: Box2, l: &Layout, caption: bool, overlay: bool) -> Option<Box2> {
    let x = r.x.max(0.);
    let y = r.y.max(if caption { 0. } else { 32. });
    let right = (r.x + r.w).min(l.width);
    let edge = if caption {
        32.
    } else if overlay || r.x < l.body_x {
        l.height
    } else {
        l.height - l.footer
    };
    let bottom = (r.y + r.h).min(edge);
    (right > x && bottom > y).then(|| Box2::new(x, y, right - x, bottom - y))
}
impl Tree {
    pub fn build(l: &Layout, s: &State, lease: Lease, dpi: u32, focused: bool) -> Self {
        let dialog = s.details.data_dialog.as_ref().filter(|_| l.full);
        let tray = l.full && s.details.tray_draft.is_some();
        let menu = s.menu.as_ref().filter(|_| {
            dialog.is_none()
                && !tray
                && s.prompt.is_none()
                && s.trial.is_none()
                && s.native_grant_pending.is_none()
                && s.native_open_failure.is_none()
                && l.ceiling_box.is_none()
        });
        let update = l.full && s.update_dialog.is_some() && s.trial.is_none();
        let modal = update
            || dialog.is_some()
            || tray
            || s.prompt.is_some()
            || s.native_grant_pending.is_some()
            || s.native_open_failure.is_some()
            || s.trial.is_some()
            || l.ceiling_box.is_some()
            || menu.is_some();
        let title = if update {
            format!("Open-Me 版本更新 {}", s.community.version())
        } else if let Some(dialog) = dialog {
            dialog.description()
        } else if tray {
            "托盘内容，设置与退出始终保留，左键继续使用唤醒面板偏好".to_owned()
        } else if s.prompt.is_some() {
            let (reason, detail) = s.prompt_text();
            format!("{reason}，{detail} {}", s.notice.unwrap_or_default())
        } else if let Some(item) = &s.native_grant_pending {
            format!(
                "确认原生主题包授权，{}，{}，SHA-256 {}，权限为 ui.theme",
                item.name, item.version, item.digest
            )
        } else if s.native_open_failure.is_some() {
            "插件目录无法打开，请按提示手动访问路径".into()
        } else if let Some((old, new, left)) = s.trial {
            format!("刷新率试用，{new} Hz，{left} 秒后恢复 {old} Hz")
        } else if l.ceiling_box.is_some() {
            "调整功耗上限".into()
        } else if let Some(m) = menu {
            labels::name(m.owner, s, l.full)
        } else if l.full {
            format!("Open-Me {}", s.page.header().1)
        } else {
            "Open-Me 迷你窗口".into()
        };
        let mut tree = Tree {
            readings: s.readings.clone(),
            factory_discrete: s.factory_discrete(),
            nodes: Vec::new(),
            focus: None,
            title,
            modal,
            editing: s.editing,
            full: l.full,
            page: s.page,
            lease,
            dpi,
            bounds: Box2::new(0., 0., l.width, l.height),
        };
        let mut push = |node: Node, chosen: bool| {
            if tree.nodes.iter().any(|n| n.key == node.key) {
                return;
            }
            if focused && !s.editing && chosen && node.role.focusable() {
                tree.focus = Some(tree.nodes.len())
            }
            tree.nodes.push(node);
        };
        if let Some(m) = menu {
            // Keep the disclosure accessible while the flyout is modal.
            // No other underlying buttons may be invoked through the menu.
            if m.owner == Action::TurboMenu && s.can_select_turbo() {
                if let Some(rect) = clipped(l.area(m.owner), l, false, true) {
                    push(
                        Node {
                            live: None,
                            key: format!("{:?}", m.owner),
                            name: labels::name(m.owner, s, l.full),
                            role: role(m.owner, s),
                            rect,
                            target: Some(Target::Action(m.owner)),
                        },
                        m.cursor.is_none(),
                    );
                }
            }
            for (i, (text, _)) in m.rows.iter().enumerate() {
                let Some(rect) = clipped(m.row(l, i), l, false, true) else {
                    continue;
                };
                push(
                    Node {
                        live: None,
                        key: format!("{:?}/{}:{}", m.owner, i, text),
                        name: text.clone(),
                        role: if m.owner == Action::TurboMenu && m.enabled(i) {
                            Role::Menu(Some(m.selected == Some(i)))
                        } else if m.enabled(i) {
                            Role::Menu(m.selected.map(|sel| sel == i))
                        } else {
                            Role::Text
                        },
                        rect,
                        target: m.enabled(i).then_some(Target::Row(m.owner, i)),
                    },
                    m.cursor == Some(i),
                );
            }
            for i in m.rate_pages() {
                let (rect, page, current) = m.page_info(l, i);
                push(
                    Node {
                        live: None,
                        key: format!("rate-page/{page}"),
                        name: format!("刷新率第 {page} 页"),
                        role: Role::Choice(current),
                        rect,
                        target: Some(Target::Row(m.owner, i)),
                    },
                    m.cursor == Some(i),
                );
            }
            return tree;
        }
        let editor = s.details.numeric.map_or(Action::Rename, Action::Field);
        for &(a, r) in &l.actions {
            if s.editing && a == editor {
                continue;
            }
            if s.trial.is_some() && !a.caption() && !matches!(a, Action::FinishRate(_)) {
                continue;
            }
            let Some(rect) = clipped(r, l, a.caption(), a.footer() || modal) else {
                continue;
            };
            let focus = if s.trial.is_some() && !matches!(s.focus, Action::FinishRate(_)) {
                a == Action::FinishRate(true)
            } else {
                a == s.focus
            };
            push(
                Node {
                    live: None,
                    key: format!("{a:?}"),
                    name: labels::name(a, s, l.full),
                    role: role(a, s),
                    rect,
                    target: Some(Target::Action(a)),
                },
                focus,
            );
        }
        if update {
            for (key, rect, name) in &l.descriptions {
                let (role, target) = match *key {
                    "UpdateNotes" if l.update_scroll.max > 0. => {
                        let max = l.update_scroll.max.ceil() as i32;
                        let offset = s
                            .update_dialog
                            .as_ref()
                            .map_or(0, |d| d.scroll.round() as i32)
                            .clamp(0, max);
                        (
                            Role::Scroll {
                                offset,
                                max,
                                viewport: rect.h.max(1.).round() as i32,
                            },
                            Some(Target::UpdateNotes),
                        )
                    }
                    "UpdateProgress" => (
                        Role::Range(Scalar {
                            value: s.community.percent as i32,
                            min: 0,
                            max: 100,
                            step: 1,
                            scale: 1,
                            readonly: true,
                        }),
                        None,
                    ),
                    _ => (Role::Text, None),
                };
                push(
                    Node {
                        live: None,
                        key: (*key).into(),
                        name: name.clone(),
                        role,
                        rect: *rect,
                        target,
                    },
                    false,
                );
            }
        }
        if !modal {
            for (index, (key, area, name)) in l.descriptions.iter().enumerate() {
                if let Some(rect) = clipped(
                    *area,
                    l,
                    false,
                    matches!(
                        *key,
                        "tuning/gpu-required" | "tuning/status" | "tuning/disclaimer"
                    ),
                ) {
                    push(
                        Node {
                            live: None,
                            key: if *key == "NativePluginInfo" {
                                format!("{key}/{index}")
                            } else {
                                (*key).into()
                            },
                            name: name.clone(),
                            role: Role::Text,
                            rect,
                            target: None,
                        },
                        false,
                    );
                }
            }
            for (f, plot) in l.plots.iter().enumerate() {
                if plot.w <= 0. {
                    continue;
                }
                let a = Action::Fan(f, 7);
                if let Some(rect) = clipped(
                    Box2::new(plot.x + plot.w - 11., plot.y - 11., 22., 22.),
                    l,
                    false,
                    false,
                ) {
                    push(
                        Node {
                            live: None,
                            key: format!("{a:?}"),
                            name: labels::name(a, s, l.full),
                            role: role(a, s),
                            rect,
                            target: None,
                        },
                        false,
                    );
                }
            }
            for (r, field) in l.spoken() {
                if let Some(rect) = clipped(r, l, false, false) {
                    push(
                        Node {
                            live: Some(field),
                            key: field.key(),
                            name: String::new(),
                            role: Role::Text,
                            rect,
                            target: None,
                        },
                        false,
                    );
                }
            }
        }
        tree
    }
    pub fn refresh_live(tree: &mut Arc<Self>, s: &State) -> Option<(Readings, bool)> {
        let discrete = s.factory_discrete();
        if tree.modal || (tree.readings == s.readings && tree.factory_discrete == discrete) {
            return None;
        }
        let tree = Arc::make_mut(tree);
        Some((
            std::mem::replace(&mut tree.readings, s.readings.clone()),
            std::mem::replace(&mut tree.factory_discrete, discrete),
        ))
    }
    pub fn name(&self, index: usize) -> std::borrow::Cow<'_, str> {
        let n = &self.nodes[index];
        match n.live {
            Some(slot) => slot.name(&self.readings, self.factory_discrete).into(),
            None => n.name.as_str().into(),
        }
    }
    pub fn same_scope(&self, other: &Self) -> bool {
        self.lease == other.lease
            && self.full == other.full
            && self.page == other.page
            && self.modal == other.modal
            && self.editing == other.editing
            && self
                .nodes
                .iter()
                .map(|n| &n.key)
                .eq(other.nodes.iter().map(|n| &n.key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn update_notes_scroll_and_progress_stay_in_modal_scope() {
        use windows::Win32::Graphics::DirectWrite::*;
        let mut s = State::default();
        s.candidate = true;
        s.community.key = "0.7.7-hash".into();
        s.community.notes = "更新说明 · emoji 🎉 abc\n".repeat(370);
        s.community.phase = openme_model::service::CommunityPhase::Downloading;
        s.community.percent = 53;
        s.update_dialog = Some(UpdateDialog::new(Action::Service(ServiceAction::Notes)));
        s.focus = Action::Service(ServiceAction::UpdateClose);
        let fonts = unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
            Fonts::new(&factory).unwrap()
        };
        for (dpi, dark, contrast) in [(96, false, false), (144, true, false), (192, true, true)] {
            s.dark = dark;
            s.contrast = contrast;
            unsafe { fonts.measure_update(&mut s, 920., dpi).unwrap() }
            let l = Layout::at_dpi(true, 920., 600., &s, dpi);
            assert!(l.update_scroll.max > 0.);
            let t = Tree::build(&l, &s, (1, 1), dpi, true);
            assert!(t.modal && t.focus.is_some());
            let body = t
                .nodes
                .iter()
                .find(|n| n.target == Some(Target::UpdateNotes))
                .unwrap();
            assert!(body.name.ends_with(&s.community.notes));
            assert!(body.role.accepts(Op::Set(30)) && !body.role.accepts(Op::Set(-1)));
            assert!(t.nodes.iter().any(|n| matches!(
                n.role,
                Role::Range(Scalar {
                    value: 53,
                    readonly: true,
                    ..
                })
            )));
            assert!(!t
                .nodes
                .iter()
                .any(|n| matches!(n.target, Some(Target::Action(Action::Nav(_))))));
        }
    }
    #[test]
    fn turbo_disclosure_and_rows_do_not_select_a_saved_preference() {
        let mut s = State {
            candidate: true,
            core_connected: true,
            integrated: false,
            native_modes: true,
            mode: 1,
            ..Default::default()
        };
        s.details.hardware = openme_model::service::HardwareControl::Active;
        s.turbo_submode.supported = true;
        s.turbo_submode.saved = Some(openme_model::TurboSubmode::Silent);
        let owner = Action::TurboMenu;
        assert_eq!(role(owner, &s), Role::Disclosure(false));
        let mut m = crate::controls::Flyout::new(owner, &["高能狂暴", "静音狂暴"], 0);
        m.cursor = None;
        m.selected = None;
        s.menu = Some(m);
        let l = Layout::new(false, 386., 695., &s);
        let t = Tree::build(&l, &s, (1, 1), 96, true);
        assert_eq!(t.nodes.len(), 3);
        assert_eq!(t.nodes[0].role, Role::Disclosure(true));
        assert_eq!(t.focus, Some(0));
        for n in &t.nodes[1..] {
            assert_eq!(n.role, Role::Menu(Some(false)));
        }
    }
    #[test]
    fn q70_native_theme_dpi_modal_and_high_contrast() {
        use crate::view::PluginControl::*;
        use openme_model::{
            plugin_package::{static_theme, PluginPackageClass, ThemeColor, STATIC_SURFACES},
            NativePluginInfo,
        };
        let mut s = State {
            candidate: true,
            page: Page::Plugins,
            ..Default::default()
        };
        let item = NativePluginInfo {
            plugin_id: "ocean".into(),
            name: "Ocean".into(),
            version: "1.0".into(),
            digest: "A".repeat(64),
            class: PluginPackageClass::StaticTheme,
            active: false,
            enabled: false,
            granted: false,
            description: Some("Blue".into()),
            author: Some("Test".into()),
        };
        s.details.native_catalogue.push(item.clone());
        let mut code = item.clone();
        code.class = PluginPackageClass::CodePackage;
        code.enabled = false;
        code.plugin_id = "code".into();
        s.details.native_catalogue.push(code);
        let colors = STATIC_SURFACES
            .into_iter()
            .enumerate()
            .map(|(i, v)| ThemeColor {
                surface: v.into(),
                mode: "light".into(),
                token: "surface".into(),
                value: format!("fffff{i}"),
            })
            .collect::<Vec<_>>();
        s.details.active_theme = Some(
            static_theme(
                "ocean",
                &item.digest,
                &["ui.theme".into()],
                "",
                "",
                false,
                &colors,
            )
            .unwrap(),
        );
        s.dark = false;
        for i in 0..4 {
            let p = s.palette_for(i);
            assert_eq!(p.card, 0xfffff0 + i as u32);
            assert_eq!(p.input_bg, p.card);
            assert_eq!(p.input_edge, p.accent);
            s.contrast = true;
            let hc = s.palette_for(i);
            assert_eq!(
                (hc.card, hc.input_bg, hc.input_edge, hc.accent),
                (0, 0, 0xffffff, 0xffff00)
            );
            s.contrast = false;
        }
        for (w, h) in [(920., 600.), (1180., 850.)] {
            for dpi in [96, 144, 192] {
                s.native_grant_pending = None;
                let l = Layout::at_dpi(true, w, h, &s, dpi);
                let switch = Action::Plugin(NativeEnabled(0));
                assert_eq!(l.area(switch).w, 44.);
                assert!(matches!(role(switch, &s), Role::Toggle(Some(false))));
                assert_eq!(
                    l.actions
                        .iter()
                        .filter(|(a, _)| matches!(a, Action::Plugin(_)))
                        .count(),
                    3
                );
                assert!(l.area(Action::Plugin(NativeEnabled(1))).w == 0.);
                s.native_grant_pending = Some(item.clone());
                s.focus = Action::Plugin(NativeGrantCancel);
                let l = Layout::at_dpi(true, w, h, &s, dpi);
                let t = Tree::build(&l, &s, (1, 1), dpi, true);
                assert!(t.modal && t.title.contains("ui.theme") && t.title.contains(&item.digest));
                assert_eq!(t.nodes.len(), 2);
                assert!(t.nodes[t.focus.unwrap()].name.contains("取消"));
                assert!(l.hit(10., 100.).is_none());
                for (a, r) in &l.actions {
                    assert_eq!(l.hit(r.x + 1., r.y + 1.), Some(*a));
                }
            }
        }
    }
    #[test]
    fn display_icc_actions_and_hdr_explanation_follow_status() {
        use openme_model::icc::*;
        for (dark, contrast) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut s = State {
                candidate: true,
                page: Page::Display,
                dark,
                contrast,
                ..Default::default()
            };
            s.scroll[1] = 10000.;
            for stage in [
                IccStage::Available,
                IccStage::Applied,
                IccStage::Unconfirmed,
                IccStage::Unavailable,
            ] {
                let hdr = stage == IccStage::Unavailable;
                let ready = matches!(stage, IccStage::Available | IccStage::Applied);
                s.details.icc_status = IccStatus {
                    stage,
                    reason: if hdr { IccReason::Hdr } else { IccReason::None },
                    ..Default::default()
                };
                s.details.icc_catalog = ready.then_some(IccCatalog {
                    revision: 1,
                    panel_key: [1; 32],
                    entries: vec![],
                    scope: IccScope::User,
                    active_id: None,
                    default_id: None,
                });
                let l = Layout::new(true, 920., 600., &s);
                for dpi in [96, 120, 144, 168, 192] {
                    let t = Tree::build(&l, &s, (1, 1), dpi, true);
                    let has = |a| t.nodes.iter().any(|n| n.target == Some(Target::Action(a)));
                    assert_eq!(has(Action::ReadIcc), stage == IccStage::Unconfirmed);
                    assert_eq!(has(Action::Icc), ready);
                    assert_eq!(has(Action::RestoreIcc), stage == IccStage::Applied);
                    assert!(!has(Action::Acm));
                    assert_eq!(
                        t.nodes
                            .iter()
                            .any(|n| n.name.contains("请先在系统设置关闭 HDR")
                                && n.role == Role::Text),
                        hdr
                    );
                }
            }
        }
    }
    #[test]
    fn compact_display_exposes_acm_toggle_only_when_writable() {
        use openme_model::icc::*;
        for (dark, contrast) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut s = State {
                candidate: true,
                page: Page::Display,
                dark,
                contrast,
                ..Default::default()
            };
            s.scroll[1] = 10000.;
            s.details.icc_catalog = Some(IccCatalog {
                revision: 1,
                panel_key: [1; 32],
                entries: vec![],
                scope: IccScope::User,
                active_id: None,
                default_id: None,
            });
            let on = AcmStatus {
                mode: ColorMode::Wcg,
                supported: true,
                setter: true,
                enabled: true,
                limited: false,
            };
            for acm in [
                on,
                AcmStatus {
                    mode: ColorMode::Hdr,
                    ..on
                },
                AcmStatus {
                    limited: true,
                    ..on
                },
                AcmStatus {
                    supported: false,
                    ..on
                },
                AcmStatus {
                    setter: false,
                    ..on
                },
            ] {
                s.details.icc_status = IccStatus {
                    stage: IccStage::Available,
                    scope: IccScope::User,
                    panel_epoch: 1,
                    acm,
                    ..Default::default()
                };
                let l = Layout::new(true, 920., 600., &s);
                for dpi in [96, 120, 144, 168, 192] {
                    let t = Tree::build(&l, &s, (1, 1), dpi, true);
                    let mut nodes = t
                        .nodes
                        .iter()
                        .filter(|n| n.target == Some(Target::Action(Action::Acm)));
                    if acm == on {
                        let n = nodes.next().expect("visible ACM switch");
                        assert_eq!(n.name, "自动管理应用的颜色");
                        assert_eq!(n.role, Role::Toggle(Some(true)));
                    }
                    assert!(nodes.next().is_none());
                }
            }
        }
    }
    #[test]
    fn absent_panel_has_no_accessible_display_edits() {
        let s = State {
            candidate: true,
            page: Page::Display,
            hz: 0,
            value: -1,
            low: false,
            ..Default::default()
        };
        for full in [false, true] {
            assert!(!tree(&s, full).nodes.iter().any(|n| matches!(
                n.target,
                Some(Target::Action(
                    Action::Slider | Action::Preset(_) | Action::ChangeRate | Action::LowRefresh
                ))
            )));
        }
    }
    #[test]
    fn risk_actions_only_on_soft_locked_display_page() {
        use openme_model::{FanTopology, GpuSwitch, IgpuLock};
        for (dark, contrast) in [(true, false), (false, false), (false, true)] {
            let mut s = State {
                candidate: true,
                page: Page::Display,
                dark,
                contrast,
                ..Default::default()
            };
            s.details.fans = FanTopology::Dual;
            let has = |s: &State, a| {
                tree(s, true)
                    .nodes
                    .iter()
                    .any(|n| n.target == Some(Target::Action(a)))
            };
            for caps in [
                GpuSwitch::default(),
                GpuSwitch::simulated(0),
                GpuSwitch {
                    writable: 6,
                    igpu_lock: IgpuLock::Hard,
                    ..Default::default()
                },
            ] {
                s.switching = caps;
                assert!(!has(&s, Action::IgpuOpen) && !has(&s, Action::IgpuRelock));
            }
            s.switching = GpuSwitch::soft(false, false);
            assert!(has(&s, Action::IgpuOpen) && !has(&s, Action::IgpuConfirm));
            s.igpu_confirm = Some(0);
            assert!(
                has(&s, Action::IgpuCancel)
                    && has(&s, Action::IgpuConfirm)
                    && !has(&s, Action::Gpu(1))
            );
            assert!(tree(&s, true)
                .nodes
                .iter()
                .any(|n| n.key == "gpu/unlock-risk"
                    && n.name.contains("CMOS")
                    && n.name.contains("黑屏")));
            s.switching = GpuSwitch::soft(true, false);
            assert!(has(&s, Action::IgpuRelock) && !has(&s, Action::IgpuConfirm));
            s.switching.revoke();
            assert!(!has(&s, Action::IgpuConfirm));
        }
    }
    #[test]
    fn candidate_gpu_accessible_actions_follow_grants() {
        let mut s = State::default();
        s.page = crate::view::Page::Display;
        s.candidate = true;
        s.switching.writable = 6;
        for mask in [7u8, 6, 0] {
            s.switching.writable = mask;
            s.switching.igpu_lock = if mask == 6 {
                openme_model::IgpuLock::Hard
            } else {
                openme_model::IgpuLock::None
            };
            let t = tree(&s, true);
            for i in 0..3 {
                assert_eq!(
                    t.nodes
                        .iter()
                        .any(|n| n.target == Some(Target::Action(Action::Gpu(i)))),
                    mask & (1 << i) != 0
                );
            }
            assert_eq!(
                t.nodes
                    .iter()
                    .any(|n| n.key == "gpu/locked-i" && n.target.is_none()),
                mask == 0
            );
            if mask == 6 {
                for full in [true, false] {
                    let t = tree(&s, full);
                    assert!(!t.nodes.iter().any(|n| n.key == "gpu/locked-i"
                        || n.target == Some(Target::Action(Action::Gpu(0)))));
                    for target in [1, 2] {
                        assert!(t
                            .nodes
                            .iter()
                            .any(|n| n.target == Some(Target::Action(Action::Gpu(target)))));
                    }
                }
            }
        }
    }
    #[test]
    fn custom_prompt_exposes_only_two_live_actions_on_both_surfaces() {
        use openme_model::CustomPrompt::*;
        for full in [false, true] {
            for reason in [First, Missing, Discrete, Balanced] {
                let mut s = State::default();
                s.open_prompt(reason);
                let t = tree(&s, full);
                assert!(t.modal && t.title.contains(s.prompt_text().0));
                assert_eq!(t.nodes.len(), 2);
                assert_eq!(
                    t.nodes[t.focus.unwrap()].target,
                    Some(Target::Action(Action::ResolveCustom(false)))
                );
                for go in [true, false] {
                    assert!(t.nodes.iter().any(|n| n.target
                        == Some(Target::Action(Action::ResolveCustom(go)))
                        && n.name == s.prompt_label(go)));
                }
                let l = Layout::new(
                    full,
                    if full { 920. } else { 386. },
                    if full { 600. } else { 400. },
                    &s,
                );
                assert_eq!(l.actions.len(), 2);
                assert!(l.hit(10., 10.).is_none());
                assert!(l.demand.0 != 0);
                s.prompt = None;
                let base = Layout::new(full, l.width, l.height, &s);
                assert_eq!(l.demand, base.demand);
                for go in [true, false] {
                    let a = Action::ResolveCustom(go);
                    let b = l.area(a);
                    assert_eq!(l.hit(b.x + b.w / 2., b.y + b.h / 2.), Some(a));
                }
            }
        }
    }
    fn tree(s: &State, full: bool) -> Tree {
        let l = Layout::new(
            full,
            if full { 1180. } else { 386. },
            if full { 850. } else { 695. },
            s,
        );
        Tree::build(&l, s, (1, 1), 144, true)
    }
    #[test]
    fn charge_limit_live_text_follows_battery_without_layout() {
        let mut s = State {
            page: Page::Power,
            candidate: true,
            limit: Some(1),
            charge_status: ChargeStatus::Set {
                percent: 80,
                confirmed: false,
            },
            ..Default::default()
        };
        let mut l = Layout::new(true, 920., 600., &s);
        let mut t = Tree::build(&l, &s, (1, 1), 96, true);
        let idx = t
            .nodes
            .iter()
            .position(|n| n.key == "live/charge-limit/0")
            .unwrap();
        assert_eq!(t.name(idx), "充电上限 80%：已设置");
        let at = std::time::Instant::now();
        s.readings.battery = Some(100);
        s.readings.plugged = Some(true);
        for plan in 1..=2 {
            s.readings.charge_trend.observe(
                s.charge_status,
                plan,
                at + std::time::Duration::from_secs(plan * 7),
                Some(100),
                Some(true),
            );
            assert!(!l.refresh_live(&s).0.is_empty());
        }
        t.readings = s.readings.clone();
        assert_eq!(t.name(idx), "充电上限 80%：已生效");
        assert_eq!(labels::name(Action::ChangeLimit, &s, true), t.name(idx));
        assert!(l.refresh_live(&s).0.is_empty());
    }
    #[test]
    fn q69_power_uia_geometry() {
        for width in [920., 1180.] {
            for dpi in [96, 144, 192] {
                for contrast in [true, false] {
                    let mut s = State::default();
                    s.page = Page::Power;
                    s.candidate = true;
                    s.contrast = contrast;
                    for reason in [
                        None,
                        Some("旧机型保护"),
                        Some("需外置插件"),
                        Some("待验证"),
                        Some("暂不支持"),
                    ] {
                        s.charge_reason = reason;
                        s.charge_status =
                            reason.map_or(ChargeStatus::NoLimit, ChargeStatus::Message);
                        let l = Layout::at_dpi(true, width, 850., &s, dpi);
                        let t = Tree::build(&l, &s, (1, 1), dpi, true);
                        let idx = t
                            .nodes
                            .iter()
                            .position(|n| n.key == "live/charge-limit/0")
                            .unwrap();
                        assert_eq!(t.name(idx), s.charge_status.text(&s.readings));
                        for i in 0..3 {
                            let a = Action::Limit(i);
                            assert_eq!(
                                t.nodes.iter().any(|n| n.target == Some(Target::Action(a))),
                                reason.is_none()
                            );
                            let area = l.area(a);
                            assert_eq!(area.w > 0., reason.is_none());
                            if area.w > 0. {
                                assert!(
                                    area.x >= 0.
                                        && area.x + area.w <= width
                                        && area.y + area.h <= 850.
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn tuning_notice_keeps_a_separate_readonly_row_at_all_scales() {
        for dpi in [96, 120, 144, 168, 192] {
            for fan in [false, true] {
                for (dark, contrast) in [(false, false), (true, false), (false, true), (true, true)]
                {
                    for variant in 0..9 {
                        let mut s = State {
                            dark,
                            contrast,
                            compact: Some(!fan),
                            page: Page::Tuning,
                            ..Default::default()
                        };
                        s.details.fan_tab = fan;
                        let candidate = variant == 0 || variant >= 4;
                        if candidate {
                            s.details.baseline =
                                Some(openme_model::baseline::TuningBaseline::simulated(
                                    1,
                                    Some([130, 130, 200]),
                                ));
                            s.details.book.project_turbo(Some([130, 130, 200]), None);
                            s.details.reload();
                        }
                        if variant == 4 {
                            s.details.book.items.clear();
                            s.details.book.active.clear();
                        }
                        if variant == 5 {
                            s.details.pending_tune = Some(crate::view::TuneAction::Import);
                        }
                        if variant == 6 {
                            s.editing = true;
                            s.details.numeric = Some(crate::view::NumericField::Tune(0));
                        }
                        if variant == 7 {
                            s.scroll[1] = f32::MAX;
                        }
                        if variant == 8 {
                            s.details.baseline = None;
                            s.details.book.turbo = None;
                        }
                        s.candidate = candidate;
                        s.native_modes = candidate;
                        s.custom_slot = candidate;
                        if variant == 2 {
                            s.details.book.items.clear();
                        }
                        if variant == 3 {
                            s.details.pending_tune = Some(crate::view::TuneAction::Revert);
                        }
                        let l = Layout::at_dpi(true, 920., 600., &s, dpi);
                        let t = Tree::build(&l, &s, (1, 1), dpi, true);
                        assert!(t.nodes.iter().all(|n| !matches!(
                            n.key.as_str(),
                            "tuning/live" | "tuning/capabilities"
                        )));
                        if variant == 8 || variant == 4 {
                            assert_eq!(l.max_scroll, 0.);
                            assert_eq!(
                                t.nodes.iter().any(|n| n.key == "tuning/unavailable"),
                                variant == 8
                            );
                            let action = Action::Tuning(crate::view::TuneAction::Read);
                            assert!(t
                                .nodes
                                .iter()
                                .any(|n| n.target == Some(Target::Action(action))
                                    && n.role == Role::Button));
                            let r = l.area(action);
                            assert_eq!(l.hit(r.x + r.w / 2., r.y + r.h / 2.), Some(action));
                        }
                        if variant == 7 {
                            assert_eq!(l.scroll, l.max_scroll);
                        }
                        let mut notices = t.nodes.iter().filter(|n| n.key == "tuning/disclaimer");
                        let n = notices.next().unwrap();
                        assert!(notices.next().is_none());
                        assert!(
                            n.role == Role::Text
                                && n.target.is_none()
                                && n.rect.y == l.height - l.footer + 68.
                                && n.rect.y + n.rect.h == l.height
                        );
                        assert!(t.nodes.iter().all(|other| other.target.is_none()
                            || other.rect.x + other.rect.w <= n.rect.x
                            || other.rect.y + other.rect.h <= n.rect.y));
                        assert_eq!(n.name,"警告，仅保存不改变硬件设置。应用后，功耗、频偏、温控或风扇设置不当可能影响散热、稳定性或设备寿命。请按需调整，风险由您承担。");
                        if candidate {
                            assert!(!t
                                .nodes
                                .iter()
                                .any(|n| n.target == Some(Target::Action(Action::Apply))));
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn tuning_overlays_keep_the_warning_out_of_modal_navigation() {
        let mut s = State::default();
        s.page = Page::Tuning;
        s.candidate = true;
        s.native_modes = true;
        s.custom_slot = true;
        s.details.baseline = Some(openme_model::baseline::TuningBaseline::simulated(
            1,
            Some([130, 130, 200]),
        ));
        s.details.book.project_turbo(Some([130, 130, 200]), None);
        s.details.reload();
        for dpi in [96, 120, 144, 168, 192] {
            for menu in [true, false] {
                s.menu = menu.then(|| {
                    crate::controls::Flyout::new(
                        Action::Tuning(crate::view::TuneAction::Presets),
                        &["方案"],
                        0,
                    )
                });
                s.details.ceiling_edit = if menu {
                    None
                } else {
                    crate::view::CeilingPopover::new(0, 0, 1, &s.details.book)
                };
                let l = Layout::at_dpi(true, 1180., 960., &s, dpi);
                if !menu {
                    let pop = l.ceiling_box.unwrap();
                    assert!(pop.y + pop.h <= l.height - l.footer);
                }
                let t = Tree::build(&l, &s, (1, 1), dpi, true);
                assert!(t.modal && !t.nodes.is_empty());
                assert!(t.nodes.iter().all(|n| n.key != "tuning/disclaimer"));
                assert!(l
                    .descriptions
                    .iter()
                    .any(|(key, _, _)| *key == "tuning/disclaimer"));
            }
        }
    }
    #[test]
    fn tuning_status_is_readable_but_only_pending_changes_expose_apply() {
        let mut s = State::default();
        s.page = Page::Tuning;
        s.mode = 3;
        s.selection.applied = Some(s.details.book.current().clone());
        s.details.tuning_draft = s.details.book.saved;
        s.details.prefs.tuning = s.details.tuning_draft;
        let t = tree(&s, true);
        let apply = Some(Target::Action(Action::Apply));
        assert!(t
            .nodes
            .iter()
            .all(|n| n.target != apply && n.name != "重新读取"));
        assert!(t
            .nodes
            .iter()
            .any(|n| n.key == "tuning/status" && n.target.is_none() && n.name == "当前方案已应用"));
        s.details.tuning_draft.set_power(0, 30);
        let t = tree(&s, true);
        assert!(t
            .nodes
            .iter()
            .any(|n| n.target == apply && n.name == "应用"));
        s.details.tune_unknown = true;
        let t = tree(&s, true);
        assert!(t.nodes.iter().all(|n| n.target != apply));
        assert!(t
            .nodes
            .iter()
            .any(|n| n.key == "tuning/status" && n.name.contains("「更多」中重新读取")));
    }

    #[test]
    fn overview_and_mini_expose_the_full_selected_custom_name() {
        let mut s = State::default();
        s.compact = Some(false);
        s.tiles = vec![openme_model::tiles::TileId::Performance]
            .try_into()
            .unwrap();
        let name = "自定义长名称验证方案甲乙";
        assert!(s.details.book.create(name, openme_model::Tuning::preset(0)));
        s.selection.applied = Some(s.details.book.current().clone());
        for (mode, available) in [(0, true), (1, true), (2, true), (3, false), (3, true)] {
            s.mode = mode;
            s.custom = available;
            let l = Layout::at_dpi(true, 920., 600., &s, 144);
            let t = Tree::build(&l, &s, (1, 1), 144, true);
            assert!(!t
                .nodes
                .iter()
                .any(|n| n.target == Some(Target::Action(Action::Rename))));
            let custom = t
                .nodes
                .iter()
                .find(|n| n.target == Some(Target::Action(Action::Mode(3))));
            assert_eq!(custom.is_some(), available);
            if let Some(n) = custom {
                assert_eq!(n.role, Role::Choice(mode == 3));
                assert_eq!(
                    n.name,
                    if mode == 3 {
                        format!("自定义，已选方案 {name}")
                    } else {
                        "自定义".to_string()
                    }
                );
            }
        }
        // Mini can be active while Full remembers a different page.
        s.page = Page::Tuning;
        for mode in [3, 1] {
            s.mode = mode;
            let mini = tree(&s, false);
            let n = mini
                .nodes
                .iter()
                .find(|n| n.target == Some(Target::Action(Action::Mode(3))))
                .unwrap();
            assert_eq!(n.role, Role::Choice(mode == 3));
            if mode == 3 {
                assert_eq!(n.name, format!("自定义，已选方案 {name}"));
            } else {
                assert_eq!(n.name, "自定义");
            }
        }
    }

    #[test]
    fn tuning_name_anchor_is_reserved_for_the_native_editor() {
        let mut s = State::default();
        s.page = Page::Tuning;
        s.editing = true;
        s.focus = Action::Rename;
        for new in [false, true] {
            s.details.naming_new = new;
            let l = Layout::new(true, 1180., 850., &s);
            assert!(l.area(Action::Rename).w > 0.);
            let t = Tree::build(&l, &s, (1, 1), 144, true);
            assert!(!t
                .nodes
                .iter()
                .any(|n| n.target == Some(Target::Action(Action::Rename))));
            assert!(t.focus.is_none());
        }
    }

    #[test]
    fn plugin_controls_and_readonly_tiles_preserve_semantic_identity() {
        use crate::view::PluginControl;
        use openme_model::plugins::{PluginEdit::*, PluginId, PluginId::*, PluginSummary};
        let mut s = State::default();
        s.page = Page::Plugins;
        let original = s.palette().accent;
        for op in [Enable(Mint, true), Grant(Mint, true)] {
            s.details.plugins.edit(op, &mut s.tiles).unwrap()
        }
        let token = s.details.plugins.lease(Mint, 1, 1).unwrap();
        s.details
            .plugins
            .edit(ApplyTheme(token), &mut s.tiles)
            .unwrap();
        assert_ne!(s.palette().accent, original);
        s.contrast = true;
        assert_eq!(s.palette().accent, 0xffff00);
        s.contrast = false;
        s.details.catalogue = PluginId::ALL
            .map(|id| PluginSummary::project(id, s.details.plugins, 1, 1))
            .to_vec();
        let t = tree(&s, true);
        let key = |op| {
            t.nodes
                .iter()
                .find(|n| n.target == Some(Target::Action(Action::Plugin(op))))
                .map(|n| n.key.clone())
        };
        let grant = key(PluginControl::Grant(Mint)).unwrap();
        assert!(key(PluginControl::Theme(Mint)).is_some());
        assert!(key(PluginControl::Theme(Iris)).is_none());
        assert!(key(PluginControl::Enabled(Unverified)).is_none());
        assert!(t
            .nodes
            .iter()
            .any(|n| n.name.contains("摘要不符") && n.target.is_none()));
        s.details.catalogue.swap(0, 1);
        assert!(tree(&s, true).nodes.iter().any(|n| n.key == grant
            && n.target == Some(Target::Action(Action::Plugin(PluginControl::Grant(Mint))))));
        s.page = Page::Overview;
        s.tiles = s.tiles.add(Mint.tile()).unwrap();
        let t = tree(&s, true);
        assert!(t
            .nodes
            .iter()
            .any(|n| n.key == Mint.key() && n.name.contains(Mint.name()) && n.target.is_none()));
        s.tiles = vec![Mint.tile()].try_into().unwrap();
        assert!(tree(&s, true).nodes.iter().any(|n| n.key == Mint.key()));
        s.draft = Some(s.tiles.clone());
        assert!(tree(&s, true).nodes.iter().any(|n| n.target
            == Some(Target::Action(Action::Move(Mint.tile())))
            && n.name.contains(Mint.name())));
        s.draft = None;
        s.details
            .plugins
            .edit(Grant(Mint, false), &mut s.tiles)
            .unwrap();
        assert_eq!(s.palette().accent, original);
        assert!(!tree(&s, true).nodes.iter().any(|n| n.key == Mint.key()));
    }
    #[test]
    fn q67_storage_dialog_focus_is_exclusive() {
        use crate::view::{DataDialog, ServiceAction::*};
        use openme_model::service::DataAction::*;
        let mut s = State::default();
        s.candidate = true;
        s.page = Page::Storage;
        for action in [Backup, Reset, RestoreManual, RestoreBefore] {
            s.details.data_dialog = Some(DataDialog {
                title: "配置操作",
                rows: vec![("配置文件", "openme-config.json".into())],
                picture: None,
                return_to: Manage(action),
                confirm: Some((action, 1, 2)),
                exit: false,
            });
            s.focus = Action::Service(DialogClose);
            for (w, h) in [(920., 600.), (1180., 850.)] {
                for dpi in [96, 144, 192] {
                    let l = Layout::at_dpi(true, w, h, &s, dpi);
                    let t = Tree::build(&l, &s, (1, 1), dpi, true);
                    assert!(t.modal && t.title.contains("openme-config.json"));
                    assert_eq!(t.nodes.len(), 2);
                    assert_eq!(t.nodes[t.focus.unwrap()].name, "取消");
                    assert!(l.hit(10., 100.).is_none());
                    for (a, r) in &l.actions {
                        assert!(matches!(a, Action::Service(DialogClose | DialogAccept)));
                        assert_eq!(l.hit(r.x + 1., r.y + 1.), Some(*a));
                    }
                }
            }
        }
    }
    #[test]
    fn tray_modal_owns_focus_and_excludes_background_actions() {
        use crate::view::ServiceAction::*;
        let mut s = State::default();
        s.page = Page::Settings;
        s.details.tray_action(TrayOpen);
        s.focus = Action::Service(TrayCancel);
        for (w, h) in [(920., 600.), (1360., 920.)] {
            let l = Layout::new(true, w, h, &s);
            let t = Tree::build(&l, &s, (1, 1), 144, true);
            assert!(t.modal && t.title.contains("托盘内容"));
            assert_eq!(t.nodes.len(), 19);
            assert!(l.hit(10., 100.).is_none());
            for (a, r) in &l.actions {
                assert!(matches!(a,Action::Service(op) if op.tray_control()));
                assert_eq!(l.hit(r.x + 2., r.y + 2.), Some(*a));
            }
            assert_eq!(
                t.nodes
                    .iter()
                    .filter(|n| matches!(n.role, Role::Toggle(_)))
                    .count(),
                6
            );
        }
        s.details.tray_action(TrayCancel);
        assert!(!tree(&s, true).modal);
    }
    #[test]
    fn empty_catalogue_and_desktop_test_expose_only_available_actions() {
        use crate::view::{ServiceAction, TuneAction};
        let mut s = State::default();
        s.page = Page::Tuning;
        while s.details.book.remove_selected() {}
        s.scroll[1] = 300.;
        let t = tree(&s, true);
        for op in [TuneAction::New, TuneAction::RestoreDefaults] {
            assert!(t
                .nodes
                .iter()
                .any(|n| n.target == Some(Target::Action(Action::Tuning(op)))));
        }
        assert!(
            !s.can_apply_tuning()
                && !t
                    .nodes
                    .iter()
                    .any(|n| n.target == Some(Target::Action(Action::Apply)))
        );
        assert_eq!(Layout::new(true, 920., 600., &s).max_scroll, 0.);
        s.page = Page::OsdSettings;
        s.scroll[1] = 0.;
        for enabled in [true, false] {
            s.toggles[5] = enabled;
            assert_eq!(
                tree(&s, true)
                    .nodes
                    .iter()
                    .any(|n| n.target
                        == Some(Target::Action(Action::Service(ServiceAction::TestOsd)))),
                enabled
            );
        }
    }
    #[test]
    fn plans_fold_and_remain_readable_even_when_sleep_is_unsupported() {
        let mut s = State::default();
        for multi in [true, false] {
            if !multi {
                s.details.power.plans = vec![s.details.power.plans[0].clone()]
            }
            s.page = Page::Settings;
            // UIA exposes only visible rows. Bring both plan rows above the footer.
            let settings = Layout::new(true, 1180., 850., &s);
            let refresh = settings.area(Action::RefreshPlans);
            s.scroll[1] = (refresh.y + refresh.h - (settings.height - settings.footer))
                .clamp(0., settings.max_scroll);
            let t = tree(&s, true);
            let has = |a| t.nodes.iter().any(|n| n.target == Some(Target::Action(a)));
            assert!(has(Action::PowerPlans));
            assert!(has(Action::RefreshPlans));
            assert!(t.nodes.iter().any(|n| {
                n.target == Some(Target::Action(Action::PowerPlans))
                    && n.name.contains(s.details.power.active_name())
            }));
            s.page = Page::Power;
            s.scroll[1] = 0.;
            let l = Layout::new(true, 1180., 850., &s);
            assert_eq!(l.area(Action::Go(Page::Settings)).w > 0., multi);
            s.page = Page::Sleep;
            assert!(tree(&s, true)
                .nodes
                .iter()
                .any(|n| n.key == "SleepPlan" && n.name.contains(s.details.power.active_name())));
        }
    }
    #[test]
    fn panel_preferences_are_persistent_in_labels_and_descriptions() {
        use crate::view::ServiceAction::*;
        let mut s = State::default();
        assert_eq!(AutoHide.label(&s), "mini 点击外部收起");
        let subtitle = Page::Tuning.header().2;
        assert!(
            subtitle.contains("回车") && subtitle.contains("应用") && !subtitle.contains("保存")
        );
        let obsolete = concat!("本次", "会话");
        for page in [Page::Settings, Page::Diagnostics] {
            s.page = page;
            for scroll in [0., 300., 650., 10000.] {
                s.scroll[1] = scroll;
                let t = tree(&s, true);
                assert!(t.nodes.iter().all(|n| !n.name.contains(obsolete)));
                let l = Layout::new(true, 1180., 850., &s);
                assert!(l
                    .descriptions
                    .iter()
                    .all(|(_, _, note)| !note.contains(obsolete)));
            }
        }
    }
    #[test]
    fn maintenance_confirmation_and_update_status_are_accessible() {
        use crate::view::ServiceAction::*;
        use openme_model::service::{Maintenance, Stage};
        let mut s = State::default();
        s.page = Page::Diagnostics;
        let has = |s: &State, a| {
            tree(s, true)
                .nodes
                .iter()
                .any(|n| n.target == Some(Target::Action(Action::Service(a))))
        };
        assert!(has(&s, Report));
        s.page = Page::Storage;
        assert!(!has(&s, Confirm(Maintenance::Reset)));
        s.details.confirm = Some(Maintenance::Reset);
        assert!(has(&s, Cancel));
        assert!(has(&s, Confirm(Maintenance::Reset)));
        assert!(!has(&s, Confirm(Maintenance::Migrate)));
        s.page = Page::Settings;
        s.scroll[1] = 470.;
        assert!(tree(&s, true)
            .nodes
            .iter()
            .any(|n| n.key == "DisabledRepair" && n.target.is_none()));
        s.scroll[1] = 10000.;
        assert!(has(&s, Check));
        assert!(!has(&s, Download));
        s.details.update.stage = Stage::Available;
        assert!(has(&s, Download));
        s.details.update.stage = Stage::Downloading;
        assert!(has(&s, Stop));
        assert!(!has(&s, Download));
    }
    #[test]
    fn service_keys_survive_value_changes_and_samples_only_live_in_diagnostics() {
        use crate::view::ServiceAction::*;
        let mut s = State::default();
        let node = |s: &State, action| {
            tree(s, true)
                .nodes
                .into_iter()
                .find(|n| n.target == Some(Target::Action(action)))
                .unwrap()
        };
        s.page = Page::Settings;
        for enabled in [false, true] {
            s.details.options.panel.remember_mini_position = enabled;
            let toggle = node(&s, Action::Service(RememberMiniPosition));
            assert_eq!(toggle.role, Role::Toggle(Some(enabled)));
            assert!(toggle.name.contains("记住小面板位置"));
        }
        s.page = Page::OsdSettings;
        let before = node(&s, Action::Service(OsdStyle));
        if let Some(k) = OsdStyle.select(&mut s, 2) {
            s.details.options.apply(k);
        }
        let after = node(&s, Action::Service(OsdStyle));
        assert_eq!(before.key, after.key);
        assert_ne!(before.name, after.name);
        assert!(after.name.contains("磨砂胶囊"));
        for enabled in [true, false] {
            s.toggles[5] = enabled;
            assert_eq!(
                node(&s, Action::Toggle(5)).role,
                Role::Toggle(Some(enabled))
            );
        }
        s.page = Page::Diagnostics;
        s.scroll[1] = 10000.;
        assert!(node(&s, Action::Service(Single)).name.contains("单电源"));
        assert!(node(&s, Action::Service(Example)).name.contains("更新样例"));
    }
    #[test]
    fn q74d_visible_rates_and_page_targets() {
        for full in [false, true] {
            let mut s = State::default();
            s.menu = Some(crate::controls::Flyout::new(
                Action::ChangeRate,
                &["Hz"; 16],
                14,
            ));
            let t = tree(&s, full);
            assert_eq!(t.nodes.len(), 10);
            assert_eq!(
                t.nodes[t.focus.unwrap()].target,
                Some(Target::Row(Action::ChangeRate, 14))
            );
            assert_eq!(t.nodes[6].role, Role::Menu(Some(true)));
            assert_eq!(t.nodes[8].target, Some(Target::Row(Action::ChangeRate, 16)));
            assert_eq!(t.nodes[9].role, Role::Choice(true));
        }
    }
    #[test]
    fn modal_and_flyout_exclusive() {
        let mut s = State::default();
        s.trial = Some((165, 60, 15));
        for full in [false, true] {
            let t = tree(&s, full);
            assert!(t.modal);
            assert!(t.nodes.iter().all(|n|matches!(n.target,Some(Target::Action(a)) if a.caption()||matches!(a,Action::FinishRate(_)))));
            assert_eq!(
                t.nodes[t.focus.unwrap()].target,
                Some(Target::Action(Action::FinishRate(true)))
            );
        }
        s.trial = None;
        s.menu = Some(crate::controls::Flyout::new(
            Action::ChangeLimit,
            &["60%", "80%", "100%"],
            1,
        ));
        let t = tree(&s, true);
        assert_eq!(t.nodes.len(), 3);
        assert!(t
            .nodes
            .iter()
            .all(|n| matches!(n.target, Some(Target::Row(Action::ChangeLimit, _)))));
        assert_eq!(t.nodes[1].role, Role::Menu(Some(true)));
    }
    #[test]
    fn page_projections_have_distinct_keys_and_valid_actions() {
        let mut s = State::default();
        s.details.book = openme_model::TuneBook::for_profile(0);
        for page in Page::MAIN.into_iter().chain([
            Page::Tuning,
            Page::Sleep,
            Page::Color,
            Page::Storage,
            Page::Diagnostics,
            Page::OsdSettings,
        ]) {
            s.page = page;
            for fan in [false, true] {
                s.details.fan_tab = fan;
                let layout = Layout::new(true, 1180., 1400., &s);
                let t = Tree::build(&layout, &s, (3, 7), 144, true);
                for (i, n) in t.nodes.iter().enumerate() {
                    assert!(!t.name(i).trim().is_empty());
                    assert!(!t.nodes[..i].iter().any(|other| n.key == other.key));
                    if let Some(Target::Action(a)) = n.target {
                        assert!(layout.area(a).w > 0.)
                    }
                }
                if page == Page::Tuning && fan {
                    assert!(t.nodes.iter().any(|n| matches!(
                        n.role,
                        Role::Range(Scalar {
                            readonly: true,
                            value: 100,
                            ..
                        })
                    )));
                }
            }
        }
    }
    #[test]
    fn scaled_ranges_and_fixed_fan() {
        let s = State::default();
        for (a, min, max, step) in [
            (Action::Slider, 10., 100., 1.),
            (Action::Knob(Knob::Color(0)), 4000., 9000., 50.),
            (Action::Knob(Knob::Color(1)), 0., 2., 0.01),
            (Action::Fan(0, 6), 0., 100., 1.),
        ] {
            let Role::Range(r) = role(a, &s) else {
                panic!()
            };
            assert_eq!(
                (r.units(r.min), r.units(r.max), r.units(r.step)),
                (min, max, step)
            );
            for invalid in [f64::NAN, f64::INFINITY, min - 1., max + 1.] {
                assert!(r.convert(invalid).is_none());
            }
            assert_eq!(r.convert(max), Some(r.max));
        }
        assert!(!role(Action::Fan(1, 7), &s).accepts(Op::Set(80)));
        let raw = Scalar {
            value: 2450,
            min: 1600,
            max: 4800,
            step: 32,
            scale: 3200,
            readonly: false,
        };
        assert_eq!(raw.convert(raw.units(2450)), Some(2450));
        assert_eq!(raw.convert(1.01), Some(3232));
    }
    #[test]
    fn inactive_limits_have_no_numeric_or_slider_target() {
        use crate::view::{NumericField, OptionKey};
        let mut s = State::default();
        s.page = Page::Tuning;
        s.details.prefs.running_gpu = 1;
        s.details.tuning_draft.boost = false;
        s.details.tuning_draft.temp_limit = false;
        s.details.tuning_draft.values[5] = 0;
        for (i, key) in [(3, OptionKey::Temp), (5, OptionKey::Boost)] {
            let slider = Action::Knob(Knob::Tune(i));
            let field = Action::Field(NumericField::Tune(i));
            assert!(slider.range(&s).is_none());
            assert!(!tree(&s, true)
                .nodes
                .iter()
                .any(|n| matches!(n.target,Some(Target::Action(a)) if a==slider || a==field)));
            s.details.toggle_tuning(key);
            assert!(slider.range(&s).is_some());
        }
        assert_eq!(s.details.tuning_draft.values[5], 5);
        s.details.toggle_tuning(OptionKey::Turbo);
        assert!(s.details.gated(5));
    }
    #[test]
    fn sleeping_tuning_and_fan_nodes_have_only_permitted_actions() {
        use crate::view::{OptionKey, TuneAction};
        let mut s = State::default();
        s.page = Page::Tuning;
        s.details.prefs.running_gpu = 0;
        let t = tree(&s, true);
        assert!(t
            .nodes
            .iter()
            .any(|n| n.key == "tuning/gpu-required" && n.target.is_none()));
        for n in &t.nodes {
            assert!(!matches!(
                n.target,
                Some(Target::Action(
                    Action::Apply
                        | Action::TuneOption(OptionKey::Turbo | OptionKey::Boost)
                        | Action::Knob(Knob::Tune(4..=7))
                        | Action::Field(crate::view::NumericField::Tune(4..=7))
                ))
            ));
        }
        let owner = Action::Tuning(TuneAction::Presets);
        let mut menu = crate::controls::Flyout::new(owner, &["均衡电竞", "极致静音"], 0);
        menu.disable(0, " · 需开启独显");
        s.menu = Some(menu);
        let t = tree(&s, true);
        assert!(t.nodes[0].target.is_none() && !t.nodes[0].role.focusable());
        assert!(t.nodes[1].target.is_some());
        s.menu = None;
        s.page = Page::Overview;
        s.tiles = vec![openme_model::tiles::TileId::Fan].try_into().unwrap();
        s.integrated = true;
        let mut t = tree(&s, true);
        let i = t.nodes.iter().position(|n| n.key == "live/rpm/1").unwrap();
        t.readings.rpm[1] = Some(1720);
        assert_eq!(t.name(i), "风扇 2 1720 RPM");
        s.details.fans = openme_model::FanTopology::Single;
        let t = tree(&s, true);
        assert!(!t.nodes.iter().any(|n| n.key == "live/rpm/1"));
        let i = t.nodes.iter().position(|n| n.key == "live/rpm/0").unwrap();
        assert!(t.name(i).starts_with("系统风扇"));
    }
    #[test]
    fn r33_factory_spoken_name_changes_even_when_readings_are_identical() {
        use openme_model::GpuStatus::*;
        let mut s = State::default();
        s.tiles = vec![openme_model::tiles::TileId::Performance]
            .try_into()
            .unwrap();
        s.mode = 2;
        s.details.prefs.running_gpu = 1;
        s.switching.status = PanelOnly;
        s.readings.factory = FactoryTargets {
            pl1: Some(145),
            tgp: Some(115),
        };
        let mut t = Arc::new(tree(&s, true));
        let i = t
            .nodes
            .iter()
            .position(|n| n.key == "live/factory/0")
            .unwrap();
        let cpu = "原厂目标 PL1: 145 W";
        let gpu = "原厂目标 PL1: 145 W | TGP: 115 W";
        assert_eq!(t.name(i), cpu);
        for (status, before, after) in [(Ready, cpu, gpu), (Unconfirmed, gpu, cpu)] {
            s.switching.status = status;
            let (old, discrete) = Tree::refresh_live(&mut t, &s).unwrap();
            assert_eq!(t.nodes[i].live.unwrap().name(&old, discrete), before);
            assert_eq!(t.name(i), after);
            assert!(Tree::refresh_live(&mut t, &s).is_none());
        }
    }
    #[test]
    fn factory_spoken_name_omits_tgp_only_when_discrete_is_unavailable() {
        let mut s = State::default();
        s.tiles = vec![openme_model::tiles::TileId::Performance]
            .try_into()
            .unwrap();
        for mode in 0..3 {
            s.mode = mode;
            for (integrated, running, target) in
                [(false, 0, 1), (true, 0, 0), (false, 1, 0), (false, 2, 2)]
            {
                s.integrated = integrated;
                s.details.prefs.running_gpu = running;
                s.gpu = target;
                let mut t = tree(&s, true);
                let i = t
                    .nodes
                    .iter()
                    .position(|n| n.key == "live/factory/0")
                    .unwrap();
                t.readings.factory.pl1 = Some(65);
                if running == 0 {
                    assert_eq!(t.name(i), "原厂目标 PL1: 65 W");
                    t.readings.factory.tgp = Some(105);
                    assert_eq!(t.name(i), "原厂目标 PL1: 65 W");
                    t.readings.factory = Default::default();
                    assert_eq!(t.name(i), "原厂目标 PL1: — W");
                } else {
                    assert_eq!(t.name(i), "原厂目标 PL1: 65 W | TGP: — W");
                    t.readings.factory.tgp = Some(105);
                    assert_eq!(t.name(i), "原厂目标 PL1: 65 W | TGP: 105 W");
                }
            }
        }
    }

    #[test]
    fn factory_live_name_uses_one_stable_key_across_expiry() {
        let mut s = State::default();
        s.tiles = vec![openme_model::tiles::TileId::Performance]
            .try_into()
            .unwrap();
        let mut t = tree(&s, true);
        let i = t
            .nodes
            .iter()
            .position(|n| n.key == "live/factory/0")
            .unwrap();
        assert_eq!(t.name(i), "原厂目标 PL1: — W | TGP: — W");
        t.readings.factory.pl1 = Some(28);
        assert_eq!(t.name(i), "原厂目标 PL1: 28 W | TGP: — W");
        t.readings.factory.tgp = Some(100);
        assert_eq!(t.name(i), "原厂目标 PL1: 28 W | TGP: 100 W");
        t.readings.factory = Default::default();
        assert!(t.same_scope(&tree(&s, true)));
        assert_eq!(t.name(i), "原厂目标 PL1: — W | TGP: — W");
    }

    #[test]
    fn first_query_sees_latest_snapshot_without_events() {
        let mut s = State::default();
        s.page = Page::Power;
        let mut t = tree(&s, true);
        let i = t
            .nodes
            .iter()
            .position(|n| n.key == "live/battery/0")
            .unwrap();
        assert!(t.name(i).contains("—"));
        t.readings.battery = Some(0);
        assert!(t.name(i).contains("0%"));
        t.readings.battery = Some(51);
        assert!(t.name(i).contains("51%"));
        assert!(t.same_scope(&tree(&s, true)));
    }
    #[test]
    fn stable_keys_clipping_and_editor() {
        let mut s = State::default();
        let mut l = Layout::new(true, 1180., 850., &s);
        l.actions = vec![
            (Action::Rename, Box2::new(50., 40., 90., 30.)),
            (Action::Slider, Box2::new(80., 20., 120., 30.)),
            (Action::Light, Box2::new(30., -60., 34., 20.)),
        ];
        let a = Tree::build(&l, &s, (1, 2), 96, true);
        assert_eq!(a.nodes[1].rect.y, 32.);
        assert!(!a
            .nodes
            .iter()
            .any(|n| n.target == Some(Target::Action(Action::Light))));
        s.value = 80;
        assert!(a.same_scope(&Tree::build(&l, &s, (1, 2), 144, true)));
        assert!(!a.same_scope(&Tree::build(&l, &s, (2, 2), 96, true)));
        s.editing = true;
        let b = Tree::build(&l, &s, (1, 2), 96, true);
        assert!(!b
            .nodes
            .iter()
            .any(|n| n.target == Some(Target::Action(Action::Rename))));
        assert!(b.focus.is_none());
    }

    #[test]
    fn mini_identity_follows_card_and_quick_slot() {
        use crate::view::{MiniAction::*, MiniDraft, Slot};
        let mut s = State::default();
        s.page = Page::MiniLayout;
        s.details.mini_edit = Some(MiniDraft::new(&s.mini));
        let preview = tree(&s, true);
        assert!(preview
            .nodes
            .iter()
            .any(|n| n.key == "MiniPreview" && n.target.is_none() && n.name.contains("静态预览")));
        let card = Slot::Top(openme_model::mini::MiniCard::Performance);
        let quick = Slot::Quick(0);
        let inspect = |s: &State, slot| {
            let t = tree(s, true);
            let node = t
                .nodes
                .iter()
                .find(|n| n.target == Some(Target::Action(Action::Mini(Row(slot)))))
                .unwrap();
            (node.key.clone(), node.name.clone())
        };
        for slot in [card, quick] {
            s.scroll[1] = if slot == quick { 1000. } else { 0. };
            let before = inspect(&s, slot);
            s.details.mini_edit.as_mut().unwrap().edit(Move(slot, 1));
            let after = inspect(&s, slot);
            assert_eq!(before.0, after.0);
            assert_ne!(before.1, after.1);
        }
    }
    #[test]
    fn keyboard_and_zone_controls_match_declarations_in_both_windows() {
        use openme_model::{LightingCapabilities, LightingSample, ZoneEdit, ZoneId};
        let mut s = State::default();
        s.page = Page::Devices;
        for kind in LightingSample::ALL {
            s.lighting = LightingCapabilities::example(kind);
            s.light = s.lighting.max_level().unwrap_or(0);
            let full = Layout::new(true, 920., 600., &s);
            let mini = Layout::new(false, 386., 695., &s);
            for layout in [&full, &mini] {
                assert_eq!(
                    layout.area(Action::Light).w > 0.,
                    s.lighting.max_level().is_some()
                );
            }
            assert_eq!(mini.area(Action::Rgb(1)).w > 0., s.lighting.rgb());
            assert_eq!(full.area(Action::Effect(1)).w > 0., s.lighting.rainbow());
            assert_eq!(full.area(Action::CustomColor).w > 0., s.lighting.rgb());
            for id in ZoneId::ALL {
                s.details.zone = Some(id);
                let full = Layout::new(true, 920., 600., &s);
                let t = Tree::build(&full, &s, (1, 1), 144, true);
                let find = |a| t.nodes.iter().find(|n| n.target == Some(Target::Action(a)));
                let z = s.zone(id);
                let slider = find(Action::ZoneLevel(id));
                assert_eq!(slider.is_some(), z.is_some());
                assert_eq!(find(Action::ZonePower(id)).is_some(), z.is_some());
                if let Some(z) = z {
                    let n = slider.unwrap();
                    let Role::Range(r) = n.role else { panic!() };
                    assert_eq!(
                        (r.min, r.value, r.max, r.step),
                        (0, z.level as i32, z.maximum as i32, 1)
                    );
                    assert!(n.name.contains(id.name()));
                }
                for op in [
                    ZoneEdit::Preset(0),
                    ZoneEdit::Preset(1),
                    ZoneEdit::Effect(true),
                    ZoneEdit::Effect(false),
                ] {
                    let node = find(Action::Zone(id, op));
                    assert_eq!(
                        node.is_some(),
                        s.lighting.clone().edit(id, op),
                        "{kind:?}/{id:?}/{op:?}"
                    );
                    if let Some(n) = node {
                        assert!(n.name.contains(id.name()));
                    }
                }
            }
            s.details.zone = None;
            s.scroll[1] = 0.;
        }
    }

    #[test]
    fn mini_uia_uses_transformed_dip_hit_rects_at_every_dpi() {
        use crate::view::{MiniAction, MiniDraft, Slot};
        let mut s = State::default();
        s.page = Page::MiniLayout;
        s.details.mini_edit = Some(MiniDraft::new(&s.mini));
        s.scroll[1] = 9999.;
        for dpi in [96, 120, 144, 192] {
            let l = Layout::at_dpi(true, 920., 600., &s, dpi);
            let tree = Tree::build(&l, &s, (1, 1), dpi, true);
            for i in 0..6 {
                let a = Action::Mini(MiniAction::Row(Slot::Quick(i)));
                let r = l.area(a);
                let n = tree
                    .nodes
                    .iter()
                    .find(|n| n.target == Some(Target::Action(a)))
                    .unwrap();
                assert_eq!((n.rect.x, n.rect.y), (r.x, r.y));
                assert!((n.rect.w - r.w).abs() < 0.001 && (n.rect.h - 54.).abs() < 0.001);
                assert_eq!(l.hit(n.rect.x + 2., n.rect.y + 2.), Some(a));
            }
        }
    }
}

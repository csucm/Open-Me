use super::*;

impl Ui<'_> {
    pub(super) fn paint_mini_card(&mut self, card: openme_model::mini::MiniCard, y: f32, w: f32) {
        use openme_model::mini::MiniCard::*;
        let s = self.s;
        let c = self.c;
        let inner = w - 40.;
        let (_, id, height) = MiniGeometry(s).card(card);
        let row = b(12., y, w - 24., height);

        self.panel(row, 12., c.card, Some(c.edge));
        self.icon(id, 20., y + 8., 24., true, true);
        let restart_title = card == Gpu
            && s.switching.status.confirmed()
            && (s.mini_second_fan() || s.mini_gpu_live())
            && s.gpu != s.details.prefs.running_gpu;
        let (label, meta) = match card {
            Performance if s.mode_pending => (format!("性能模式：{}", s.performance_name()), ""),
            Performance if s.custom_selected() => {
                (format!("自定义模式：{}", s.performance_name()), "")
            }
            Performance => (format!("性能模式：{}", s.performance_name()), ""),
            Gpu if s.switching.status == openme_model::GpuStatus::PanelOnly => {
                ("独显驱动内屏".into(), "仅监测")
            }
            Gpu if !s.switching.status.confirmed() => ("显卡状态待确认".into(), "请刷新状态"),
            Gpu if restart_title => (
                format!(
                    "{} → {} · 待重启",
                    GPU[s.details.prefs.running_gpu], GPU[s.gpu]
                ),
                "",
            ),
            Gpu => (
                format!(
                    "显卡模式：{}",
                    if s.integrated {
                        "集成显卡"
                    } else {
                        GPU[s.details.prefs.running_gpu]
                    }
                ),
                if s.integrated {
                    ""
                } else if s.gpu != s.details.prefs.running_gpu {
                    [
                        "目标：核显模式 · 待重启",
                        "目标：混合输出 · 待重启",
                        "目标：独显直连 · 待重启",
                    ][s.gpu]
                } else {
                    ""
                },
            ),
            Refresh => (
                format!("屏幕刷新率：{}", s.rate_text()),
                s.panel_label.as_str(),
            ),
            Brightness if !s.brightness_available() => {
                (s.wording("屏幕亮度不可用", "屏幕亮度：—").to_string(), "")
            }
            Brightness => (format!("屏幕亮度：{}%", s.value), ""),
            Keyboard => (
                format!(
                    "键盘背光：{}",
                    if s.lighting.max_level().is_none() {
                        "—".into()
                    } else if s.light == 0 {
                        "关闭".into()
                    } else if s.lighting.white() {
                        format!("{} 档", s.light)
                    } else {
                        format!("{} / 4", s.light)
                    }
                ),
                s.lighting.name(),
            ),
            Battery => (
                "电池健康".into(),
                s.charge_reason.unwrap_or_else(|| {
                    if s.charge_status == ChargeStatus::NoLimit {
                        "不限充"
                    } else {
                        s.limit
                            .map_or("上限 —", |i| ["上限 60%", "上限 80%", "上限 100%"][i])
                    }
                }),
            ),
        };
        let live_x = if restart_title { 222. } else { 198. };
        let r = b(live_x, y + 8., w - live_x - 20., 24.);
        if s.candidate && card == Refresh {
            self.l.descriptions.push((
                "mini/panel",
                r,
                format!("内置屏，{}，刷新率 {}", s.panel_label, s.rate_text()),
            ));
        }
        let presets_x = w - 20. - (3. * 64. + 2. * 5.);
        let (title_w, font) = if card == Brightness {
            (presets_x - 50. - 6., 5)
        } else if card == Performance {
            (r.x - 50. - 6., MINI_PRESET)
        } else if restart_title {
            (r.x - 50. - 6., 5)
        } else {
            (150., 5)
        };
        self.text(label, b(50., y + 8., title_w, 24.), font, c.text, 0);
        match card {
            Performance if self.artwork => self.text("—", r, 0, c.muted, 2),
            Gpu if self.artwork && s.mini_gpu_live() => self.text("—", r, 0, c.muted, 2),
            Performance if s.rpm_count() == 0 => {
                self.live_text(Field::MiniTemp(0), r, 0, c.muted, 2)
            }
            Performance => self.live_text(Field::Mini(0), r, 0, c.muted, 2),
            Gpu if s.mini_gpu_live() => self.live_text(
                if s.rpm_count() != 2 {
                    Field::MiniTemp(1)
                } else {
                    Field::Mini(1)
                },
                r,
                0,
                c.muted,
                2,
            ),
            Gpu if s.mini_second_fan() && !self.artwork => {
                self.live_text(Field::Rpm(1, s.fan_label(1)), r, 0, c.muted, 2);
            }
            _ => self.text(meta, r, 0, c.muted, 2),
        }
        let t = y + 36.;
        match card {
            Performance => self.modes(20., t, inner, false),
            Gpu if s.integrated => {
                self.text("此机型不支持三模切换", b(24., t, inner, 24.), 0, c.muted, 0)
            }
            Gpu => self.modes(20., t, inner, true),
            Refresh => {
                let half = ((inner - 8.) / 2.).floor();
                let left = b(20., t, half, 30.);
                let right = b(left.x + half + 8., t, half, 30.);
                if s.rate_enabled(Action::LowRefresh) {
                    self.text(
                        "拔电低刷",
                        b(left.x + 4., left.y, half - 50., left.h),
                        0,
                        c.text,
                        0,
                    );
                    self.toggle(Action::LowRefresh, left.x + half - 44., t + 3.5, s.low);
                } else {
                    self.disabled_control(left, "拔电低刷");
                }
                if s.rate_enabled(Action::ChangeRate) {
                    self.button(Action::ChangeRate, right, false);
                    self.text(
                        s.rate_text(),
                        b(right.x, right.y, half - 20., right.h),
                        1,
                        c.text,
                        1,
                    );
                    self.chevron(right);
                } else if s.single_rate() {
                    self.disabled_control(right, &format!("{}（单档）", s.rate_text()));
                } else if s.released() && s.rates.contains(&s.hz) {
                    self.disabled_control(right, &s.rate_text());
                } else {
                    self.disabled_control(right, "不可用");
                }
            }
            Battery => {
                let bw = ((inner - 12.) / 3.).floor();
                for (j, txt) in ["工作站", "平衡", "长效"].into_iter().enumerate() {
                    let on = s.limit == Some(j);
                    let r = b(20. + j as f32 * (bw + 6.), t, bw, 30.);
                    if !s.can_charge() {
                        self.disabled_control(r, txt);
                        continue;
                    }
                    self.button(Action::Limit(j), r, on);
                    self.text(txt, r, 0, if on { c.accent } else { c.text }, 1);
                }
            }
            Brightness => {
                for (j, v) in [25, 60, 100].into_iter().enumerate() {
                    let r = b(presets_x + 69. * j as f32, y + 8., 64., 24.);
                    let label = ["暗光25%", "室内60%", "户外100%"][j];
                    if s.brightness_available() {
                        self.button(Action::Preset(v), r, false);
                        self.text(label, r, 0, c.text, 1)
                    } else {
                        self.disabled_control(r, label)
                    }
                }
                self.slider(
                    Action::Slider,
                    b(20., y + 41., inner, 18.),
                    BRIGHTNESS_RANGE.ratio(s.value),
                );
            }
            Keyboard if s.lighting.max_level().is_none() => {
                self.text(
                    "没有可调节的键盘灯光",
                    b(20., y + 34., inner, 24.),
                    0,
                    c.muted,
                    0,
                );
            }
            Keyboard => {
                if s.lighting.rgb() {
                    let bw = ((inner - 12.) / 3.).floor();
                    for j in 0..3 {
                        let x = 20. + j as f32 * (bw + 6.);
                        let r = b(x, t, bw, 35.);
                        // 0.7.4 Mini treats a lit rainbow swatch as a label, not a button.
                        if j == 1 && s.rainbow && s.light > 0 {
                            self.panel(r, 9., c.card, Some(c.edge));
                            for (k, (ch, ink)) in [
                                ("彩", 0xf5436a),
                                ("虹", 0xe19615),
                                ("循", 0x189e70),
                                ("环", 0x586de4),
                            ]
                            .into_iter()
                            .enumerate()
                            {
                                self.text(
                                    ch,
                                    b(x + (bw - 56.) / 2. + 14. * k as f32, t + 4., 14., 27.),
                                    1,
                                    if s.contrast { c.text } else { ink },
                                    1,
                                );
                            }
                            continue;
                        }
                        self.button(Action::Rgb(j), r, false);
                        if j == 2 {
                            self.icon("lighting", x + bw / 2. - 24., t + 8., 18., true, true);
                            self.text("更多", b(x + bw / 2., t, 34., 35.), 0, c.text, 0)
                        } else {
                            let name = SWATCHES[s.rgb].0;
                            let rgb = s.static_rgb();
                            let hex;
                            let txt = if s.light == 0 {
                                if j == 0 {
                                    "关闭背光"
                                } else {
                                    "已关闭"
                                }
                            } else if s.rainbow {
                                "彩虹循环"
                            } else if j == 0 {
                                "静态单色"
                            } else if s.details.prefs.custom_rgb.is_some() {
                                hex = format!("#{rgb:06X}");
                                &hex
                            } else {
                                name
                            };
                            let pad = if j == 1 {
                                self.panel(
                                    b(x + 7., t + 11., 13., 13.),
                                    3.,
                                    if s.light > 0 { rgb } else { 0 },
                                    Some(c.edge),
                                );
                                24.
                            } else {
                                7.
                            };
                            self.text(
                                txt,
                                b(x + pad, t, bw - pad - 20., 35.),
                                if j == 1 { 0 } else { 1 },
                                c.text,
                                0,
                            );
                            self.icon("utility-chevron", x + bw - 21., t + 10., 14., false, true)
                        }
                    }
                }
                self.slider(
                    Action::Light,
                    b(
                        20.,
                        y + if s.lighting.white() { 36. } else { 75. },
                        inner,
                        18.,
                    ),
                    s.light as f32 / s.lighting.max_level().unwrap_or(1) as f32,
                );
            }
        }
    }
    pub(super) fn paint_quick(
        &mut self,
        action: openme_model::mini::QuickAction,
        x: f32,
        y: f32,
        qw: f32,
    ) {
        let s = self.s;
        let c = self.c;
        let i = action.index();

        let on = s.toggles[i];
        if !s.toggle_caps[i] {
            self.panel(b(x, y, qw, 50.), 8., c.subtle, Some(c.edge));
            self.text(KEYS[i], b(x, y + 5., qw, 19.), 0, c.muted, 1);
            self.text("不可用", b(x, y + 26., qw, 19.), 0, c.muted, 1);
            return;
        }
        self.button(Action::Toggle(i), b(x, y, qw, 50.), on);
        self.icon(
            SYMBOLS[i],
            x + (qw - 24.) / 2.,
            y + 3.,
            24.,
            true,
            on || i == 8,
        );
        self.text(
            match i {
                1 => "Win键锁",
                2 => "Fn 键",
                3 if s.declarative => "摄像头",
                5 => "OSD",
                _ => KEYS[i],
            },
            b(x, y + 29., qw, 18.),
            0,
            if on { c.accent } else { c.text },
            1,
        )
    }
    pub(super) fn mini(&mut self) {
        let s = self.s;
        let c = self.c;
        let w = self.l.width;

        let h = self.l.height;
        self.l.max_scroll = (s.content_height() - h).max(0.);
        self.l.scroll = s.scroll[0].min(self.l.max_scroll);
        self.l.cmd.push(Cmd::Clip(b(0., 32., w, h - 32.)));
        let mut y = 36. - self.l.scroll;

        for (card, _, height) in MiniGeometry(s).rows() {
            self.l.mini_card(s, card, b(12., y, w - 24., height));
            self.paint_mini_card(card, y, w);
            y += height + 6.;
        }
        let qw = (w - 44.) / 6.;
        for (j, action) in s.mini.effective.quick.into_iter().flatten().enumerate() {
            self.paint_quick(action, 12. + j as f32 * (qw + 4.), y, qw);
        }
        y += MiniGeometry(s).quick_span();
        let footer = if matches!(s.mini.source, MiniSource::Fallback { .. }) {
            "布局无法识别 · 已使用默认布局"
        } else if s.candidate {
            s.mini_model_label()
        } else {
            s.capability()
        };
        self.text(footer, b(12., y, w - 115., 22.), 0, c.muted, 0);
        let r = b(w - 84., y, 72., 22.);
        self.panel(r, 5., c.card, Some(c.edge));
        self.text(self.s.connection_label(true), r, 0, c.muted, 1);
        self.action(Action::Nav(5), r);
        self.l.cmd.push(Cmd::Pop);
        self.scrollbar();
    }
}

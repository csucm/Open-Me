use super::*;

// section() centers its icon and title at 27 DIP. Keep the row heights
// independent of the header so the first divider and mode cards align.
const HEADER: f32 = 54.;
const GPU_HEIGHT: f32 = HEADER + 132. + 62.;
const GAP: f32 = 16.;
const CALIBRATION: [f32; 5] = [66., 66., 82., 58., 72.];
const ACM_LABEL: &str = "自动管理应用的颜色";
const ACM_RESERVED: f32 = 48.;
const LOWER: f32 = HEADER + 344.;
pub(super) const HEIGHT: f32 = GPU_HEIGHT + GAP + LOWER;

// DWrite uses NO_WRAP. Keep explicit line breaks even when the sidebar is expanded.
const MODES: [(&str, [&str; 2]); 3] = [
    (
        "gpu-integrated",
        ["由集成显卡驱动内屏。", "适合办公、浏览和电池供电。"],
    ),
    (
        "gpu-hybrid",
        [
            "轻载由核显输出，游戏和图形应用",
            "可调用独显渲染。兼顾续航和性能。",
        ],
    ),
    (
        "gpu-discrete",
        [
            "独显直接驱动内屏，减少画面中转。",
            "适合接电游戏，功耗通常更高。",
        ],
    ),
];

impl Ui<'_> {
    pub(super) fn display(&mut self, x: f32, y: f32, w: f32) {
        self.gpu_modes(b(x, y, w, GPU_HEIGHT));
        let y = y + GPU_HEIGHT + GAP;
        let half = (w - GAP) / 2.;
        let left = self.display_rows(
            b(x, y, half, LOWER),
            "display",
            "内置显示器",
            [122., 62., 80., 80.],
        );
        self.monitor_controls(left);
        let right = self.display_rows(
            b(x + half + GAP, y, half, LOWER),
            "lighting",
            "色彩与校准",
            CALIBRATION,
        );
        self.calibration_controls(right);
    }

    fn gpu_modes(&mut self, r: Box2) {
        let s = self.s;
        let c = self.c;
        self.section(r, "gpu", "显卡模式");
        if s.mrid {
            use openme_model::service::PanelAction::*;
            let m = s.panel_mux;
            let label = |v| match v {
                Some(true) => "独显直连",
                Some(false) => "混合",
                None => "未确认",
            };
            let status = format!(
                "内屏当前输出  {}     固件设定  {}",
                label(m.running_discrete),
                label(m.selected_discrete)
            );
            let area = b(r.x + 20., r.y + 62., r.w - 40., 32.);
            self.text(&status, area, 1, c.text, 0);
            self.l.descriptions.push(("MuxStatus", area, status));
            let note = match (m.selected_discrete, m.running_discrete) {
                (None, _) => "未读到有效的固件设定，请重新读取。",
                (Some(a), Some(b)) if a != b => "设置已更改，等待重启生效。",
                (_, None) => "无法确认内屏当前输出。更改显卡模式后需重启电脑。",
                _ => "更改显卡模式后需重启电脑。",
            };
            self.text(note, b(r.x + 20., r.y + 98., r.w - 40., 28.), 0, c.muted, 0);
            for (i, (action, name)) in [
                (SetMux(false), "混合"),
                (SetMux(true), "独显直连"),
                (ReadMux, "重新读取"),
            ]
            .into_iter()
            .enumerate()
            {
                let rect = b(r.x + 20. + i as f32 * 142., r.y + 154., 132., 40.);
                if s.interactive(Action::Panel(action)) {
                    self.pill(
                        Action::Panel(action),
                        rect,
                        name,
                        matches!(action,SetMux(on) if Some(on)==m.selected_discrete),
                    );
                } else {
                    self.disabled_control(rect, name);
                }
            }
            return;
        }
        if s.windows_panel() && !s.integrated {
            self.text(
                "未确认可切换的显卡模式。下方显示设置可独立使用。",
                b(r.x + 20., r.y + 86., r.w - 40., 44.),
                1,
                c.muted,
                0,
            );
            return;
        }
        if let Some(enabled) = s.soft_lock() {
            let (hint, button, action) = if enabled {
                ("已手动解锁纯核显（高风险）", "恢复锁定", Action::IgpuRelock)
            } else {
                (
                    "纯核显已锁定，解锁后切换可能导致开机黑屏",
                    "解锁纯核显…",
                    Action::IgpuOpen,
                )
            };
            let area = b(r.x + 146., r.y + 10., r.w - 310., 34.);
            self.text(hint, area, 0, c.text, 2);
            if !self.artwork {
                self.l.descriptions.push(("gpu/lock", area, hint.into()));
            }
            if !s.confirming_unlock() {
                self.pill(
                    action,
                    b(r.x + r.w - 150., r.y + 10., 132., 34.),
                    button,
                    false,
                );
            }
        } else if s.candidate && !s.integrated {
            self.text(
                s.switching.candidate_label(),
                b(r.x + 150., r.y + 11., r.w - 168., 32.),
                0,
                c.muted,
                2,
            );
        }
        if s.integrated {
            self.icon(
                "gpu-integrated",
                r.x + 24.,
                r.y + HEADER + 54.,
                54.,
                false,
                true,
            );
            self.text(
                "集成显卡",
                b(r.x + 96., r.y + HEADER + 48., r.w - 120., 33.),
                4,
                c.text,
                0,
            );
            self.text(
                "此机型不支持三模切换",
                b(r.x + 96., r.y + HEADER + 82., r.w - 120., 27.),
                1,
                c.muted,
                0,
            );
            return;
        }
        if s.confirming_unlock() {
            let y = r.y + HEADER;
            let lines = [
                "仅限已在 BIOS 确认支持纯核显直连的 7745HX / 7945HX 机型。",
                "主板没有核显直连旁路时，切换后可能开机黑屏。",
                "请先准备好清除 CMOS 的恢复手段。解锁不会立即切换显卡。",
            ];
            for (index, line) in lines.iter().enumerate() {
                self.text(
                    *line,
                    b(r.x + 18., y + index as f32 * 24., r.w - 36., 24.),
                    1,
                    c.text,
                    1,
                );
            }
            if !self.artwork {
                self.l.descriptions.push((
                    "gpu/unlock-risk",
                    b(r.x + 18., y, r.w - 36., 72.),
                    lines.join(" "),
                ))
            }
            let x = r.x + r.w / 2.;
            self.pill(
                Action::IgpuCancel,
                b(x - 166., y + 84., 108., 36.),
                "取消",
                false,
            );
            self.pill(
                Action::IgpuConfirm,
                b(x - 46., y + 84., 212., 36.),
                "确认承担风险并解锁",
                false,
            );
        } else {
            let targets = s.switching.visible_targets();
            let count = targets.len() as f32;
            let third = (r.w - 36. - 2. * 12.) / 3.;
            let unit = if count == 2. {
                third.max(264.).min((r.w - 48.) / 2.)
            } else {
                third
            };
            let left = r.x + (r.w - unit * count - 12. * (count - 1.)) / 2.;
            for (column, i) in targets.enumerate() {
                let (icon, lines) = MODES[i];
                let card = b(
                    left + column as f32 * (unit + 12.),
                    r.y + HEADER,
                    unit,
                    132.,
                );
                let enabled = s.interactive(Action::Gpu(i));
                self.button(
                    Action::Gpu(i),
                    card,
                    s.gpu == i
                        && s.switching.status.confirmed()
                        && s.switching.status != openme_model::GpuStatus::RunningOnly,
                );
                if !enabled && !self.artwork {
                    self.l.descriptions.push((
                        ["gpu/locked-i", "gpu/locked-h", "gpu/locked-d"][i],
                        card,
                        format!("{}，不可切换", GPU[i]),
                    ));
                }
                self.icon(
                    icon,
                    card.x + unit / 2. - 17.,
                    card.y + 12.,
                    34.,
                    false,
                    true,
                );
                self.text(
                    GPU[i],
                    b(card.x, card.y + 50., unit, 24.),
                    2,
                    if enabled { c.text } else { c.muted },
                    1,
                );
                for (row, line) in lines.into_iter().enumerate() {
                    self.text(
                        line,
                        b(
                            card.x + 6.,
                            card.y + 79. + row as f32 * 19.,
                            unit - 12.,
                            19.,
                        ),
                        0,
                        c.muted,
                        1,
                    );
                }
            }
        }
        let run = s.details.prefs.running_gpu;
        let mut detail = None;
        let status = if !s.switching.status.confirmed() {
            if s.switching.status == openme_model::GpuStatus::PanelOnly {
                "内屏由 NVIDIA 驱动，切换模式未确认，仅监测"
            } else if s.switching.status == openme_model::GpuStatus::BalanceFailed {
                "独显已关闭，均衡未确认，请手动选择均衡"
            } else {
                "显卡状态待确认，请刷新状态"
            }
            .into()
        } else {
            if s.switching.status == openme_model::GpuStatus::RunningOnly {
                detail = Some("·  启动项未确认".to_owned());
            } else if run != s.gpu {
                detail = Some(format!("·  目标：{}  ·  待重启", GPU[s.gpu]));
            }
            format!("当前运行：{}", GPU[run])
        };
        let y = r.y + r.h - 48.;
        let area = b(r.x + 18., y, r.w - 150., 34.);
        if s.candidate && !self.artwork {
            let spoken = match &detail {
                Some(note) => format!("{status}  {note}"),
                None => status.clone(),
            };
            self.l.descriptions.push(("gpu/status", area, spoken));
        }
        // Keep the CJK run independent of the optional Latin separators:
        // DirectWrite centers each line using the metrics of all its fonts.
        let width = if s.switching.status.confirmed() {
            116.
        } else {
            area.w
        };
        self.text(status, b(area.x, y, width, area.h), 0, c.muted, 0);
        if let Some(note) = detail {
            self.text(
                note,
                b(area.x + width, y, area.w - width, area.h),
                0,
                c.muted,
                0,
            );
        }
        self.pill(
            Action::ReadGpu,
            b(r.x + r.w - 106., y, 88., 34.),
            "刷新状态",
            false,
        );
    }

    // Both cards share their outer edges. Each divider is also the start of a row.
    fn display_rows<const N: usize>(
        &mut self,
        r: Box2,
        icon: &str,
        title: &str,
        heights: [f32; N],
    ) -> [Box2; N] {
        self.section(r, icon, title);
        let mut top = HEADER;
        std::array::from_fn(|i| {
            let height = heights[i];
            let row = b(r.x + 18., r.y + top, r.w - 36., height);
            self.panel(b(row.x, row.y, row.w, 1.), 0., self.c.edge, None);
            top += height;
            row
        })
    }

    fn display_label(&mut self, r: Box2, reserved: f32, title: &str, lines: [&str; 2]) {
        let c = self.c;
        let width = r.w - reserved - 8.;
        let note = lines.concat();
        let wrap = (title == ACM_LABEL && lines == HDR_NOTE)
            || width < note.chars().count() as f32 * 12. + 2.;
        let y = r.y + (r.h - if wrap { 58. } else { 40. }) / 2.;
        self.text(title, b(r.x, y, width, 22.), 1, c.text, 0);
        if wrap {
            for (i, line) in lines.into_iter().enumerate() {
                self.text(
                    line,
                    b(r.x, y + 22. + 18. * i as f32, width, 18.),
                    0,
                    c.muted,
                    0,
                );
            }
        } else {
            self.text(note, b(r.x, y + 22., width, 18.), 0, c.muted, 0);
        }
    }

    fn display_select(&mut self, a: Action, r: Box2, label: &str, detail: Option<&str>) {
        let c = self.c;
        self.button(a, r, false);
        let y = r.y + (r.h - if detail.is_some() { 40. } else { 22. }) / 2.;
        self.text(label, b(r.x + 12., y, r.w - 44., 22.), 1, c.text, 0);
        if let Some(detail) = detail {
            self.text(detail, b(r.x + 12., y + 22., r.w - 44., 18.), 0, c.muted, 0);
        }
        self.chevron(r);
    }

    fn monitor_controls(&mut self, [brightness, presets, rate, auto]: [Box2; 4]) {
        let c = self.c;
        let s = self.s;
        let x = brightness.x;
        let y = brightness.y;
        let w = brightness.w;
        let right = x + w;
        self.text("屏幕亮度", b(x, y + 14., w - 110., 34.), 1, c.text, 0);
        if !s.brightness_available() {
            self.text(
                s.wording("不可用", "—"),
                b(right - 100., y + 14., 100., 34.),
                1,
                c.muted,
                2,
            );
        } else {
            self.numeric_field(
                NumericField::Brightness,
                b(right - 100., y + 14., 78., 34.),
                s.value,
                true,
            );
            self.text("%", b(right - 20., y + 14., 20., 34.), 0, c.muted, 2);
        }
        self.slider(
            Action::Slider,
            b(x, y + 52., w, 32.),
            BRIGHTNESS_RANGE.ratio(s.value),
        );
        self.text("10 %", b(x, y + 88., 64., 20.), 0, c.muted, 0);
        self.text("100 %", b(right - 64., y + 88., 64., 20.), 0, c.muted, 2);

        self.text(
            "亮度预设",
            b(x, presets.y, w - 188., presets.h),
            1,
            c.text,
            0,
        );
        for (i, v) in [25, 60, 100].into_iter().enumerate() {
            let r = b(
                right - 180. + 62. * i as f32,
                presets.y + (presets.h - 34.) / 2.,
                56.,
                34.,
            );
            let text = format!("{v}%");
            if s.brightness_available() {
                self.pill(Action::Preset(v), r, &text, false);
            } else {
                self.disabled_control(r, &text);
            }
        }
        let width = (w * 0.40).clamp(116., 160.);
        let single = format!("仅支持 {}", s.rate_text());
        self.display_label(
            rate,
            width,
            "屏幕刷新率",
            if s.hz == 0 || s.rates.is_empty() {
                ["未确认可切换的", "刷新率"]
            } else if s.single_rate() {
                ["当前分辨率", &single]
            } else if !s.rates.contains(&s.hz) {
                ["当前刷新率不在", "可切换列表，暂不可切换"]
            } else if s.released() {
                ["已释放硬件接管", ""]
            } else {
                ["切换后可试用 15 秒，", "未确认将自动还原"]
            },
        );
        let select = b(right - width, rate.y + (rate.h - 36.) / 2., width, 36.);
        if s.rate_enabled(Action::ChangeRate) {
            self.display_select(Action::ChangeRate, select, &s.rate_text(), None);
        } else {
            self.disabled_control(select, &s.rate_text());
        }
        let target = s.low_target().map(|hz| format!("拔电降至 {hz} Hz，"));
        self.display_label(
            auto,
            44.,
            "拔电自动低刷",
            if s.released() {
                ["硬件接管已释放，", "自动低刷已暂停"]
            } else if s.hz == 0 || !s.rates.contains(&s.hz) {
                ["未确认可用档位，", "自动低刷已暂停"]
            } else if let Some(ref label) = target {
                [label, "插电恢复原档"]
            } else {
                ["当前无更低", "刷新率档位"]
            },
        );
        if !s.rate_enabled(Action::LowRefresh) {
            let y = auto.y + (auto.h - 23.) / 2.;
            self.panel(b(right - 40., y, 40., 23.), 12., c.subtle, Some(c.edge));
            self.panel(b(right - 36., y + 4., 15., 15.), 7.5, c.muted, None);
            return;
        }
        self.toggle(
            Action::LowRefresh,
            right - 40.,
            auto.y + (auto.h - 23.) / 2.,
            s.low,
        );
    }

    fn calibration_controls(&mut self, [filter, color, icc, import, acm]: [Box2; 5]) {
        let prefs = &self.s.details.prefs;
        let right = filter.x + filter.w;
        self.display_label(
            filter,
            44.,
            "屏幕色彩增强",
            if self.s.candidate {
                ["全局滤镜", "影响所有显示器"]
            } else {
                ["全局滤镜，", "影响所有显示器。"]
            },
        );
        self.toggle(
            Action::Filter,
            right - 40.,
            filter.y + (filter.h - 23.) / 2.,
            prefs.filter,
        );
        let action = Action::Go(Page::Color);
        let link = b(right - 72., color.y + (color.h - 34.) / 2., 72., 34.);
        self.display_label(
            color,
            link.w,
            "调色控制",
            ["色温、饱和度、", "对比度与 Gamma"],
        );
        self.view_link(action, link);
        use openme_model::icc::{IccReason, IccStage};
        let d = &self.s.details;
        let status = d.icc_status;
        let active = d
            .icc_catalog
            .as_ref()
            .and_then(|c| c.entries.iter().find(|e| e.active))
            .map(|e| e.label.text());
        let detail = match status.stage {
            IccStage::Unavailable | IccStage::Unconfirmed => match status.reason {
                IccReason::Panel => "无可用物理内屏",
                IccReason::Hdr => "HDR 下不可用",
                IccReason::AmbiguousColor => "色彩模式未确认",
                IccReason::Unsupported => "系统不支持",
                IccReason::Scope => "颜色作用域不可用",
                IccReason::Conflict => "关联已变化",
                _ => "未确认",
            },
            _ if !self.s.candidate => "隔离模拟",
            _ if prefs.filter => "切换将关滤镜",
            _ if status.filter_forced_off => "已自动关滤镜",
            IccStage::Applied => "已确认生效",
            _ => "物理内屏",
        };
        let width = (icc.w * 0.47).clamp(144., 174.);
        self.display_label(
            icc,
            width,
            "内屏 ICC",
            if self.s.candidate {
                ["由系统", "持续保留"]
            } else {
                ["仅模拟", "不写系统"]
            },
        );
        let box_icc = b(right - width, icc.y + (icc.h - 56.) / 2., width, 56.);
        let ready = status.ready() && d.icc_catalog.is_some();
        if ready
            && d.icc_catalog
                .as_ref()
                .is_some_and(|c| !c.entries.is_empty())
        {
            self.display_select(
                Action::IccPreset,
                box_icc,
                active.as_deref().unwrap_or("系统默认"),
                Some(detail),
            );
        } else {
            self.text(
                if ready { "系统默认" } else { detail },
                box_icc,
                1,
                self.c.muted,
                2,
            );
        }
        let (y, w) = icc_actions(import);
        if ready {
            let restore = status.stage == IccStage::Applied;
            let x = if restore {
                right - 2. * w - 8.
            } else {
                right - w
            };
            self.pill(Action::Icc, b(x, y, w, 34.), "导入 ICC", false);
            if restore {
                self.pill(
                    Action::RestoreIcc,
                    b(right - w, y, w, 34.),
                    "还原原默认",
                    false,
                );
            }
        } else if status.stage == IccStage::Unconfirmed {
            self.pill(Action::ReadIcc, b(right - w, y, w, 34.), "重试", false);
        } else if status.stage == IccStage::Unavailable {
            self.text(
                if status.reason == IccReason::Hdr {
                    "关闭 HDR 后可设置内屏 ICC"
                } else {
                    "内屏配置当前不可用"
                },
                import,
                0,
                self.c.muted,
                2,
            );
        }
        let note = acm_note(status);
        self.display_label(acm, ACM_RESERVED, ACM_LABEL, note);
        if note == HDR_NOTE {
            self.l.descriptions.push((
                "display/acm-hdr",
                acm,
                format!("{ACM_LABEL}，{}", note.concat()),
            ));
        }
        let y = acm.y + (acm.h - 23.) / 2.;
        if ready && status.acm.writable() {
            self.toggle(Action::Acm, right - 40., y, status.acm.enabled);
        } else {
            self.panel(
                b(right - 40., y, 40., 23.),
                12.,
                self.c.subtle,
                Some(self.c.edge),
            );
            let x = if status.acm.enabled {
                right - 19.
            } else {
                right - 36.
            };
            self.panel(b(x, y + 4., 15., 15.), 7.5, self.c.muted, None);
        }
    }
}

const HDR_NOTE: [&str; 2] = ["开启 HDR 时不可用，", "请先在系统设置关闭 HDR"];
fn acm_note(status: openme_model::icc::IccStatus) -> [&'static str; 2] {
    use openme_model::icc::{ColorMode, IccScope};
    let a = status.acm;
    if status.reason == openme_model::icc::IccReason::Hdr {
        return HDR_NOTE;
    }
    let mode = match a.mode {
        ColorMode::Hdr => return HDR_NOTE,
        ColorMode::Unknown => "状态待确认",
        _ if a.limited => "受系统策略限制",
        _ if !a.supported => "系统不支持",
        _ if !a.setter => "系统开关不可用",
        ColorMode::Sdr if a.pending() => "已设待生效（SDR）",
        ColorMode::Wcg if a.pending() => "已设待生效（广色域）",
        ColorMode::Sdr => "SDR",
        ColorMode::Wcg => "广色域",
    };
    let scope = match status.scope {
        IccScope::System => " · 所有用户",
        IccScope::User => " · 当前用户",
        IccScope::Simulated => " · 隔离模拟",
        IccScope::Unknown => "",
    };
    [mode, scope]
}

fn icc_actions(row: Box2) -> (f32, f32) {
    (row.y + (row.h - 34.) / 2., ((row.w - 8.) / 2.).min(124.))
}
#[test]
fn icc_buttons_fit_compact_display() {
    let row = b(0., 0., 264., CALIBRATION[3]);
    let (y, w) = icc_actions(row);
    for dpi in [96, 120, 144, 168, 192] {
        let scale = dpi as f32 / 96.;
        assert!(y >= 0. && y + 34. <= row.h && w >= 5. * 14.);
        assert!(2. * w + 8. <= row.w && (w * scale).ceil() < ((w + 8.) * scale).floor());
        assert!(CALIBRATION[4] >= 58.);
        for line in HDR_NOTE {
            assert!(
                ((line.chars().count() as f32 * 12. + 2.) * scale).ceil() <= (208. * scale).floor()
            );
        }
    }
}
#[test]
fn compact_calibration_labels_and_switch_fit_five_rows() {
    use openme_model::icc::*;
    assert_eq!(CALIBRATION.iter().sum::<f32>(), LOWER - HEADER);
    let mut status = IccStatus {
        scope: IccScope::System,
        acm: AcmStatus {
            supported: true,
            setter: true,
            mode: ColorMode::Wcg,
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(acm_note(status).concat(), "已设待生效（广色域） · 所有用户");
    for dpi in [96, 120, 144, 168, 192] {
        let scale = dpi as f32 / 96.;
        let width = 264. - ACM_RESERVED - 8.;
        let note = acm_note(status).concat();
        for text_width in [
            ACM_LABEL.chars().count() as f32 * 14.,
            note.chars().count() as f32 * 12. + 2.,
        ] {
            assert!((text_width * scale).ceil() <= (width * scale).floor());
        }
        assert!((width * scale).ceil() < ((264. - 40.) * scale).floor());
        assert!(CALIBRATION[4] >= 58. && CALIBRATION[4] > 23.);
    }
    status.acm.enabled = true;
    status.scope = IccScope::User;
    assert_eq!(acm_note(status).concat(), "广色域 · 当前用户");
    status.acm.limited = true;
    assert_eq!(acm_note(status)[0], "受系统策略限制");
}

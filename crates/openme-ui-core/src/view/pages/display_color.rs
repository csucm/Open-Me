//! The isolated editor shows confirmed settings, never a synthetic display preview.
use super::*;
use openme_model::{ColorStage, UNIT};

#[derive(Clone, Copy)]
pub(super) struct ColorLayout {
    pub(super) top: f32,
    pub(super) bottom: f32,
    header: f32,
    gap: f32,
    controls: f32,
}
impl ColorLayout {
    pub(super) fn new(h: f32) -> Self {
        let t = ((h - 584.) / 256.).clamp(0., 1.);
        Self {
            top: 150. + 15. * t,
            bottom: 12. + 12. * t,
            header: 96. + 30. * t,
            gap: 12. + 4. * t,
            controls: 310. + 156. * t,
        }
    }
    pub(super) fn height(self) -> f32 {
        self.header + self.gap + self.controls
    }
}

impl Details {
    fn color_note(&self, candidate: bool) -> &'static str {
        if self.color_dragging || self.pending_color.is_some() {
            "正在调整"
        } else if self.color_unconfirmed {
            "提交未确认"
        } else if candidate {
            "当前预设"
        } else {
            "隔离内存已保存"
        }
    }
}

#[test]
fn color_note_survives_flush_and_clears_even_without_a_final_value() {
    let mut d = Details::default();
    assert_eq!(d.color_note(true), "当前预设");
    d.color_dragging = true;
    assert_eq!(d.color_note(true), "正在调整");
    for value in [4200, 4300, 4400] {
        d.pending_color = Some((0, value));
        assert_eq!(d.color_note(true), "正在调整");
        d.pending_color.take();
        assert_eq!(d.color_note(true), "正在调整");
    }
    d.color_dragging = false;
    assert_eq!(d.color_note(true), "当前预设");
    d.pending_color = Some((0, 4500));
    assert_eq!(d.color_note(true), "正在调整");
    d.pending_color = None;
    assert_eq!(d.color_note(true), "当前预设");
    d.color_unconfirmed = true;
    assert_eq!(d.color_note(true), "提交未确认");
}

impl Ui<'_> {
    pub(super) fn color_page(&mut self, x: f32, y: f32, w: f32, g: ColorLayout) {
        let c = self.c;
        let d = &self.s.details;
        let prefs = &d.prefs;
        let profile = prefs.color.selected;
        let factory = profile.factory();
        let adjusted = factory.is_some_and(|values| values != *prefs.color.active());
        let right = x + w;
        self.section(b(x, y, w, g.header), "display", "屏幕色彩增强");

        let select = b(x + 174., y + 10., 166., 34.);
        self.button(
            Action::ColorPreset,
            select,
            self.s
                .menu
                .as_ref()
                .is_some_and(|m| m.owner == Action::ColorPreset),
        );
        self.text(
            profile.name(),
            b(select.x + 13., select.y, 122., 34.),
            2,
            c.text,
            0,
        );
        self.icon(
            "utility-chevron",
            select.x + 140.,
            select.y + 10.,
            14.,
            false,
            true,
        );
        if adjusted {
            let tag = b(select.x + 178., y + 14., 68., 26.);
            self.panel(tag, 13., c.tint, None);
            self.text("已调整", tag, 5, c.accent, 1);
        }
        self.text(
            if self.s.candidate && d.color_unconfirmed {
                "未确认，点按关闭"
            } else if prefs.filter {
                "全局滤镜已开启"
            } else {
                "全局滤镜已关闭"
            },
            b(right - 197., y + 10., 119., 34.),
            1,
            if prefs.filter { c.text } else { c.muted },
            2,
        );
        self.toggle(Action::Filter, right - 60., y + 15., prefs.filter);

        let line = y + 54. + (g.header - 96.) * 0.33;
        self.panel(b(x + 18., line, w - 36., 1.), 0., c.edge, None);
        let memory = d.color_note(self.s.candidate);
        let state = |stage| match stage {
            ColorStage::Off if self.s.candidate && !d.color_unconfirmed => "已关闭",
            _ if d.color_unconfirmed => "未确认",
            ColorStage::Off => "模拟关闭",
            ColorStage::Simulated => "模拟开启",
            ColorStage::Confirmed => "已确认",
            ColorStage::Unavailable => "不可用",
            ColorStage::Unconfirmed => "未确认",
        };
        let labels = [
            memory.to_owned(),
            format!("矩阵 · {}", state(d.color_status.matrix)),
            if d.color_status.gamma == ColorStage::Unavailable && !d.color_unconfirmed {
                "Gamma 仅单屏 SDR 可用".to_owned()
            } else {
                format!("Gamma · {}", state(d.color_status.gamma))
            },
            "ICC · 仅物理内屏".to_owned(),
        ];
        let col = (w - 36.) / 4.;
        for (i, label) in labels.into_iter().enumerate() {
            let cell = b(
                x + 18. + i as f32 * col,
                line + 1.,
                col,
                y + g.header - line - 1.,
            );
            if i > 0 {
                self.panel(
                    b(cell.x, cell.y + cell.h / 2. - 7., 1., 14.),
                    0.,
                    c.edge,
                    None,
                );
            }
            if i == 3 && self.s.candidate {
                self.text(
                    "启动恢复",
                    b(cell.x + 4., cell.y, cell.w - 60., cell.h),
                    5,
                    c.muted,
                    1,
                );
                self.toggle(
                    Action::Service(ServiceAction::Pref(
                        openme_model::service::Preference::RestoreFilter,
                    )),
                    cell.x + cell.w - 52.,
                    cell.y + cell.h / 2. - 12.,
                    d.options.restore_filter,
                );
                continue;
            }
            self.text(
                label,
                cell,
                0,
                if i == 0 && (d.color_dragging || d.pending_color.is_some() || d.color_unconfirmed)
                {
                    c.accent
                } else {
                    c.muted
                },
                1,
            );
        }

        let half = (w - 16.) / 2.;
        let left = b(x, y + g.header + g.gap, half, g.controls);
        let gains = left.shift(half + 16., 0.);
        self.section(left, "brightness", "基础调色");
        self.section(gains, "lighting", "RGB 独立增益");
        let row = (g.controls - 60.) / 4.;
        for i in 0..7 {
            let card = if i < 4 { left } else { gains };
            self.color_parameter(
                b(
                    card.x + 18.,
                    card.y + 50. + (i % 4) as f32 * row,
                    half - 36.,
                    row,
                ),
                i,
            );
        }
        let tools = gains.y + 50. + 3. * row;
        self.panel(b(gains.x + 18., tools, half - 36., 1.), 0., c.edge, None);
        let button_y = tools + (row - 32.) / 2.;
        let reset = b(gains.x + 18., button_y, 116., 32.);
        if factory.is_some() && adjusted {
            self.pill(Action::ResetColor, reset, "恢复当前预设", false);
        } else {
            self.panel(reset, 9., c.subtle, None);
            self.text("恢复当前预设", reset, 1, c.muted, 1);
        }
        for (i, (action, label)) in [(Action::ColorImport, "导入"), (Action::ColorExport, "导出")]
            .into_iter()
            .enumerate()
        {
            self.pill(
                action,
                b(right - 154. + i as f32 * 72., button_y, 64., 32.),
                label,
                false,
            );
        }
    }
    fn color_parameter(&mut self, r: Box2, index: usize) {
        let c = self.c;
        let action = Action::Knob(Knob::Color(index));
        let Some((value, range)) = action.range(self.s) else {
            return;
        };
        let title = [
            "色温",
            "饱和度",
            "对比度",
            "Gamma",
            "红色增益",
            "绿色增益",
            "蓝色增益",
        ][index];
        let ink = if self.s.contrast {
            c.accent
        } else {
            match index {
                4 => {
                    if self.s.dark {
                        0xff8991
                    } else {
                        0xd14c5e
                    }
                }
                5 => {
                    if self.s.dark {
                        0x61ccab
                    } else {
                        0x208765
                    }
                }
                6 => {
                    if self.s.dark {
                        0x82afff
                    } else {
                        0x4175d2
                    }
                }
                _ => c.accent,
            }
        };
        let top = r.y + (r.h - 60.) * 0.40;
        self.text(title, b(r.x, top, 82., 28.), 1, c.text, 0);
        if index == 0 {
            self.text("低暖 · 高冷", b(r.x + 40., top, 92., 28.), 0, c.muted, 0);
        }
        let readout = if index == 0 {
            format!("{value} K")
        } else {
            format!("{:.2}", value as f64 / UNIT as f64)
        };
        let right = r.x + r.w;
        self.text(readout, b(right - 104., top, 76., 28.), 2, c.text, 1);
        for (direction, offset, sign) in [(-1, 132., "−"), (1, 28., "+")] {
            let enabled = if direction < 0 {
                value > range.0
            } else {
                value < range.1
            };
            let button = b(right - offset, top, 28., 28.);
            if enabled {
                self.button(Action::ColorStep(index, direction), button, false);
            } else {
                self.panel(button, 9., c.subtle, None);
            }
            self.text(sign, button, 2, if enabled { c.text } else { c.muted }, 1);
        }
        let hit = b(r.x - 8., top + 29. + (r.h - 60.) * 0.12, r.w + 16., 28.);
        let track = b(hit.x + 10., hit.y + 12., hit.w - 20., 4.);
        let fill = track.w * range.ratio(value);
        self.action(action, hit);
        self.panel(track, 2., c.edge, None);
        if fill > 0. {
            self.panel(b(track.x, track.y, fill, 4.), 2., ink, None);
        }
        let radius = if self.s.hover == Some(action) { 9. } else { 8. };
        let cx = track.x + fill;
        let cy = track.y + 2.;
        self.panel(
            b(cx - radius, cy - radius, 2. * radius, 2. * radius),
            radius,
            ink,
            None,
        );
        self.panel(b(cx - 3.5, cy - 3.5, 7., 7.), 3.5, c.card, None);
    }
}

use super::*;
use openme_model::service::Community;

struct Body {
    text: String,
    width: f32,
    dpi: u32,
    height: f32,
    layout: IDWriteTextLayout,
}
pub struct UpdateDialog {
    pub return_to: Action,
    pub scroll: f32,
    pub drag: Option<f32>,
    body: Option<Body>,
}
#[derive(Clone, Copy, Default)]
pub struct UpdateScroll {
    pub track: Box2,
    pub thumb: Box2,
    pub max: f32,
    pub page: f32,
}
impl UpdateScroll {
    pub fn position(self, y: f32, grab: f32) -> f32 {
        let travel = self.track.h - self.thumb.h;
        if travel <= 0. {
            0.
        } else {
            ((y - self.track.y - grab) / travel).clamp(0., 1.) * self.max
        }
    }
    fn new(track: Box2, height: f32, offset: f32) -> Self {
        let max = (height - track.h).max(0.);
        let h = (track.h * track.h / height.max(track.h))
            .max(28.)
            .min(track.h);
        let y = track.y + (track.h - h) * offset.clamp(0., max) / max.max(1.);
        Self {
            track,
            thumb: b(track.x, y, track.w, h),
            max,
            page: (track.h - 22.).max(22.),
        }
    }
}
fn width(w: f32) -> f32 {
    (w - 40.).clamp(1., 648.)
}
fn notes(v: &Community) -> &str {
    if v.notes.is_empty() {
        "此版本未提供更新说明，可打开发布页查看详情。"
    } else {
        &v.notes
    }
}
impl UpdateDialog {
    pub fn new(return_to: Action) -> Self {
        Self {
            return_to,
            scroll: 0.,
            drag: None,
            body: None,
        }
    }
    pub fn move_by(&mut self, delta: f32, range: UpdateScroll) {
        self.scroll = (self.scroll + delta).clamp(0., range.max)
    }
}
impl Fonts {
    pub(crate) unsafe fn measure_update(&self, s: &mut State, w: f32, dpi: u32) -> Result<()> {
        let Some(d) = &mut s.update_dialog else {
            return Ok(());
        };
        let text = notes(&s.community);
        let width = (width(w) - 84.).max(1.);
        if d.body
            .as_ref()
            .is_some_and(|c| c.width == width && c.dpi == dpi && c.text == text)
        {
            return Ok(());
        }
        if d.body.as_ref().is_some_and(|c| c.text != text) {
            d.scroll = 0.;
            d.drag = None;
        }
        let utf16 = text.encode_utf16().collect::<Vec<_>>();
        let layout = self
            .2
            .CreateTextLayout(&utf16, &self.0[1], width, 1_000_000.)?;
        layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
        layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
        layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut metrics)?;
        d.body = Some(Body {
            text: text.into(),
            width,
            dpi,
            height: metrics.height.ceil() + 4.,
            layout,
        });
        Ok(())
    }
}
fn amount(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1048576 {
        format!("{:.1} KiB", n as f64 / 1024.)
    } else {
        format!("{:.2} MiB", n as f64 / 1048576.)
    }
}
impl Ui<'_> {
    pub(crate) fn update_modal(&mut self, w: f32, h: f32) {
        let Some(d) = &self.s.update_dialog else {
            return;
        };
        let v = &self.s.community;
        let c = self.c;
        self.l.actions.clear();
        self.l.descriptions.clear();
        self.l.fills.clear();
        self.l.plots = Default::default();
        self.l.footer = 0.;
        self.l.live.clear();
        self.l.demand = Default::default();
        let (cw, ch) = (width(w), (h - 40.).clamp(1., 536.));
        let (x, y) = ((w - cw) / 2., (h - ch) / 2.);
        let right = x + cw - 24.;
        let bottom = y + ch;
        let card = b(x, y, cw, ch);
        if !self.s.contrast {
            self.l
                .cmd
                .push(Cmd::Translucent(b(0., 0., w, h), 0., 0x101620, 0.42));
            self.ambient_shadow(card, 14., false)
        }
        self.panel(
            card,
            14.,
            c.card,
            Some(if self.s.contrast { c.text } else { c.edge }),
        );
        let title = if v.version().is_empty() {
            "检查更新".into()
        } else {
            format!("Open-Me  {}", v.version())
        };
        self.text(title, b(x + 24., y + 15., cw - 48., 36.), 3, c.text, 0);
        let summary = if v.size == 0 {
            "当前版本  0.7.7".into()
        } else {
            format!(
                "当前版本  0.7.7    →    {}     ·     {}",
                v.version(),
                amount(v.size)
            )
        };
        let line = b(x + 24., y + 54., cw - 48., 22.);
        self.text(&summary, line, 1, c.muted, 0);
        self.l.descriptions.push(("UpdateVersion", line, summary));
        let label = if v.notes_truncated {
            "更新说明（内容较长，请在发布页查看全文）"
        } else {
            "更新说明"
        };
        self.text(label, b(x + 24., y + 86., cw - 154., 26.), 2, c.text, 0);
        let body = b(x + 24., y + 120., cw - 48., (ch - 254.).max(1.));
        self.panel(body, 8., c.bg, Some(c.edge));
        let viewport = b(
            body.x + 12.,
            body.y + 10.,
            body.w - 36.,
            (body.h - 20.).max(1.),
        );
        let track = b(right - 16., viewport.y, 14., viewport.h);
        let range = UpdateScroll::new(track, d.body.as_ref().map_or(0., |c| c.height), d.scroll);
        self.l.update_scroll = range;
        self.l
            .descriptions
            .push(("UpdateNotes", viewport, format!("{label}\n{}", notes(v))));
        if let Some(cache) = &d.body {
            self.l.cmd.push(Cmd::Clip(viewport));
            self.l.cmd.push(Cmd::UpdateBody(
                cache.layout.clone(),
                viewport.x,
                viewport.y - d.scroll.min(range.max),
                c.text,
            ));
            self.l.cmd.push(Cmd::Pop);
        }
        if range.max > 0. {
            self.panel(b(track.x + 5., track.y, 4., track.h), 2., c.edge, None);
            self.panel(
                b(range.thumb.x + 3., range.thumb.y, 8., range.thumb.h),
                4.,
                c.muted,
                None,
            );
            for (n, op, label) in [(0, UpdateUp, "上页"), (1, UpdateDown, "下页")] {
                self.pill(
                    A(op),
                    b(right - 104. + n as f32 * 54., y + 84., 50., 28.),
                    label,
                    false,
                );
            }
        }
        let downloading = matches!(
            v.phase,
            Phase::Downloading | Phase::Preparing | Phase::Verified | Phase::Cancelling
        );
        let status = if v.phase == Phase::Downloading {
            format!(
                "正在下载  {}%    ·    {} / {}",
                v.percent,
                amount(v.downloaded),
                amount(v.size)
            )
        } else if v.phase == Phase::Available {
            if v.skipped {
                "已跳过此版本，仍可手动下载安装。".into()
            } else {
                "下载并校验通过后，Open-Me 将安全退出并打开安装向导。".into()
            }
        } else {
            v.message()
        };
        let info = b(x + 24., bottom - 126., cw - 48., 26.);
        self.l
            .descriptions
            .push(("UpdateStatus", info, status.clone()));
        self.text(status, info, 1, c.text, 0);
        if downloading {
            self.l.descriptions.push((
                "UpdateProgress",
                b(x + 24., bottom - 94., cw - 48., 5.),
                format!("下载进度 {}%", v.percent),
            ));
            self.panel(b(x + 24., bottom - 94., cw - 48., 5.), 2.5, c.edge, None);
            if v.percent > 0 {
                self.panel(
                    b(
                        x + 24.,
                        bottom - 94.,
                        (cw - 48.) * v.percent as f32 / 100.,
                        5.,
                    ),
                    2.5,
                    c.accent,
                    None,
                )
            }
            self.text(
                "收起后仍会继续，校验通过后将退出并打开安装向导。",
                b(x + 24., bottom - 85., cw - 48., 20.),
                0,
                c.muted,
                0,
            );
        }
        let by = bottom - 55.;
        self.pill(A(Releases), b(x + 24., by, 96., 34.), "打开发布页", false);
        if downloading {
            if matches!(v.phase, Phase::Downloading | Phase::Preparing) {
                self.pill(
                    A(Stop),
                    b(right - 232., by, 108., 34.),
                    if v.phase == Phase::Preparing {
                        "取消安装"
                    } else {
                        "取消下载"
                    },
                    false,
                );
            }
            self.pill(
                A(UpdateClose),
                b(right - 114., by, 114., 34.),
                if v.phase == Phase::Downloading {
                    "后台下载"
                } else {
                    "收起"
                },
                true,
            );
        } else {
            if v.phase == Phase::Available && !v.skipped {
                self.pill(
                    A(UpdateSkip),
                    b(x + 128., by, 110., 34.),
                    "跳过此版本",
                    false,
                );
            }
            self.pill(A(UpdateClose), b(right - 218., by, 84., 34.), "稍后", false);
            if !v.busy() {
                let (op, label) = match v.phase {
                    Phase::Failed => (Check, "重新检查"),
                    Phase::Retry | Phase::Cancelled => (Download, "重试并安装"),
                    _ if v.key.is_empty() => (Check, "检查更新"),
                    _ => (Download, "下载并安装"),
                };
                self.pill(A(op), b(right - 124., by, 124., 34.), label, true);
            }
        }
        if self.s.keyboard {
            let rect = self.l.area(self.s.focus);
            if rect.w > 0. {
                self.l.cmd.push(Cmd::Stroke(
                    rect.inset(-2.),
                    8.,
                    if self.s.contrast { c.text } else { c.accent },
                    1.,
                    2.,
                ))
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scroll_clamps_and_drag_reaches_last_line() {
        let track = b(10., 25., 14., 200.);
        let range = UpdateScroll::new(track, 16384., 0.);
        let mut d = UpdateDialog::new(A(Notes));
        d.move_by(-100., range);
        assert_eq!(d.scroll, 0.);
        d.move_by(f32::MAX, range);
        assert_eq!(d.scroll, range.max);
        assert_eq!(range.position(225., 0.), range.max);
        assert_eq!(range.position(-1., 0.), 0.);
        assert_eq!(UpdateScroll::new(track, 10., 0.).max, 0.);
    }
    #[test]
    fn modal_actions_follow_phase_and_never_expose_background() {
        let mut s = State::default();
        s.community.key = "0.7.7-hash".into();
        s.update_dialog = Some(UpdateDialog::new(A(Notes)));
        for phase in [
            Phase::Available,
            Phase::Downloading,
            Phase::Preparing,
            Phase::Cancelled,
            Phase::Retry,
            Phase::Verified,
            Phase::Failed,
        ] {
            s.community.phase = phase;
            let layout = Layout::new(true, 920., 600., &s);
            assert!(layout.actions.iter().all(|(a, _)| matches!(
                a,
                A(UpdateClose | UpdateSkip | Check | Download | Releases | Stop)
            )));
            assert_eq!(
                layout.area(A(Stop)).w > 0.,
                matches!(phase, Phase::Downloading | Phase::Preparing)
            );
            assert!(layout.area(A(UpdateClose)).w > 0.);
        }
    }
}

use super::*;
use openme_model::mini::MiniLayoutV1;
use MiniAction::*;

const BAR: f32 = 72.;
const FRAME: f32 = 400.;
const STAGE_TOP: f32 = 54.;
pub(super) struct Workspace {
    side: bool,
    stage: f32,
    scale: f32,
    canvas: f32,
    library: f32,
}
impl Workspace {
    fn stage_height(&self) -> f32 {
        STAGE_TOP + self.canvas * self.scale + 18.
    }
    pub(super) fn height(&self) -> f32 {
        BAR + if self.side {
            self.stage_height().max(self.library)
        } else {
            self.stage_height() + 18. + self.library
        }
    }
}
fn layout(s: &State) -> &MiniLayoutV1 {
    s.details
        .mini_edit
        .as_ref()
        .map_or(&s.mini.effective, |d| &d.value)
}
pub(super) fn workspace(s: &State, w: f32) -> Workspace {
    let side = w >= 640.;
    let stage = if side { w - 278. } else { w };
    let scale = ((stage - 32.) / FRAME).clamp(0., 0.75);
    let v = layout(s);
    let edit = s.details.mini_edit.is_some();
    let rows = if v.top.is_empty() {
        34.
    } else {
        v.top
            .iter()
            .map(|&k| MiniGeometry(s).card(k).2 + 6. + if edit { 26. } else { 0. })
            .sum()
    };
    // 12 inset, caption, rows, optional add, quick heading, slots and status.
    let canvas = 40. + rows + if edit { 40. + 22. } else { 0. } + 28. + 50. + 6. + 22. + 12.;
    let library = if edit { 522. } else { 146. };
    Workspace {
        side,
        stage,
        scale,
        canvas,
        library,
    }
}
// Lift only moving draw commands out of the local preview clip. Hit boxes stay in
// their original coordinate system, including while dragging between the boards.
struct Layer {
    commands: Vec<Cmd>,
    transform: PreviewTransform,
    rect: Box2,
    held: bool,
}
impl Ui<'_> {
    fn finish_mini_item(
        &mut self,
        d: &MiniDraft,
        k: Slot,
        r: Box2,
        start: usize,
        layers: &mut Vec<Layer>,
    ) {
        let selected = d.selected == Some(k);
        let hot = self.s.hover == Some(Action::Mini(Row(k)));
        if selected || hot {
            self.l.cmd.push(Cmd::Translucent(
                r,
                9.,
                self.c.accent,
                if selected { 0.105 } else { 0.05 },
            ));
        }
        let Some((dest, held)) = d.painted_slot(k) else {
            return;
        };
        let scale = (dest.w / r.w).min(dest.h / r.h);
        let rect = b(
            dest.x + (dest.w - r.w * scale) / 2.,
            dest.y + (dest.h - r.h * scale) / 2.,
            r.w * scale,
            r.h * scale,
        );
        let transform = PreviewTransform {
            x: rect.x - r.x * scale,
            y: rect.y - r.y * scale,
            scale,
        };
        let commands = self.l.cmd.split_off(start);
        self.panel(r, 9., self.c.subtle, None);
        layers.push(Layer {
            commands,
            transform,
            rect,
            held,
        });
    }

    pub(super) fn mini_editor(&mut self, x: f32, y: f32, w: f32) {
        let s = self.s;
        let d = s.details.mini_edit.as_ref();
        let v = layout(s);
        let g = workspace(s, w);
        self.mini_bar(x, y, w, d);
        let y = y + BAR;
        self.section(b(x, y, g.stage, g.stage_height()), "display", "小面板预览");
        let t = PreviewTransform {
            x: x + (g.stage - FRAME * g.scale) / 2.,
            y: y + STAGE_TOP,
            scale: g.scale,
        };
        let frame = t.map(b(0., 0., FRAME, g.canvas));
        let quick = v.quick.iter().flatten().count();
        self.l.descriptions.push((
            "MiniPreview",
            frame,
            format!(
                "静态预览，上方磁贴 {} 个，快捷控制 {} / 6",
                v.top.len(),
                quick
            ),
        ));
        self.l.cmd.push(Cmd::Clip(frame));
        self.l.cmd.push(Cmd::Preview(Some(t)));
        let start = self.l.actions.len();
        let mut layers = Vec::new();
        self.mini_canvas(v, d, g.canvas, &mut layers);
        // Hit testing, keyboard focus and UIA consume the same transformed DIP boxes.
        for (_, rect) in &mut self.l.actions[start..] {
            *rect = t.map(*rect);
        }
        self.l.cmd.push(Cmd::Preview(None));
        self.l.cmd.push(Cmd::Pop);
        let lib = if g.side {
            // Keep the library within the stage as the last row scrolls into view.
            // This leaves both endpoints of a cross-board drag reachable at 600 DIP.
            let top = if self.l.height >= g.library + 48. && d.is_some() {
                y.max(40.).min(y + (g.stage_height() - g.library).max(0.))
            } else {
                y
            };
            b(x + g.stage + 18., top, 260., g.library)
        } else {
            b(x, y + g.stage_height() + 18., w, g.library)
        };
        if let Some(d) = d {
            self.mini_library(lib, d, &mut layers);
            layers.sort_by_key(|layer| layer.held);
            for layer in layers {
                if layer.held {
                    self.ambient_shadow(layer.rect, 10., false);
                    self.panel(layer.rect, 10., self.c.card, None);
                }
                self.l.cmd.push(Cmd::Preview(Some(layer.transform)));
                self.l.cmd.extend(layer.commands);
                self.l.cmd.push(Cmd::Preview(None));
            }
        } else {
            self.section(lib, "settings", "你的常用布局");
            self.text(
                "点击编辑，将常用控件放进小面板。",
                b(lib.x + 16., lib.y + 56., lib.w - 32., 24.),
                0,
                self.c.muted,
                0,
            );
            self.text(
                format!("上方磁贴 {} 个 · 快捷控制 {quick} / 6", v.top.len()),
                b(lib.x + 16., lib.y + 92., lib.w - 32., 24.),
                0,
                self.c.text,
                0,
            );
        }
    }
    fn mini_bar(&mut self, x: f32, y: f32, w: f32, d: Option<&MiniDraft>) {
        let c = self.c;
        let version = self.s.mini.replacement_version();
        let mut status = "当前布局 · 只读预览";
        if let Some(d) = d {
            if d.confirming {
                self.pill(Action::Mini(Back), b(x, y, 108., 34.), "返回编辑", false);
                self.pill(
                    Action::Mini(Confirm),
                    b(x + 120., y, 124., 34.),
                    "确认替换",
                    true,
                );
                status = "该版本无法识别，确认用当前草稿替换原布局？";
            } else {
                for (a, t, dx, width) in [
                    (Undo, "撤销", 0., 68.),
                    (Reset, "恢复默认", 76., 94.),
                    (Cancel, "取消", 178., 68.),
                    (Save, "保存布局", 254., 100.),
                ] {
                    let r = b(x + dx, y, width, 34.);
                    if a == Undo && !d.can_undo() {
                        self.panel(r, 9., c.subtle, None);
                        self.text(t, r, 1, c.muted, 1);
                    } else {
                        self.pill(Action::Mini(a), r, t, a == Save);
                    }
                }
                status = if d.value == self.s.mini.effective {
                    "与当前布局一致"
                } else {
                    "草稿未保存 · 保存后生效"
                };
            }
        } else {
            self.pill(Action::Mini(Begin), b(x, y, 108., 34.), "编辑布局", true);
        }
        if version.is_some() && !d.is_some_and(|v| v.confirming) {
            status = "布局版本未识别，当前显示默认布局。保存前需要确认替换。";
        }
        let status_box = b(x, y + 38., w, 24.);
        self.text(status, status_box, 0, c.muted, 0);
        self.l
            .descriptions
            .push(("MiniEditorStatus", status_box, status.into()));
    }
    fn mini_canvas(
        &mut self,
        v: &MiniLayoutV1,
        d: Option<&MiniDraft>,
        h: f32,
        layers: &mut Vec<Layer>,
    ) {
        let c = self.c;
        self.panel(b(0., 0., FRAME, h), 11., c.bg, Some(c.edge));
        self.text("Open-Me  MINI", b(12., 12., 180., 22.), 5, c.text, 0);
        self.text("−　□　×", b(240., 12., 148., 22.), 0, c.muted, 2);
        let mut y = 40.;
        if v.top.is_empty() {
            self.text(
                "还没有磁贴，添加常用的功能。",
                b(12., y, 376., 28.),
                0,
                c.muted,
                1,
            );
            y += 34.;
        }
        for (i, &id) in v.top.iter().enumerate() {
            let k = Slot::Top(id);
            let height = MiniGeometry(self.s).card(id).2;
            let start = self.l.cmd.len();
            let r = b(12., y, 376., height + 26.);
            if d.is_some() {
                self.action(Action::Mini(Row(k)), r);
                self.text(format!("⠿  {}", i + 1), b(16., y, 82., 22.), 0, c.muted, 0);
                for (j, (n, name, enabled)) in [
                    (-1, "↑", i > 0),
                    (1, "↓", i + 1 < v.top.len()),
                    (0, "×", true),
                ]
                .into_iter()
                .enumerate()
                {
                    let rect = b(298. + 30. * j as f32, y, 28., 23.);
                    if enabled {
                        self.plain_link(Action::Mini(Tool(k, n)), rect);
                    }
                    self.text(name, rect, 1, if enabled { c.text } else { c.muted }, 1);
                }
                y += 26.;
            }
            Ui {
                l: self.l,
                s: self.s,
                c,
                artwork: true,
            }
            .paint_mini_card(id, y, FRAME);
            if let Some(d) = d {
                self.finish_mini_item(d, k, r, start, layers);
            }
            y += height + 6.;
        }
        if d.is_some() {
            self.pill(
                Action::Mini(Add),
                b(12., y, 376., 34.),
                "＋ 添加上方磁贴",
                false,
            );
            y += 40.;
        }
        self.text("快捷控制 · 六个位置", b(12., y, 376., 22.), 0, c.muted, 0);
        y += 28.;
        let width = (FRAME - 24. - 20.) / 6.;
        let gap = if d.is_some() { 22. } else { 0. };
        for (i, q) in v.quick.iter().enumerate() {
            let x = 12. + (width + 4.) * i as f32;
            let start = self.l.cmd.len();
            let k = Slot::Quick(i);
            let r = b(x, y, width, 50. + gap);
            if let Some(q) = q {
                Ui {
                    l: self.l,
                    s: self.s,
                    c,
                    artwork: true,
                }
                .paint_quick(*q, x, y + gap, width);
            } else {
                self.panel(b(x, y + gap, width, 50.), 9., c.subtle, Some(c.edge));
                if d.is_some() {
                    self.text("＋", b(x, y + gap + 1., width, 24.), 2, c.muted, 1);
                    self.text("添加", b(x, y + gap + 24., width, 23.), 0, c.muted, 1);
                }
            }
            if let Some(d) = d {
                self.action(Action::Mini(Row(k)), r);
                self.text((i + 1).to_string(), b(x, y, width, 20.), 0, c.muted, 1);
                self.finish_mini_item(d, k, r, start, layers);
            }
        }
        y += gap + 56.;
        self.text(
            if self.s.candidate {
                self.s.mini_model_label()
            } else {
                "隔离模拟"
            },
            b(12., y, 224., 22.),
            0,
            c.muted,
            0,
        );
        self.text(
            self.s.connection_label(false),
            b(260., y, 128., 22.),
            0,
            c.muted,
            2,
        );
    }
    fn mini_library(&mut self, r: Box2, d: &MiniDraft, layers: &mut Vec<Layer>) {
        let c = self.c;
        self.section(r, "settings", "控件库");
        let x = r.x + 14.;
        let w = r.w - 28.;
        let y = r.y + 54.;
        for (i, label) in ["上方磁贴", "快捷按钮"].iter().enumerate() {
            self.pill(
                Action::Mini(Library(i == 1)),
                b(x + i as f32 * (w + 6.) / 2., y, (w - 6.) / 2., 34.),
                label,
                d.quick == (i == 1),
            );
        }
        self.text(
            if d.quick {
                "拖入快捷位置，或先选择位置再点按。"
            } else {
                "点击添加，再在预览中拖动排序。"
            },
            b(x, y + 40., w, 24.),
            0,
            c.muted,
            0,
        );
        let top = y + 72.;
        if d.quick {
            let width = (w - 8.) / 3.;
            for (i, &q) in d.pool.iter().enumerate() {
                let k = Slot::Pool(q);
                let box2 = b(
                    x + (i % 3) as f32 * (width + 4.),
                    top + (i / 3) as f32 * 78.,
                    width,
                    72.,
                );
                let start = self.l.cmd.len();
                self.button(Action::Mini(Row(k)), box2, false);
                self.icon(
                    SYMBOLS[q.index()],
                    box2.x + (width - 28.) / 2.,
                    box2.y + 7.,
                    28.,
                    true,
                    true,
                );
                self.text(
                    KEYS[q.index()],
                    b(box2.x, box2.y + 40., width, 24.),
                    0,
                    c.text,
                    1,
                );
                self.finish_mini_item(d, k, box2, start, layers);
            }
        } else {
            for (i, id) in mini_edit::CARDS.into_iter().enumerate() {
                let row = b(x, top + i as f32 * 44., w, 39.);
                let present = d.value.top.contains(&id);
                if !present {
                    self.button(Action::Mini(Insert(id)), row, false);
                }
                self.icon(
                    MiniGeometry(self.s).card(id).1,
                    x + 6.,
                    row.y + 7.,
                    24.,
                    true,
                    true,
                );
                self.text(
                    Slot::Top(id).label(&d.value),
                    b(x + 38., row.y, w - 100., 39.),
                    1,
                    if present { c.muted } else { c.text },
                    0,
                );
                self.text(
                    if present { "已添加" } else { "＋" },
                    b(x + w - 60., row.y, 52., 39.),
                    0,
                    if present { c.muted } else { c.accent },
                    2,
                );
            }
        }
        let y = r.y + 398.;
        self.panel(b(x, y, w, 1.), 0., c.edge, None);
        if let Some(k) = d.selected {
            let Some(i) = d.index(k) else { return };
            let count = if d.quick { 6 } else { d.value.top.len() };
            let title = if d.quick {
                "已选快捷位置"
            } else {
                "已选磁贴"
            };
            self.text(
                format!("{title} {} · {}", i + 1, k.label(&d.value)),
                b(x, y + 4., w, 30.),
                1,
                c.text,
                0,
            );
            let mid = (w - 6.) / 2.;
            for (j, (op, title, enabled)) in [
                (Move(k, -1), if d.quick { "左移" } else { "上移" }, i > 0),
                (
                    Move(k, 1),
                    if d.quick { "右移" } else { "下移" },
                    i + 1 < count,
                ),
                (Replace(k), "替换", d.quick || count < 6),
                (Remove(k), "移除", !d.quick || d.value.quick[i].is_some()),
            ]
            .into_iter()
            .enumerate()
            {
                let box2 = b(
                    x + (j % 2) as f32 * (mid + 6.),
                    y + 38. + (j / 2) as f32 * 38.,
                    mid,
                    32.,
                );
                if enabled {
                    self.pill(Action::Mini(op), box2, title, false);
                } else {
                    self.text(title, box2, 1, c.muted, 1);
                }
            }
        } else {
            self.text(
                "在预览中选择要调整的控件",
                b(x, y + 16., w, 30.),
                0,
                c.muted,
                1,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn natural_canvas_scales_once_and_library_stacks_below_640() {
        let s = State::default();
        let a = workspace(&s, 639.);
        let b = workspace(&s, 640.);
        assert!(!a.side && b.side);
        assert_eq!((a.stage, b.stage, b.stage + 18. + 260.), (639., 362., 640.));
        assert_eq!((a.scale * FRAME, b.scale * FRAME), (300., 300.));
        assert_eq!(workspace(&s, 312.).scale * FRAME, 280.);
        assert_eq!(a.height(), BAR + a.stage_height() + 18. + a.library);
        assert_eq!(b.height(), BAR + b.stage_height());
    }
    #[test]
    fn preview_and_draft_share_artwork_but_never_runtime_actions() {
        let mut s = State::default();
        s.page = Page::MiniLayout;
        s.lighting = LightingCapabilities::simulated(0);
        for editing in [false, true] {
            s.details.mini_edit = editing.then(|| MiniDraft::new(&s.mini));
            for dpi in [96, 120, 144, 192] {
                for (w, h) in [(920., 600.), (1180., 850.)] {
                    s.scroll[1] = 0.;
                    let l = Layout::at_dpi(true, w, h, &s, dpi);
                    let has = |a| l.area(Action::Mini(a)).w > 0.;
                    assert_eq!(has(Begin), !editing);
                    assert_eq!(has(Save), editing);
                    assert_eq!(l.footer, 0.);
                    assert_eq!(l.demand.0, 0);
                    assert!(l.live.is_empty());
                    assert!(!l.actions.iter().any(|(a, _)| matches!(
                        a,
                        Action::Light
                            | Action::Slider
                            | Action::ChangeRate
                            | Action::LowRefresh
                            | Action::Toggle(_)
                            | Action::Mode(_)
                            | Action::Gpu(_)
                            | Action::Limit(_)
                            | Action::Preset(_)
                            | Action::Rgb(_)
                            | Action::Gear
                    )));
                    assert_eq!(
                        l.descriptions
                            .iter()
                            .find(|(key, ..)| *key == "MiniPreview")
                            .unwrap()
                            .1
                            .w,
                        300.
                    );
                    if editing {
                        s.scroll[1] = l.max_scroll;
                        let l = Layout::at_dpi(true, w, h, &s, dpi);
                        let pos = |i| l.area(Action::Mini(Row(Slot::Quick(i))));
                        for i in 0..6 {
                            let r = pos(i);
                            assert_eq!(r.y, pos(0).y);
                            assert!(r.y > 32. && r.y + r.h <= h);
                            if i > 0 {
                                assert!((r.x - pos(i - 1).x - r.w - 3.).abs() < 0.001);
                            }
                            assert_eq!(
                                l.hit(r.x + r.w * 0.5, r.y + r.h * 0.5),
                                Some(Action::Mini(Row(Slot::Quick(i))))
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn quick_pool_and_six_slots_are_reachable_together_on_short_windows() {
        let mut s = State::default();
        s.page = Page::MiniLayout;
        s.compact = Some(false);
        s.lighting = LightingCapabilities::simulated(0);
        let mut d = MiniDraft::new(&s.mini);
        d.select(Slot::Quick(5));
        let pool = d.pool.clone();
        s.details.mini_edit = Some(d);
        s.scroll[1] = 9999.;
        let l = Layout::new(true, 920., 600., &s);
        for slot in pool
            .into_iter()
            .map(Slot::Pool)
            .chain((0..6).map(Slot::Quick))
        {
            let action = Action::Mini(Row(slot));
            let r = l.area(action);
            assert!(r.y >= 32. && r.y + r.h <= 600.);
            assert_eq!(l.hit(r.x + r.w / 2., r.y + r.h / 2.), Some(action));
        }
        assert!(l.area(Action::Mini(Replace(Slot::Quick(5)))).y >= 32.);
    }
}

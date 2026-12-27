//! One selected controller and one set of controls. Only receipts update hardware state.
use super::*;
use openme_model::{KeyboardCapability, Zone, ZoneEdit, ZoneId, ZoneSupport};
mod hardware;

impl State {
    pub fn sync_zone(&mut self) {
        if let Some(id) = self.details.zone {
            let support = self.lighting.zone(id);
            if support == ZoneSupport::Absent {
                self.details.zone = None;
            }
            if !matches!(support, ZoneSupport::Supported(_)) {
                self.details.picker = None;
                self.details.zone_drag = None;
            }
        }
    }
    pub fn zone_count(&self) -> usize {
        ZoneId::ALL
            .into_iter()
            .filter(|&id| self.lighting.zone(id) != ZoneSupport::Absent)
            .count()
    }
    pub fn zone(&self, id: ZoneId) -> Option<Zone> {
        let ZoneSupport::Supported(z) = self.lighting.zone(id) else {
            return None;
        };
        Some(z)
    }
    pub fn picker_rgb(&self) -> Option<u32> {
        if let Some(id) = self.details.zone {
            let z = self.zone(id)?;
            z.supports_custom_rgb.then(|| tint(z))
        } else {
            self.lighting.rgb().then(|| self.static_rgb())
        }
    }
    pub fn preview_level(&mut self, id: ZoneId, n: i32) -> bool {
        let Some(z) = self.zone(id) else { return false };
        if self.details.zone != Some(id) || !(0..=z.maximum as i32).contains(&n) {
            return false;
        }
        self.details.zone_drag.replace((id, n as u8)) != Some((id, n as u8))
    }
    pub fn finish_level(&mut self, id: ZoneId) -> Option<i32> {
        let (source, n) = self.details.zone_drag.take()?;
        (source == id && self.details.zone == Some(id) && n != self.zone(id)?.level)
            .then_some(n as i32)
    }
    fn preview_zone(&self, id: ZoneId) -> Option<Zone> {
        let mut z = self.zone(id)?;
        if self.details.zone == Some(id) {
            if let Some((source, n)) = self.details.zone_drag {
                if id == source {
                    z.change(ZoneEdit::Level(n));
                }
            } else if let Some(rgb) = self.details.picker.as_ref().and_then(Picker::preview) {
                z.change(ZoneEdit::CustomRgb(rgb));
            }
        }
        Some(z)
    }
}
fn tint(z: Zone) -> u32 {
    if z.colors == 0 {
        0xf6fbff
    } else {
        z.custom_rgb.unwrap_or(SWATCHES[z.color as usize].1)
    }
}
#[derive(Clone, Copy)]
pub(super) struct LightingLayout {
    pub(super) top: f32,
    pub(super) bottom: f32,
    keyboard_width: f32,
    keyboard_height: f32,
    header: f32,
    caption: f32,
    gap: f32,
    controls: f32,
    picker: f32,
    tabs: f32,
}
impl LightingLayout {
    pub(super) fn new(w: f32, h: f32, open: bool, zone: Option<ZoneId>, count: usize) -> Self {
        let width = (w - 36.).clamp(0., 920.);
        let height = (width / 2.62).min(336.);
        let t = ((h - 584.) / 256.).clamp(0., 1.);
        let tabs = if count == 0 {
            0.
        } else if w < 259. + 117. * count as f32 {
            90.
        } else {
            50.
        };
        let mut layout = if open {
            Self {
                top: 132.,
                bottom: 8.,
                header: 62.,
                caption: 26.,
                gap: 12.,
                controls: 184.,
                tabs,
                picker: if h < 700. { 162. } else { 190. },
                keyboard_width: width,
                keyboard_height: height,
            }
        } else {
            Self {
                top: 110. + 22. * t,
                bottom: 8. + 16. * t,
                header: 54. + 8. * t,
                caption: 6. + 20. * t,
                gap: 10. + 6. * t,
                controls: 184. + 12. * t,
                tabs,
                picker: 0.,
                keyboard_width: width,
                keyboard_height: 0.,
            }
        };
        if let Some(id) = zone {
            layout.keyboard_height = if id == ZoneId::Logo {
                160.
            } else {
                112. + 48. * t
            };
            layout.caption = 10.;
        } else if !open && height > 0. {
            // With zero keyboard height this is exactly the non-preview budget.
            let fixed = layout.top + layout.height() + layout.bottom;
            let scale = ((h - fixed - 2.).max(156.) / height).min(1.);
            layout.keyboard_width *= scale;
            layout.keyboard_height = height * scale;
        }
        layout
    }
    fn hero(self) -> f32 {
        self.header + self.keyboard_height + self.caption
    }
    pub(super) fn height(self) -> f32 {
        self.tabs + self.hero() + self.gap + self.controls + self.picker_space()
    }
    pub(super) fn empty_height(self) -> f32 {
        self.tabs + self.hero().max(104.)
    }
    fn picker_space(self) -> f32 {
        if self.picker > 0. {
            self.gap + self.picker
        } else {
            0.
        }
    }
}

const SPECTRUM: [u32; 4] = [0xf5436a, 0xe19615, 0x189e70, 0x586de4];
fn spectrum(x: f32) -> u32 {
    let u = (x * 4. - 0.5).clamp(0., 3.);
    let i = (u as usize).min(2);
    mix(SPECTRUM[i], SPECTRUM[i + 1], u - i as f32)
}

// The reference uses a 16-unit grid. Empty legends reserve space without a key.
#[rustfmt::skip]
const ROWS: [&[(&str, f32)]; 6] = [
    &[("Esc", 1.), ("", 0.25), ("F1", 1.), ("F2", 1.), ("F3", 1.), ("F4", 1.),
      ("", 0.25), ("F5", 1.), ("F6", 1.), ("F7", 1.), ("F8", 1.),
      ("", 0.25), ("F9", 1.), ("F10", 1.), ("F11", 1.), ("F12", 1.),
      ("", 0.25), ("PrtSc", 1.), ("Del", 1.)],
    &[("`~", 1.), ("1!", 1.), ("2@", 1.), ("3#", 1.), ("4$", 1.), ("5%", 1.),
      ("6^", 1.), ("7&", 1.), ("8*", 1.), ("9(", 1.), ("0)", 1.), ("-_", 1.),
      ("=+", 1.), ("Backspace", 2.), ("Ins", 1.)],
    &[("Tab", 1.5), ("Q", 1.), ("W", 1.), ("E", 1.), ("R", 1.), ("T", 1.),
      ("Y", 1.), ("U", 1.), ("I", 1.), ("O", 1.), ("P", 1.), ("[{", 1.),
      ("]}", 1.), ("\\|", 1.5), ("PgUp", 1.)],
    &[("Caps", 1.75), ("A", 1.), ("S", 1.), ("D", 1.), ("F", 1.), ("G", 1.),
      ("H", 1.), ("J", 1.), ("K", 1.), ("L", 1.), (";:", 1.), ("'\"", 1.),
      ("Enter", 2.25), ("PgDn", 1.)],
    &[("Shift", 2.25), ("Z", 1.), ("X", 1.), ("C", 1.), ("V", 1.), ("B", 1.),
      ("N", 1.), ("M", 1.), (",<", 1.), (".>", 1.), ("/?", 1.), ("Shift", 1.75),
      ("↑", 1.), ("", 1.)],
    &[("Ctrl", 1.25), ("Win", 1.25), ("Alt", 1.25), ("Space", 6.25),
      ("Alt", 1.25), ("Fn", 1.25), ("", 0.5), ("←", 1.), ("↓", 1.), ("→", 1.)],
];
impl Ui<'_> {
    pub(super) fn lighting(&mut self, x: f32, y: f32, w: f32, g: LightingLayout) {
        let caps = self.s.lighting;
        let c = self.c;
        self.zone_tabs(x, y, w, g.tabs);
        let y = y + g.tabs;
        let main = b(x, y, w, g.hero());
        let controls = b(x, y + g.hero() + g.gap, w, g.controls);
        if let Some(id) = self.s.details.zone {
            self.extra_zone(id, main, controls, g);
            return;
        }
        self.l.descriptions.push((
            "KeyboardCapability",
            b(x, y, w, 50.),
            format!(
                "{}，键盘背光{}",
                if self.s.candidate
                    && (caps.keyboard == KeyboardCapability::SingleZone || caps.white())
                {
                    "Open-Me"
                } else {
                    self.s.wording("隔离模拟", "暂不支持灯效写入")
                },
                caps.name()
            ),
        ));
        if let Some(max) = caps.max_level() {
            self.keyboard_header(main, max, g.caption);
            self.preview(main, max, g);
            if caps.white() {
                self.section(controls, "brightness", "白光亮度");
                self.text(
                    "白色背光 · 点击刻度或拖动调节",
                    b(x + 18., controls.y + 55., w - 36., 24.),
                    1,
                    c.muted,
                    0,
                );
                self.level(controls, max, true, None);
            } else {
                let width = (w - 16.) / 2.;
                let left = b(x, controls.y, width, controls.h);
                self.section(left, "lighting", "灯效与亮度");
                self.effects(left);
                self.level(left, max, false, None);
                self.swatches(left.shift(width + 16., 0.), None);
                if let Some(picker) = &self.s.details.picker {
                    self.color_picker(b(x, controls.y + controls.h + g.gap, w, g.picker), picker);
                }
            }
        } else {
            // No fallback from an unknown or unsupported keyboard to RGB controls.
            let main = b(x, y, w, 104.);
            self.section(main, "keyboard", "键盘背光");
            self.text(
                match caps.keyboard {
                    KeyboardCapability::None => "当前机型无键盘背光",
                    KeyboardCapability::Unknown => "尚未识别键盘背光能力",

                    _ => "暂无可用档位",
                },
                b(x + 18., y + 50., w - 36., 36.),
                1,
                c.muted,
                1,
            );
        }
    }
    fn zone_tabs(&mut self, x: f32, y: f32, w: f32, tabs: f32) {
        let c = self.c;
        if self.s.candidate {
            return;
        }
        if tabs == 0. {
            self.pill(
                Action::LightingExample,
                b(x + w - 244., y - 65., 132., 32.),
                "切换灯光样例",
                false,
            );
            return;
        }
        for (i, id) in std::iter::once(None)
            .chain(
                ZoneId::ALL
                    .into_iter()
                    .filter(|&id| self.s.lighting.zone(id) != ZoneSupport::Absent)
                    .map(Some),
            )
            .enumerate()
        {
            let r = b(x + i as f32 * 117., y, 112., 40.);
            let selected = self.s.details.zone == id;
            let name = id.map_or("键盘背光", ZoneId::name);
            self.button(Action::ZoneTab(id), r, selected);
            self.text(
                name,
                b(r.x + 18., y, 90., 40.),
                1,
                if selected { c.accent } else { c.text },
                1,
            );
            let ink = match id {
                Some(id) => self.s.preview_zone(id).map(LightInk::zone),
                None => self.s.lighting.max_level().map(|_| {
                    if self.s.light == 0 {
                        LightInk::Off
                    } else if self.s.lighting.white() {
                        LightInk::Solid(0xf6fbff)
                    } else if self.s.rainbow {
                        LightInk::Rainbow
                    } else {
                        LightInk::Solid(self.s.static_rgb())
                    }
                }),
            };
            if let Some(ink) = ink {
                self.indicator(r.x + 13., y + 20., ink);
            } else {
                let unknown = id.map_or(
                    self.s.lighting.keyboard == KeyboardCapability::Unknown,
                    |k| self.s.lighting.zone(k) == ZoneSupport::Unknown,
                );
                self.text(
                    if unknown { "?" } else { "—" },
                    b(r.x + 4., y, 18., 40.),
                    0,
                    c.muted,
                    1,
                );
            }
        }
        self.pill(
            Action::LightingExample,
            b(x + w - 132., y + tabs - 46., 132., 32.),
            "切换灯光样例",
            false,
        );
    }
    fn extra_zone(&mut self, id: ZoneId, r: Box2, controls: Box2, g: LightingLayout) {
        let c = self.c;
        self.section(r, "lighting", id.name());
        let Some(z) = self.s.preview_zone(id) else {
            let msg = if self.s.lighting.zone(id) == ZoneSupport::Absent {
                self.s.wording("当前样例未提供此灯区", "未检测到此灯区")
            } else {
                "灯区能力未知"
            };
            self.l
                .descriptions
                .push((id.name(), r, format!("{}，{}", id.name(), msg)));
            self.text(msg, b(r.x, r.y + 52., r.w, r.h - 68.), 1, c.muted, 1);
            return;
        };
        let ink = LightInk::zone(z);
        let badge = b(r.x + 162., r.y + 14., 174., 26.);
        self.panel(
            badge,
            13.,
            if z.level == 0 { c.subtle } else { c.tint },
            None,
        );
        self.indicator(badge.x + 16., badge.y + 13., ink);
        let mode = if z.colors == 0 {
            "固定白光"
        } else if z.cycling {
            "彩虹循环"
        } else {
            "静态单色"
        };
        let text = if z.level == 0 {
            "已关闭".to_string()
        } else {
            format!("{mode} · {} / {} 档", z.level, z.maximum)
        };
        self.text(&text, b(badge.x + 24., badge.y, 142., 26.), 5, c.text, 1);
        self.l
            .descriptions
            .push(("ZoneStatus", badge, format!("{}，{text}", id.name())));
        self.toggle(
            Action::ZonePower(id),
            r.x + r.w - 58.,
            r.y + 15.,
            z.level > 0,
        );
        self.hardware(
            id,
            b(r.x + 18., r.y + g.header, r.w - 36., g.keyboard_height),
            ink,
            z.level as f32 / z.maximum as f32,
        );
        if z.colors == 0 {
            self.section(controls, "brightness", "白光亮度");
            self.text(
                "固定白光 · 点击刻度或拖动调节",
                b(controls.x + 18., controls.y + 52., controls.w - 36., 24.),
                1,
                c.muted,
                0,
            );
            self.level(controls, z.maximum as i32, true, Some((id, z)));
        } else {
            let left = b(controls.x, controls.y, (controls.w - 16.) / 2., controls.h);
            self.section(left, "lighting", "灯效与亮度");
            self.zone_effects(left, id, z);
            self.level(left, z.maximum as i32, false, Some((id, z)));
            self.swatches(left.shift(left.w + 16., 0.), Some((id, z)));
            if let Some(picker) = self
                .s
                .details
                .picker
                .as_ref()
                .filter(|_| z.supports_custom_rgb)
            {
                self.color_picker(
                    b(
                        controls.x,
                        controls.y + controls.h + g.gap,
                        controls.w,
                        g.picker,
                    ),
                    picker,
                );
            }
        }
    }
    fn zone_effects(&mut self, r: Box2, id: ZoneId, z: Zone) {
        let c = self.c;
        let n = if z.allow_cycle { 2 } else { 1 };
        let w = (r.w - 24.) / n as f32 - 8.;
        for j in 0..n {
            let rect = b(r.x + 16. + (w + 8.) * j as f32, r.y + 51., w, 52.);
            let cycle = j == 1;
            let on = z.level > 0 && z.cycling == cycle;
            if n == 2 {
                self.button(Action::Zone(id, ZoneEdit::Effect(cycle)), rect, on);
            } else {
                self.panel(rect, 9., c.subtle, None);
            }
            let cx = rect.x + w / 2. - 38.;
            for k in 0..4 {
                let h = if cycle { [9., 16., 13., 7.][k] } else { 12. };
                self.panel(
                    b(cx + k as f32 * 5., rect.y + 26. - h / 2., 3., h),
                    1.5,
                    if cycle { SPECTRUM[k] } else { c.accent },
                    None,
                );
            }
            self.text(
                if cycle {
                    "彩虹循环"
                } else {
                    "单色常亮"
                },
                b(cx + 24., rect.y, 62., 52.),
                2,
                if on { c.accent } else { c.text },
                1,
            );
        }
    }

    fn keyboard_header(&mut self, r: Box2, max: i32, caption: f32) {
        let c = self.c;
        let s = self.s;
        self.section(r, "keyboard", "键盘背光");
        let badge = b(r.x + 132., r.y + 14., 154., 26.);
        let name = s.lighting.name();
        let info = if s.light > 0 {
            format!("{name} · {}/{max} 档", s.light)
        } else {
            format!("{name} · 已关闭")
        };
        self.panel(
            badge,
            13.,
            if s.light > 0 { c.tint } else { c.subtle },
            None,
        );
        self.text(
            info,
            badge,
            5,
            if s.light > 0 { c.accent } else { c.muted },
            1,
        );
        self.toggle(Action::Lamp, r.x + r.w - 58., r.y + 15., s.light > 0);
        self.text(
            "灯效示意",
            if caption < 24. {
                b(r.x + 294., r.y + 16., 60., 22.)
            } else {
                b(r.x + r.w - 78., r.y + r.h - 24., 60., 22.)
            },
            0,
            c.muted,
            2,
        );
    }

    fn preview(&mut self, r: Box2, max: i32, g: LightingLayout) {
        let c = self.c;
        let s = self.s;
        let scale = self.l.pixel_scale;
        let snap = |x: f32| (x * scale).round() / scale;
        // Keep the full keyboard visible above the controls on short windows.
        // Scaling inside the card leaves the hit rectangles fixed during a drag.
        let top = r.y + g.header;
        let visible_top = if g.picker > 0. { top.max(40.) } else { top };
        let height = g.keyboard_height - (visible_top - top);
        let width = g.keyboard_width.min(height * 2.74);
        let base = b(
            snap(r.x + (r.w - width) * 0.5),
            snap(visible_top),
            snap(width),
            snap(height),
        );
        if base.h < 60. {
            return;
        }
        let draft = s.details.picker.as_ref().and_then(Picker::preview);
        let level = if draft.is_some() {
            s.light.max(1)
        } else {
            s.light
        };
        let strength = level as f32 / max as f32;
        let static_color = draft.unwrap_or_else(|| s.static_rgb());
        let (deck, face) = if s.contrast {
            (c.bg, c.card)
        } else if s.dark {
            (0x293243, 0x404b60)
        } else {
            (0xd7dde7, 0xf9fafd)
        };
        self.panel(base, 14., deck, Some(c.edge));

        // Share the same pitch on both axes. At the height cap the extra
        // width becomes a little more side padding instead of wider keys.
        let pad = snap(base.h * 0.022);
        let pitch = ((base.w - 2. * pad) / 16.).min((base.h - 2. * pad) / 6.);
        let x = base.x + (base.w - pitch * 16.) / 2.;
        let y = base.y + (base.h - pitch * 6.) / 2.;
        let gap =
            snap((pitch * 0.095).clamp(if pitch < 32. { 2. } else { 4. }, 5.)).max(1. / scale);
        let halo = ((gap * scale - 1.) * 0.5).floor() / scale;
        // The rim stays roughly one DIP thick. Let the radius shrink more
        // slowly below the full-size pitch so the inner corners stay visible.
        // Use the same curve on letter keys, modifiers and the space bar.
        let radius = (6. - (48. - pitch).max(0.) * 0.08).min((pitch - gap) * 0.22);
        let bevel = snap(1.2).max(1. / scale).min(radius * 0.45);
        let (font, em) = if pitch >= 36. {
            (5, 12.)
        } else if pitch >= 28. {
            (10, 10.)
        } else {
            (6, 8.)
        };
        for (j, row) in ROWS.iter().enumerate() {
            let row_y = y + j as f32 * pitch + gap / 2.;
            let top = snap(row_y);
            let bottom = snap(row_y + pitch) - gap;
            let mut unit = 0.;
            for &(label, span) in *row {
                let center = (unit + span / 2.) / 16.;
                let left = snap(x + unit * pitch + gap / 2.);
                unit += span;
                if label.is_empty() {
                    continue;
                }
                let right = snap(x + unit * pitch + gap / 2.) - gap;
                let rect = b(left, top, right - left, bottom - top);
                let rgb = if s.lighting.white() {
                    0xf6fbff
                } else if s.rainbow && draft.is_none() {
                    spectrum(center)
                } else {
                    static_color
                };
                let (edge, fill, ink) = if s.contrast {
                    (if level > 0 { c.accent } else { c.edge }, face, c.text)
                } else if level == 0 {
                    (mix(deck, face, 0.32), mix(deck, face, 0.76), c.muted)
                } else {
                    let glow = 0.26 + 0.74 * strength;
                    let tint = if !s.dark && (rgb & 0xe0e0e0) == 0xe0e0e0 {
                        mix(0x92adce, rgb, 0.68 * strength)
                    } else {
                        rgb
                    };
                    // A narrow preblended rim lights the gaps without a blur pass.
                    self.panel(
                        rect.inset(-halo),
                        radius + halo,
                        mix(deck, tint, 0.34 * glow),
                        None,
                    );
                    let ink = if s.dark {
                        mix(c.text, rgb, 0.35 * glow)
                    } else {
                        mix(c.text, rgb, 0.16 * glow)
                    };
                    (mix(deck, tint, glow), mix(face, rgb, 0.10 * strength), ink)
                };
                self.panel(rect, radius, edge, None);
                self.panel(rect.inset(bevel), radius - bevel, fill, None);
                // Keep the same font on wide modifiers and single-unit keys.
                // Reserve side bearings for the longest Segoe UI legends.
                let available = rect.w - 2. * bevel - 2.;
                let label = match label {
                    "Backspace" if available < em * 5.6 => {
                        if available >= em * 2.5 {
                            "Back"
                        } else {
                            "←"
                        }
                    }
                    "PrtSc" if available < em * 2.6 => "Pr",
                    "PgUp" if available < em * 2.6 => "PU",
                    "PgDn" if available < em * 2.6 => "PD",
                    "Ctrl" if available < em * 1.95 => "Ct",
                    "Caps" if available < em * 2.5 => "⇪",
                    "Shift" if available < em * 2.45 => "⇧",
                    "Enter" if available < em * 2.7 => "↵",
                    _ => label,
                };
                self.text(label, rect, font, ink, 1);
            }
        }
    }

    fn effects(&mut self, r: Box2) {
        let c = self.c;
        let n = if self.s.lighting.rainbow() { 2 } else { 1 };
        let width = (r.w - 24.) / n as f32 - 8.;
        for i in 0..n {
            let button = b(r.x + 16. + i as f32 * (width + 8.), r.y + 51., width, 52.);
            let active = self.s.rainbow == (i == 1) && self.s.light > 0;
            self.button(Action::Effect(i), button, active);
            let subtitle = r.w >= 392.;
            self.text(
                ["单色常亮", "彩虹循环"][i],
                b(
                    button.x,
                    button.y + if subtitle { 4. } else { 14. },
                    width,
                    24.,
                ),
                2,
                if active { c.accent } else { c.text },
                1,
            );
            if subtitle {
                self.text(
                    ["全键盘同色照明", "全键盘同色循环"][i],
                    b(button.x, button.y + 27., width, 20.),
                    0,
                    c.muted,
                    1,
                );
            }
        }
    }
    fn level(&mut self, r: Box2, max: i32, white: bool, zone: Option<(ZoneId, Zone)>) {
        let c = self.c;
        let (action, current) = zone.map_or((Action::Light, self.s.light), |(id, z)| {
            (Action::ZoneLevel(id), z.level as i32)
        });
        let label = if white || zone.is_some() {
            format!("{current} / {max} 档")
        } else {
            format!("{current} / {max}")
        };
        let y = if white { r.y + 14. } else { r.y + r.h - 74. };
        if !white {
            self.text("亮度等级", b(r.x + 18., y, 130., 24.), 1, c.text, 0)
        }
        self.text(label, b(r.x + r.w - 112., y, 94., 24.), 2, c.accent, 2);
        // One hit target and keyboard stop, including white's clickable labels.
        // The same ten-DIP end insets are used by App::set_slider.
        let rect = if white {
            b(r.x + 24., r.y + r.h - 90., r.w - 48., 72.)
        } else {
            b(r.x + 12., r.y + r.h - 50., r.w - 24., 40.)
        };
        let start = rect.x + 10.;
        let step = (rect.w - 20.) / max as f32;
        let track = rect.y + if white { 20. } else { 21. };
        self.action(action, rect);
        self.panel(b(start, track - 2., rect.w - 20., 4.), 2., c.edge, None);
        if current > 0 {
            self.panel(
                b(start, track - 2., step * current as f32, 4.),
                2.,
                c.accent,
                None,
            )
        }
        for n in 0..=max {
            let x = start + n as f32 * step;
            if current == n {
                let radius = if self.s.hover == Some(action) {
                    10.
                } else {
                    9.
                };
                self.panel(
                    b(x - radius, track - radius, 2. * radius, 2. * radius),
                    radius,
                    c.accent,
                    None,
                );
                self.panel(b(x - 4., track - 4., 8., 8.), 4., c.card, None);
            } else {
                self.panel(
                    b(x - 3.5, track - 3.5, 7., 7.),
                    3.5,
                    if n < current { c.accent } else { c.muted },
                    None,
                );
            }
            if white {
                self.text(
                    if n == 0 {
                        "关".to_owned()
                    } else {
                        n.to_string()
                    },
                    b(x - 16., track + 16., 32., 26.),
                    if n == current { 2 } else { 1 },
                    if n == current { c.accent } else { c.muted },
                    1,
                );
            }
        }
    }
    fn swatches(&mut self, r: Box2, zone: Option<(ZoneId, Zone)>) {
        let c = self.c;
        let s = self.s;
        self.section(
            r,
            if zone.is_some() {
                "lighting"
            } else {
                "keyboard"
            },
            "预设色调",
        );
        let (light, rainbow, index, custom, show) = zone.map_or(
            (s.light, s.rainbow, s.rgb, s.details.prefs.custom_rgb, true),
            |(_, z)| {
                (
                    z.level as i32,
                    z.cycling,
                    z.color as usize,
                    z.custom_rgb,
                    z.supports_custom_rgb,
                )
            },
        );
        let active = light > 0 && !rainbow;
        if show {
            let button = b(r.x + r.w - 94., r.y + 11., 80., 30.);
            self.button(
                Action::CustomColor,
                button,
                s.details.picker.is_some() || (active && custom.is_some()),
            );
            self.panel(
                b(button.x + 9., button.y + 9., 12., 12.),
                6.,
                custom.unwrap_or(SWATCHES[index].1),
                Some(c.edge),
            );
            self.text(
                "自定义",
                b(button.x + 25., button.y, 49., 30.),
                1,
                c.text,
                1,
            );
        }
        let right = r.x + r.w - if show { 104. } else { 18. };
        if light == 0 {
            self.text("已关闭", b(right - 78., r.y + 13., 78., 28.), 0, c.muted, 2)
        } else if rainbow {
            let hint = r.w >= 398.;
            let start = right - if hint { 150. } else { 56. };
            for (i, ch) in ["彩", "虹", "循", "环"].into_iter().enumerate() {
                self.text(
                    ch,
                    b(start + 14. * i as f32, r.y + 13., 14., 28.),
                    2,
                    if s.contrast { c.text } else { SPECTRUM[i] },
                    1,
                )
            }
            if hint {
                self.text(
                    "选色即切单色",
                    b(right - 88., r.y + 13., 88., 28.),
                    0,
                    c.muted,
                    2,
                );
            }
        } else if let Some(rgb) = custom {
            self.panel(b(right - 85., r.y + 20., 14., 14.), 7., rgb, Some(c.edge));
            self.text(
                format!("#{rgb:06X}"),
                b(right - 66., r.y + 13., 66., 28.),
                0,
                c.text,
                2,
            );
        } else {
            let (name, rgb) = SWATCHES[index];
            self.panel(b(right - 68., r.y + 20., 14., 14.), 7., rgb, Some(c.edge));
            self.text(name, b(right - 48., r.y + 13., 48., 28.), 1, c.text, 2)
        }
        let width = (r.w - 56.) / 4.;
        let height = (r.h - 72.) / 2.;
        let horizontal = r.w >= 392. && width >= s.swatch_text_width + 36.;
        for (i, (name, rgb)) in SWATCHES.into_iter().enumerate() {
            let chip = b(
                r.x + 16. + (i % 4) as f32 * (width + 8.),
                r.y + 48. + (i / 4) as f32 * (height + 8.),
                width,
                height,
            );
            let a = if let Some((id, z)) = zone {
                if z.colors & (1 << i) == 0 {
                    self.panel(chip, 9., c.subtle, None);
                    self.text(name, chip, 0, c.muted, 1);
                    continue;
                }
                Action::Zone(id, ZoneEdit::Preset(i as u8))
            } else {
                Action::Swatch(i)
            };
            let chosen = active && custom.is_none() && i == index;
            let hot = s.hover == Some(a);
            self.action(a, chip);
            self.panel(
                chip,
                9.,
                if chosen {
                    c.tint
                } else if hot {
                    c.subtle
                } else {
                    c.card
                },
                Some(if chosen {
                    c.selection_edge(self.s.contrast)
                } else {
                    c.edge
                }),
            );
            let mid = chip.y + height / 2.;
            let (cx, cy, caption) = if horizontal {
                let left = chip.x + (width - s.swatch_text_width - 20.) / 2.;
                (
                    left + 7.,
                    mid,
                    b(left + 20., chip.y, s.swatch_text_width + 1., height),
                )
            } else {
                (
                    chip.x + width / 2.,
                    mid - 11.,
                    b(chip.x, mid + 1., width, 22.),
                )
            };
            self.panel(
                b(cx - 7., cy - 7., 14., 14.),
                7.,
                rgb,
                Some(if s.contrast {
                    c.edge
                } else {
                    mix(rgb, c.text, 0.25)
                }),
            );
            if chosen {
                // Contrasting mark inside the dot does not consume extra label width.
                let ink = if matches!(i, 2 | 4 | 6) {
                    0xffffff
                } else {
                    0x121a27
                };
                let joint = (cx - 1., cy + 2.5);
                self.l.cmd.push(Cmd::Line((cx - 4., cy - 0.5), joint, ink));
                self.l.cmd.push(Cmd::Line(joint, (cx + 4., cy - 3.), ink));
            }
            self.text(name, caption, 1, if chosen { c.accent } else { c.text }, 1)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum LightInk {
    Off,
    Solid(u32),
    Rainbow,
}
impl LightInk {
    fn zone(z: Zone) -> Self {
        if z.level == 0 {
            Self::Off
        } else if z.allow_cycle && z.cycling {
            Self::Rainbow
        } else {
            Self::Solid(tint(z))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openme_model::LightingSample::*;
    use ZoneId::*;
    #[test]
    fn four_tabs_and_picker_follow_each_controller_not_the_keyboard() {
        let mut s = State::default();
        s.page = Page::Devices;
        for kind in openme_model::LightingSample::ALL {
            s.lighting = LightingCapabilities::example(kind);
            for id in ZoneId::ALL {
                s.details.zone = Some(id);
                s.details.picker = None;
                let z = s.zone(id);
                let custom = matches!(kind, PerKeyThreeZones | WhiteWithFrontLogo) && id == Front;
                for (w, h) in [(920., 600.), (1180., 850.)] {
                    for (dark, hc) in [(false, false), (true, false), (true, true)] {
                        s.dark = dark;
                        s.contrast = hc;
                        let l = Layout::new(true, w, h, &s);
                        let has = |a| l.area(a).w > 0.;
                        assert_eq!(l.demand.0, 0);
                        assert!(l.live.is_empty());
                        let first = l.area(Action::ZoneTab(None));
                        let mut at = 0;
                        for k in ZoneId::ALL {
                            let r = l.area(Action::ZoneTab(Some(k)));
                            if s.lighting.zone(k) == ZoneSupport::Absent {
                                assert_eq!(r.w, 0.);
                                continue;
                            }
                            at += 1;
                            assert_eq!((r.w, r.h), (112., 40.));
                            assert_eq!(r.x - first.x, 117. * at as f32);
                            assert!(r.x + r.w < l.area(Action::LightingExample).x);
                        }
                        assert_eq!(first.w > 0., at != 0);
                        assert_eq!(has(Action::ZoneLevel(id)), z.is_some());
                        assert_eq!(has(Action::ZonePower(id)), z.is_some());
                        assert_eq!(has(Action::CustomColor), custom);
                        assert_eq!(
                            has(Action::Zone(id, ZoneEdit::Effect(true))),
                            z.is_some_and(|v| v.allow_cycle)
                        );
                        for i in 0..8 {
                            assert_eq!(
                                has(Action::Zone(id, ZoneEdit::Preset(i))),
                                z.is_some_and(|v| v.colors & (1 << i) != 0)
                            );
                        }
                        if z.is_none() {
                            assert!(l.descriptions.iter().any(|(k, _, text)| *k == id.name()
                                && text.contains(
                                    if s.lighting.zone(id) == ZoneSupport::Unknown {
                                        "未知"
                                    } else {
                                        "未提供"
                                    }
                                )));
                        }
                        if let Some(z) = z {
                            let r = l.area(Action::ZoneLevel(id));
                            assert!(r.y + r.h <= h);
                            let (_, range) = Action::ZoneLevel(id).range(&s).unwrap();
                            for n in 0..=z.maximum {
                                assert_eq!(range.at(n as f32 / z.maximum as f32), n as i32);
                            }
                        }
                    }
                }
                s.details.picker = Some(Picker::new(0x123456));
                let l = Layout::new(true, 920., 600., &s);
                assert_eq!(l.area(Action::Pick(PickerPart::Field)).w > 0., custom);
                assert_eq!(
                    l.cmd
                        .iter()
                        .any(|c| matches!(c,Cmd::Text(_,t,..) if t=="自定义")),
                    custom
                );
            }
        }
    }
    #[test]
    fn candidate_single_zone_displays_only_live_controls() {
        let mut s = State::default();
        s.candidate = true;
        s.page = Page::Devices;
        s.lighting = LightingCapabilities {
            keyboard: KeyboardCapability::SingleZone,
            monochrome: None,
            front: ZoneSupport::Absent,
            hinge: ZoneSupport::Absent,
            logo: ZoneSupport::Absent,
        };
        assert_eq!(s.capability(), "Open-Me · 单区 RGB");
        let layout = Layout::new(true, 920., 600., &s);
        assert!(layout.area(Action::LightingExample).w == 0.);
        assert!(layout.area(Action::Effect(1)).w > 0.);
        assert!(!layout
            .cmd
            .iter()
            .any(|c| matches!(c, Cmd::Text(_,t,..) if t.contains("撤销"))));
        assert!(layout
            .descriptions
            .iter()
            .any(|(k, _, s)| *k == "KeyboardCapability" && s.contains("单区")));
        assert!(layout
            .descriptions
            .iter()
            .all(|(_, _, s)| !s.contains("隔离模拟") && !s.contains("暂未接入灯效")));
        assert!(!layout
            .cmd
            .iter()
            .any(|c| matches!(c,Cmd::Text(_,t,..) if t.contains("隔离模拟"))));
    }
    #[test]
    fn disappearing_zone_releases_draft_and_unknown_remains_readable() {
        let mut s = State::default();
        s.page = Page::Devices;
        for kind in [SingleWithHinge, FourOnly] {
            s.details.zone = Some(Front);
            s.details.zone_drag = Some((Front, 3));
            s.details.picker = Some(Picker::new(123));
            s.lighting = LightingCapabilities::example(kind);
            s.sync_zone();
            assert!(s.details.zone_drag.is_none() && s.details.picker.is_none());
            let l = Layout::new(true, 920., 600., &s);
            if kind == FourOnly {
                assert_eq!(s.details.zone, None);
                assert!(!l
                    .actions
                    .iter()
                    .any(|(a, _)| matches!(a, Action::ZoneTab(_))));
                let hero = l
                    .descriptions
                    .iter()
                    .find(|r| r.0 == "KeyboardCapability")
                    .unwrap()
                    .1;
                let sample = l.area(Action::LightingExample);
                assert!(sample.w > 0. && sample.y + sample.h < hero.y);
            } else {
                assert_eq!(s.details.zone, Some(Front));
                assert!(l.descriptions.iter().any(|r| r.2.contains("灯区能力未知")));
                assert!(l.area(Action::ZonePower(Front)).w == 0.);
            }
        }
    }
    #[test]
    fn exact_zone_colors_and_one_shot_level_preview() {
        let mut s = State::default();
        s.lighting = LightingCapabilities::example(PerKeyThreeZones);
        s.details.zone = Some(Front);
        assert_eq!(
            LightInk::zone(s.zone(Hinge).unwrap()),
            LightInk::Solid(0xf6fbff)
        );
        assert_eq!(
            LightInk::zone(s.zone(Logo).unwrap()),
            LightInk::Solid(SWATCHES[2].1)
        );
        let mut z = s.zone(Front).unwrap();
        assert!(z.change(ZoneEdit::CustomRgb(0x0102f3)));
        assert_eq!(LightInk::zone(z), LightInk::Solid(0x0102f3));
        assert!(z.change(ZoneEdit::Effect(true)));
        assert_eq!(LightInk::zone(z), LightInk::Rainbow);
        assert_eq!([0.125, 0.375, 0.625, 0.875].map(spectrum), SPECTRUM);
        assert!(z.change(ZoneEdit::Power(false)));
        assert_eq!(LightInk::zone(z), LightInk::Off);
        let original = s.lighting;
        for value in [0, 1, 2, 4] {
            assert!(s.preview_level(Front, value));
            assert_eq!(s.preview_zone(Front).unwrap().level, value as u8);
        }
        assert_eq!(s.lighting, original);
        assert_eq!(s.finish_level(Front), Some(4));
        assert_eq!(s.finish_level(Front), None);
        assert!(!s.preview_level(Front, 5));
        assert!(!s.preview_level(Hinge, 1));
        s.preview_level(Front, 1);
        s.details.zone = Some(Logo);
        assert_eq!(s.finish_level(Logo), None);
        assert_eq!(s.lighting, original);
    }
    #[test]
    fn logo_halves_mirror_and_dark_hardware_emits_no_glow() {
        let mut s = State::default();
        s.page = Page::Devices;
        s.lighting = LightingCapabilities::example(PerKeyThreeZones);
        s.details.zone = Some(Logo);
        let l = Layout::new(true, 920., 600., &s);
        let halves: Vec<_> = l
            .cmd
            .iter()
            .filter_map(|c| match c {
                Cmd::Polygon(points, rgb) if points.len() == 7 => {
                    assert_eq!(*rgb, SWATCHES[2].1);
                    Some(points)
                }
                _ => None,
            })
            .collect();
        assert_eq!(halves.len(), 2);
        let sums: Vec<_> = halves[0]
            .iter()
            .zip(halves[1])
            .map(|(a, b)| (a.0 + b.0, a.1 + b.1))
            .collect();
        assert!(sums
            .iter()
            .all(|p| (p.0 - sums[0].0).abs() < 0.001 && (p.1 - sums[0].1).abs() < 0.001));
        for id in ZoneId::ALL {
            s.details.zone = Some(id);
            assert!(s.lighting.edit(id, ZoneEdit::Power(false)));
            let l = Layout::new(true, 920., 600., &s);
            assert!(!l
                .cmd
                .iter()
                .any(|c| matches!(c, Cmd::Translucent(_, _, _, _))));
        }
    }
}

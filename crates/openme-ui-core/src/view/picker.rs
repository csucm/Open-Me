//! Editable HSV is local. The host decides when to submit a preview or final color.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerPart {
    Field,
    Hue,
    Red,
    Green,
    Blue,
}
impl PickerPart {
    fn shift(self) -> u32 {
        match self {
            Self::Red => 16,
            Self::Green => 8,
            Self::Blue => 0,
            _ => unreachable!(),
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
struct Hsv {
    h: f32,
    s: f32,
    v: f32,
}
impl Hsv {
    fn update(&mut self, rgb: u32) {
        let [r, g, b] = [16, 8, 0].map(|shift: u32| ((rgb >> shift) & 255) as f32 / 255.);
        self.v = r.max(g).max(b);
        let delta = self.v - r.min(g).min(b);
        // At black saturation is indeterminate, and at gray hue is too.
        if self.v > 0. {
            self.s = delta / self.v;
        }
        if delta > 0. {
            self.h = 60.
                * if self.v == r {
                    ((g - b) / delta).rem_euclid(6.)
                } else if self.v == g {
                    (b - r) / delta + 2.
                } else {
                    (r - g) / delta + 4.
                };
        }
    }
    fn rgb(self) -> u32 {
        let channel = |n: f32| {
            let k = (n + self.h / 60.).rem_euclid(6.);
            let v = self.v * (1. - self.s * k.min(4. - k).clamp(0., 1.));
            (255. * v).round() as u32
        };
        channel(5.) << 16 | channel(3.) << 8 | channel(1.)
    }
}

pub struct Picker {
    value: Hsv,
    saved: Option<Hsv>,
}
impl Picker {
    pub fn new(rgb: u32) -> Self {
        let mut value = Hsv::default();
        value.update(rgb);
        Self { value, saved: None }
    }
    pub fn sync(&mut self, rgb: u32) {
        // Preserve the precise marker, including hue 360 and gray/black,
        // when a receipt confirms the same rounded color.
        if self.value.rgb() != rgb {
            self.value.update(rgb);
        }
    }
    pub fn begin(&mut self) {
        self.saved = Some(self.value);
    }
    pub fn cancel(&mut self) -> bool {
        if let Some(old) = self.saved.take() {
            self.value = old;
            return true;
        }
        false
    }
    pub fn finish(&mut self) -> Option<u32> {
        self.saved.take().map(|_| self.value.rgb())
    }
    pub fn preview(&self) -> Option<u32> {
        self.saved.map(|_| self.value.rgb())
    }
    fn channel(&self, part: PickerPart) -> u32 {
        (self.value.rgb() >> part.shift()) & 255
    }
    fn set_channel(&mut self, part: PickerPart, value: u32) {
        let shift = part.shift();
        let rgb = (self.value.rgb() & !(255 << shift)) | value << shift;
        if rgb != self.value.rgb() {
            self.value.update(rgb);
        }
    }
    pub fn drag(&mut self, part: PickerPart, rect: Box2, x: f32, y: f32) -> bool {
        if self.saved.is_none() || rect.w <= 0. || rect.h <= 0. {
            return false;
        }
        let old = self.value;
        let u = ((x - rect.x) / rect.w).clamp(0., 1.);
        match part {
            PickerPart::Field => {
                self.value.s = u;
                self.value.v = (1. - (y - rect.y) / rect.h).clamp(0., 1.);
            }
            PickerPart::Hue => self.value.h = u * 360.,
            _ => self.set_channel(part, (u * 255.).round() as u32),
        }
        self.value != old
    }
    pub(crate) fn scalar(&self, part: PickerPart) -> Option<(i32, i32)> {
        match part {
            PickerPart::Field => None,
            PickerPart::Hue => Some((self.value.h.round() as i32, 360)),
            _ => Some((self.channel(part) as i32, 255)),
        }
    }
    pub fn set_scalar(&mut self, part: PickerPart, value: i32) -> Option<u32> {
        let (old, max) = self.scalar(part)?;
        if !(0..=max).contains(&value) || value == old {
            return None;
        }
        if part == PickerPart::Hue {
            self.value.h = value as f32;
        } else {
            self.set_channel(part, value as u32);
        }
        Some(self.value.rgb())
    }
    pub fn adjust(&mut self, part: PickerPart, dx: i32, dy: i32) -> Option<u32> {
        let old = self.value;
        let step = |v: f32, delta: i32, max: f32| (v + delta as f32).clamp(0., max);
        match part {
            PickerPart::Field => {
                self.value.s = step(self.value.s * 100., dx, 100.) / 100.;
                self.value.v = step(self.value.v * 100., dy, 100.) / 100.;
            }
            PickerPart::Hue => self.value.h = step(self.value.h, dx + dy, 360.),
            _ => self.set_channel(part, step(self.channel(part) as f32, dx + dy, 255.) as u32),
        }
        (old != self.value).then(|| self.value.rgb())
    }
}

#[derive(Clone, Copy)]
pub(super) enum Gradient {
    Desktop(bool),
    Feather,
    Saturation,
    Value,
    Hue,
}
impl Gradient {
    pub(super) fn radius(self) -> f32 {
        match self {
            Self::Desktop(_) => 12.,
            Self::Feather => 4.,
            _ => 6.,
        }
    }
    pub(super) unsafe fn brush(
        self,
        rt: &ID2D1RenderTarget,
        r: Box2,
    ) -> Result<ID2D1LinearGradientBrush> {
        let stop = |position, rgb, alpha| D2D1_GRADIENT_STOP {
            position,
            color: color(rgb, alpha),
        };
        let stops: &[D2D1_GRADIENT_STOP] = match self {
            Self::Desktop(dark) => {
                let (a, b) = if dark {
                    (0x354a64, 0x202d40)
                } else {
                    (0x8196ab, 0x5e718a)
                };
                &[stop(0., a, 1.), stop(1., b, 1.)]
            }
            Self::Feather => &[
                stop(0., 0x0f172a, 166. / 255.),
                stop(0.75, 0x0f172a, 64. / 255.),
                stop(1., 0x0f172a, 0.),
            ],
            Self::Saturation => &[stop(0., 0xffffff, 1.), stop(1., 0xffffff, 0.)],
            Self::Value => &[stop(0., 0, 0.), stop(1., 0, 1.)],
            Self::Hue => &[
                stop(0., 0xff0000, 1.),
                stop(1. / 6., 0xffff00, 1.),
                stop(2. / 6., 0x00ff00, 1.),
                stop(0.5, 0x00ffff, 1.),
                stop(4. / 6., 0x0000ff, 1.),
                stop(5. / 6., 0xff00ff, 1.),
                stop(1., 0xff0000, 1.),
            ],
        };
        let collection =
            rt.CreateGradientStopCollection(stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: D2D_POINT_2F { x: r.x, y: r.y },
            endPoint: if matches!(self, Self::Desktop(_)) {
                D2D_POINT_2F {
                    x: r.x + r.w,
                    y: r.y + r.h,
                }
            } else if matches!(self, Self::Value) {
                D2D_POINT_2F {
                    x: r.x,
                    y: r.y + r.h,
                }
            } else {
                D2D_POINT_2F {
                    x: r.x + r.w,
                    y: r.y,
                }
            },
        };
        rt.CreateLinearGradientBrush(&props, None, &collection)
    }
}

impl Ui<'_> {
    fn marker(&mut self, x: f32, y: f32, rgb: u32) {
        for (r, col) in [(8., 0x15191e), (7., 0xffffff), (5., rgb)] {
            self.panel(b(x - r, y - r, r * 2., r * 2.), r, col, None);
        }
    }
    pub(super) fn color_picker(&mut self, r: Box2, picker: &Picker) {
        let c = self.c;
        let hsv = picker.value;
        let rgb = hsv.rgb();
        let pure = Hsv {
            h: hsv.h,
            s: 1.,
            v: 1.,
        }
        .rgb();
        self.panel(r, 17., c.card, Some(c.edge));
        let w = (r.w - 68.) / 2.;
        let sv = b(r.x + 20., r.y + 16., w, r.h - 64.);
        let hue = b(sv.x, r.y + r.h - 36., w, 24.);
        let bar = b(hue.x, hue.y + 5., hue.w, 14.);
        self.action(Action::Pick(PickerPart::Field), sv);
        self.action(Action::Pick(PickerPart::Hue), hue);
        self.panel(sv, 6., pure, None);
        self.l.cmd.push(Cmd::Gradient(sv, Gradient::Saturation));
        self.l.cmd.push(Cmd::Gradient(sv, Gradient::Value));
        self.l.cmd.push(Cmd::Gradient(bar, Gradient::Hue));
        for rect in [sv, bar] {
            self.panel(rect, 6., 0xff000000, Some(c.edge));
        }
        self.marker(sv.x + hsv.s * w, sv.y + (1. - hsv.v) * sv.h, rgb);
        self.marker(bar.x + hsv.h / 360. * w, bar.y + 7., pure);

        let x = r.x + r.w - w - 20.;
        self.text("自定义颜色", b(x, r.y + 10., 110., 28.), 2, c.text, 0);
        self.panel(b(x + w - 108., r.y + 14., 26., 20.), 5., rgb, Some(c.edge));
        self.text(
            format!("#{rgb:06X}"),
            b(x + w - 79., r.y + 10., 79., 28.),
            2,
            c.text,
            2,
        );
        let spacing = (r.h - 48.) / 3.;
        for (i, (part, name, tint)) in [
            (PickerPart::Red, "R", 0xd85c68),
            (PickerPart::Green, "G", 0x249974),
            (PickerPart::Blue, "B", 0x4981da),
        ]
        .into_iter()
        .enumerate()
        {
            let value = picker.channel(part);
            let cy = r.y + 40. + (i as f32 + 0.5) * spacing;
            let hit = b(x + 30., cy - 15., w - 80., 30.);
            let filled = hit.w * value as f32 / 255.;
            let ink = if self.s.contrast { c.accent } else { tint };
            self.action(Action::Pick(part), hit);
            self.text(name, b(x, cy - 14., 20., 28.), 2, c.text, 0);
            self.text(
                value.to_string(),
                b(x + w - 38., cy - 14., 38., 28.),
                1,
                c.text,
                2,
            );
            self.panel(b(hit.x, cy - 2., hit.w, 4.), 2., c.edge, None);
            if filled > 0. {
                self.panel(b(hit.x, cy - 2., filled, 4.), 2., ink, None);
            }
            self.marker(hit.x + filled, cy, ink);
        }
    }
}

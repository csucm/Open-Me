//! Static device silhouettes. No timer, texture or sensor input.
use super::*;
const MARK: [(f32, f32); 7] = [
    (-0.827, 0.522),
    (-0.866, 0.500),
    (-0.866, -0.500),
    (0., -1.),
    (0.723, -0.583),
    (-0.225, -0.035),
    (-0.225, 0.175),
];
impl Ui<'_> {
    pub(super) fn indicator(&mut self, x: f32, y: f32, ink: LightInk) {
        let c = self.c;
        match ink {
            LightInk::Off => self.panel(b(x - 4., y - 4., 8., 8.), 4., c.subtle, Some(c.muted)),
            LightInk::Solid(rgb) => self.panel(b(x - 5., y - 5., 10., 10.), 5., rgb, Some(c.edge)),
            LightInk::Rainbow => {
                for (i, color) in SPECTRUM.into_iter().enumerate() {
                    self.panel(
                        b(
                            x - 5. + (i % 2) as f32 * 5.,
                            y - 5. + (i / 2) as f32 * 5.,
                            5.,
                            5.,
                        ),
                        2.5,
                        color,
                        None,
                    );
                }
            }
        }
    }
    pub(super) fn hardware(&mut self, id: ZoneId, r: Box2, ink: LightInk, strength: f32) {
        let c = self.c;
        let deck = if self.s.contrast {
            c.bg
        } else {
            mix(c.bg, c.muted, 0.09)
        };
        self.panel(r, 14., deck, Some(c.edge));
        let cx = r.x + r.w * 0.5;
        let cy = r.y + r.h * 0.5;
        let edge = if self.s.contrast { c.text } else { 0x596375 };
        let metal = if self.s.contrast { c.card } else { 0x313946 };
        let dark = if self.s.contrast { c.bg } else { 0x141922 };
        if id == ZoneId::Logo {
            let h = (r.h - 10.).min(152.).min(r.w / 1.6);
            let w = 1.6 * h;
            let y = cy - h / 2.;
            self.panel(b(cx - w / 2., y, w, h), 9., metal, Some(edge));
            self.panel(b(cx - w / 2. + 5., y + 2., w - 10., 1.), 0.5, edge, None);
            for sign in [-1., 1.] {
                self.panel(
                    b(cx + sign * w * 0.34 - 17., y + h - 4., 34., 5.),
                    2.,
                    deck,
                    None,
                );
            }
            let my = y + h * 0.44;
            let radius = h * 0.133;
            let rgb = match ink {
                LightInk::Off => edge,
                LightInk::Solid(rgb) => rgb,
                LightInk::Rainbow => spectrum(0.5),
            };
            if ink != LightInk::Off {
                for i in (1..=9).rev() {
                    let a = radius * (1. + i as f32 * 0.18);
                    self.l.cmd.push(Cmd::Translucent(
                        b(cx - a, my - a, a * 2., a * 2.),
                        a,
                        rgb,
                        0.007 + 0.025 * strength,
                    ));
                }
            }
            for sign in [1., -1.] {
                let points = MARK.map(|(x, y)| (cx + sign * radius * x, my + sign * radius * y));
                self.l.cmd.push(Cmd::Polygon(points.to_vec(), rgb));
            }
            return;
        }
        let rear = id == ZoneId::Hinge;
        let width = (r.w - 32.).min(if rear { 532. } else { 552. });
        let x = cx - width * 0.5;
        let top = cy - if rear { 22.5 } else { 20. };
        let lid = if rear { 9. } else { 7. };
        self.panel(b(x + 4., top, width - 8., lid), 3., metal, Some(edge));
        self.panel(b(x + 12., top + 1., width - 24., 1.), 0.5, 0x788191, None);
        if rear {
            self.panel(b(x, top + 12., width, 27.), 5., metal, Some(edge));
            for direction in [-1., 1.] {
                self.panel(
                    b(cx + direction * width * 0.395 - 12., top - 1., 24., 15.),
                    3.,
                    dark,
                    Some(edge),
                );
                for j in 0..3 {
                    let a = cx + direction * width * (0.198 + j as f32 * 0.116);
                    let w = width * 0.107;
                    self.panel(b(a - w / 2., top + 17., w, 16.), 2., dark, None);
                    for i in 1..11 {
                        self.panel(
                            b(a - w / 2. + w * i as f32 / 11., top + 18., 1.4, 14.),
                            0.6,
                            edge,
                            None,
                        );
                    }
                }
            }
            for (dx, w, h) in [
                (-50., 18., 9.),
                (-24., 15., 6.),
                (0., 21., 10.),
                (24., 16., 6.),
                (49., 12., 10.),
            ] {
                self.panel(
                    b(cx + dx - w / 2., top + 25. - h / 2., w, h),
                    2.,
                    dark,
                    Some(edge),
                );
            }
            for y in [top + 10., top + 39.] {
                self.beam(b(x + 14., y, width - 28., 2.5), ink, strength);
            }
        } else {
            self.panel(b(x + 8., top + 7., width - 16., 3.), 1., dark, None);
            self.panel(b(x, top + 10., width, 17.), 4., metal, Some(edge));
            self.panel(b(cx - 43., top + 6., 86., 7.), 3.5, dark, None);
            self.l.cmd.push(Cmd::Polygon(
                vec![
                    (x + 3., top + 26.),
                    (x + width - 3., top + 26.),
                    (x + width - 22., top + 39.),
                    (x + 22., top + 39.),
                ],
                dark,
            ));
            self.beam(b(x + 10., top + 28., width - 20., 3.), ink, strength);
        }
    }
    fn beam(&mut self, r: Box2, ink: LightInk, strength: f32) {
        if ink == LightInk::Off {
            self.panel(r, 1.5, 0x1b1e25, None);
            return;
        }
        let n = if ink == LightInk::Rainbow { 64 } else { 1 };
        let w = r.w / n as f32;
        for i in 0..n {
            let rgb = if let LightInk::Solid(rgb) = ink {
                rgb
            } else {
                spectrum((i as f32 + 0.5) / n as f32)
            };
            let x = r.x + w * i as f32;
            for (up, down, alpha) in [
                (6., 19., 0.055),
                (4., 10., 0.09),
                (2., 5., 0.17),
                (1., 2., 0.25),
            ] {
                self.l.cmd.push(Cmd::Translucent(
                    b(x, r.y - up, w, r.h + up + down),
                    0.,
                    rgb,
                    alpha * strength,
                ));
            }
            self.panel(
                b(x, r.y, w + 0.2, r.h),
                if n == 1 { 1.5 } else { 0. },
                rgb,
                None,
            );
        }
    }
}

use super::*;
use crate::icons::Icons;

pub struct Scene<'a> {
    pub size: (u32, u32),
    pub dpi: u32,
    pub layout: &'a Layout,
    pub mica: bool,
    pub contrast: bool,
    pub dark: bool,
}

// Native 24-unit Caps Lock outline, inside the 19/34 inset of the icon.
unsafe fn caps_path(rt: &ID2D1RenderTarget, r: Box2) -> Result<ID2D1PathGeometry> {
    let path = rt.GetFactory()?.CreatePathGeometry()?;
    let sink = path.Open()?;
    let k = r.w / 24.;
    let point = |x: f32, y: f32| D2D_POINT_2F {
        x: r.x + x * k,
        y: r.y + y * k,
    };
    let arc = |x, y, radius: f32, cw: bool| {
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: point(x, y),
            size: D2D_SIZE_F {
                width: k * radius,
                height: k * radius,
            },
            rotationAngle: 0.,
            sweepDirection: if cw {
                D2D1_SWEEP_DIRECTION_CLOCKWISE
            } else {
                D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
            },
            arcSize: D2D1_ARC_SIZE_SMALL,
        })
    };
    sink.BeginFigure(point(14., 16.), D2D1_FIGURE_BEGIN_HOLLOW);
    arc(15., 15., 1., false);
    sink.AddLine(point(15., 13.));
    arc(16., 12., 1., true);
    sink.AddLine(point(19.293, 12.));
    arc(19.793, 10.793, 0.707, false);
    sink.AddLine(point(12.854, 3.854));
    arc(11.146, 3.854, 1.207, false);
    sink.AddLine(point(4.206, 10.794));
    arc(4.706, 12., 0.707, false);
    sink.AddLine(point(8., 12.));
    arc(9., 13., 1., true);
    sink.AddLine(point(9., 15.));
    arc(10., 16., 1., false);
    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
    sink.Close()?;
    Ok(path)
}
#[derive(Default)]
pub(crate) struct PaintCache {
    brush: Option<ID2D1SolidColorBrush>,
    text: Vec<u16>,
}
fn cached_brush<T, E>(
    slot: &mut Option<T>,
    create: impl FnOnce() -> std::result::Result<T, E>,
) -> std::result::Result<&T, E> {
    if slot.is_none() {
        *slot = Some(create()?);
    }
    Ok(slot.as_ref().unwrap())
}
fn encoded<'a>(scratch: &'a mut Vec<u16>, text: &str) -> &'a [u16] {
    scratch.clear();
    scratch.extend(text.encode_utf16());
    scratch
}
pub(crate) unsafe fn draw(
    rt: &ID2D1RenderTarget,
    fonts: &Fonts,
    scene: &Scene,
    gpu: bool,
    icons: &mut Icons,
    cache: &mut PaintCache,
) -> Result<()> {
    draw_regions(rt, fonts, scene, gpu, icons, cache, &[])
}
pub(crate) unsafe fn draw_regions(
    rt: &ID2D1RenderTarget,
    fonts: &Fonts,
    scene: &Scene,
    gpu: bool,
    icons: &mut Icons,
    cache: &mut PaintCache,
    regions: &[Box2],
) -> Result<()> {
    let brush = cached_brush(&mut cache.brush, || {
        rt.CreateSolidColorBrush(&color(0, 1.), None)
    })?;
    let l = scene.layout;
    let palette = Palette::new(scene.dark, scene.contrast);
    rt.SetDpi(scene.dpi as f32, scene.dpi as f32);
    rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
    // Allocate target-bound resources before BeginDraw, so an error cannot
    // leave an open draw or clip stack on either rendering backend.
    let intersects =
        |r: Box2, q: Box2| r.x < q.x + q.w && r.x + r.w > q.x && r.y < q.y + q.h && r.y + r.h > q.y;
    let mut plots = std::collections::BTreeMap::new();
    for (idx, cmd) in l.cmd.iter().enumerate() {
        if let Cmd::Trend(r, plot) = cmd {
            if regions.is_empty() || regions.iter().any(|q| intersects(*r, *q)) {
                plots.insert(idx, plot.areas(rt, *r)?);
            }
        }
    }
    let mut paths = Vec::new();
    let mut gradients = Vec::new();
    for cmd in &l.cmd {
        if let Cmd::Caps(rect, _) = cmd {
            paths.push(caps_path(rt, *rect)?);
        }
        if let Cmd::Polygon(points, _) = cmd {
            let path = rt.GetFactory()?.CreatePathGeometry()?;
            let sink = path.Open()?;
            let (x, y) = points[0];
            sink.BeginFigure(D2D_POINT_2F { x, y }, D2D1_FIGURE_BEGIN_FILLED);
            for &(x, y) in &points[1..] {
                sink.AddLine(D2D_POINT_2F { x, y });
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            paths.push(path);
        }
        if let Cmd::Gradient(rect, kind) = cmd {
            gradients.push(kind.brush(rt, *rect)?);
        }
        if let Cmd::Icon(_, key) = cmd {
            icons.prepare(rt, key)?
        }
    }
    rt.BeginDraw();
    for region in regions
        .iter()
        .copied()
        .map(Some)
        .chain(regions.is_empty().then_some(None))
    {
        if let Some(q) = region {
            rt.PushAxisAlignedClip(&q.rect(), D2D1_ANTIALIAS_MODE_ALIASED);
        }
        let mut gradients = gradients.iter();
        let mut paths = paths.iter();
        let mut preview = false;
        let mut saved = windows::Foundation::Numerics::Matrix3x2::default();
        rt.Clear(Some(&color(
            l.clear_bg,
            if scene.mica && gpu { 0.96 } else { 1. },
        )));
        for (idx, cmd) in l.cmd.iter().enumerate() {
            if let Some(q) = region {
                // Keep nested clip/pop and paint order, including floating cards and flyouts.
                match cmd {
                    Cmd::Text(r, ..)
                    | Cmd::Icon(r, ..)
                    | Cmd::Panel(r, ..)
                    | Cmd::Translucent(r, ..)
                    | Cmd::Charge(r, ..)
                    | Cmd::Trend(r, ..)
                        if !preview && !intersects(r.inset(-1.), q) =>
                    {
                        continue
                    }
                    _ => (),
                }
            }
            match cmd {
                Cmd::Preview(Some(t)) => {
                    rt.GetTransform(&mut saved);
                    rt.SetTransform(&windows::Foundation::Numerics::Matrix3x2 {
                        M11: t.scale,
                        M22: t.scale,
                        M31: t.x,
                        M32: t.y,
                        ..Default::default()
                    });
                    preview = true;
                }
                Cmd::Preview(None) => {
                    rt.SetTransform(&saved);
                    preview = false;
                }
                Cmd::Polygon(_, rgb) => {
                    if let Some(path) = paths.next() {
                        brush.SetColor(&color(*rgb, 1.));
                        rt.FillGeometry(path, brush, None);
                    }
                }
                Cmd::Trend(r, plot) => plot.draw(rt, brush, *r, plots.get(&idx)),
                Cmd::Charge(r, style, pct) => {
                    if let Some(p) = pct.filter(|p| *p > 0) {
                        let mut bar = *r;
                        bar.w *= p.min(100) as f32 / 100.;
                        let (rgb, radius) = style.fill(p, bar, scene, &palette);
                        brush.SetColor(&color(rgb, 1.));
                        rt.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: bar.rect(),
                                radiusX: radius,
                                radiusY: radius,
                            },
                            brush,
                        );
                    }
                }
                Cmd::Gradient(rect, kind) => {
                    let radius = kind.radius();
                    let shape = D2D1_ROUNDED_RECT {
                        rect: rect.rect(),
                        radiusX: radius,
                        radiusY: radius,
                    };
                    if let Some(gradient) = gradients.next() {
                        rt.FillRoundedRectangle(&shape, gradient);
                    }
                }
                Cmd::Clip(rect) => {
                    rt.PushAxisAlignedClip(&rect.rect(), D2D1_ANTIALIAS_MODE_ALIASED)
                }
                Cmd::Pop => rt.PopAxisAlignedClip(),
                Cmd::Line((x, y), (u, v), rgb) => {
                    brush.SetColor(&color(*rgb, 1.));
                    rt.DrawLine(
                        D2D_POINT_2F { x: *x, y: *y },
                        D2D_POINT_2F { x: *u, y: *v },
                        brush,
                        2.,
                        None,
                    );
                }
                Cmd::Icon(rect, key) if key.ends_with("-mask-compact") => {
                    use windows::Win32::Graphics::Gdi::{
                        GetSysColor, COLOR_WINDOW, COLOR_WINDOWTEXT,
                    };
                    let system = |id| color(GetSysColor(id).swap_bytes() >> 8, 1.);
                    brush.SetColor(&system(COLOR_WINDOW));
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect.rect(),
                            radiusX: rect.w * 0.31,
                            radiusY: rect.h * 0.31,
                        },
                        brush,
                    );
                    brush.SetColor(&system(COLOR_WINDOWTEXT));
                    icons.draw_mask(rt, key, &rect.rect(), brush);
                }
                Cmd::Icon(rect, key) => icons.draw(rt, key, &rect.rect()),
                Cmd::UpdateBody(layout,x,y,rgb)=>{
                    brush.SetColor(&color(*rgb,1.));
                    rt.DrawTextLayout(D2D_POINT_2F{x:*x,y:*y},layout,brush,D2D1_DRAW_TEXT_OPTIONS_NONE);
                }
                Cmd::Text(rect, t, style, rgb, align) => {
                    let font = &fonts.0[*style];
                    let _ = font.SetTextAlignment(match align {
                        1 => DWRITE_TEXT_ALIGNMENT_CENTER,
                        2 => DWRITE_TEXT_ALIGNMENT_TRAILING,
                        _ => DWRITE_TEXT_ALIGNMENT_LEADING,
                    });
                    // RGB is opaque by default. Overlay captions can supply an alpha byte.
                    let alpha = (*rgb >> 24) as u8;
                    brush.SetColor(&color(
                        *rgb,
                        if alpha == 0 { 1. } else { alpha as f32 / 255. },
                    ));
                    rt.DrawText(
                        encoded(&mut cache.text, t),
                        font,
                        &rect.rect(),
                        brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                Cmd::Translucent(rect, radius, rgb, opacity) => {
                    let shape = D2D1_ROUNDED_RECT {
                        rect: rect.rect(),
                        radiusX: *radius,
                        radiusY: *radius,
                    };
                    brush.SetColor(&color(*rgb, *opacity));
                    rt.FillRoundedRectangle(&shape, brush);
                }
                Cmd::Stroke(rect, radius, rgb, alpha, width) => {
                    brush.SetColor(&color(*rgb, *alpha));
                    rt.DrawRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect.rect(),
                            radiusX: *radius,
                            radiusY: *radius,
                        },
                        brush,
                        *width,
                        None,
                    );
                }
                Cmd::Caps(rect, ink) => {
                    let path = paths.next().unwrap();
                    brush.SetColor(&color(*ink, 1.));
                    rt.DrawGeometry(path, brush, 1.8 * rect.w / 24., None);
                }
                Cmd::Panel(rect, r, fill, line) => {
                    let round = D2D1_ROUNDED_RECT {
                        rect: if line.is_some() {
                            rect.inset(0.5)
                        } else {
                            *rect
                        }
                        .rect(),
                        radiusX: *r,
                        radiusY: *r,
                    };
                    if *fill <= 0xffffff {
                        brush.SetColor(&color(*fill, 1.));
                        rt.FillRoundedRectangle(&round, brush)
                    }
                    if let Some(stroke) = line {
                        brush.SetColor(&color(*stroke, 1.));
                        rt.DrawRoundedRectangle(&round, brush, 1., None)
                    }
                }
            }
        }
        if region.is_some() {
            rt.PopAxisAlignedClip();
        }
    }
    rt.EndDraw(None, None)
}

#[test]
fn brush_and_utf16_scratch_reuse_is_target_local() {
    let mut slot = None;
    let mut creates = 0;
    let mut text = Vec::with_capacity(64);
    let p = text.as_ptr();
    for _ in 0..100 {
        cached_brush(&mut slot, || {
            creates += 1;
            Ok::<_, ()>(creates)
        })
        .unwrap();
        for label in ["热点 🌡", "", "100 °C"] {
            assert_eq!(
                encoded(&mut text, label),
                label.encode_utf16().collect::<Vec<_>>()
            );
            assert_eq!(text.as_ptr(), p);
        }
    }
    assert_eq!(creates, 1);
    slot = None;
    assert!(cached_brush(&mut slot, || Err(())).is_err());
    cached_brush(&mut slot, || {
        creates += 1;
        Ok::<_, ()>(creates)
    })
    .unwrap();
    assert_eq!(creates, 2);
}

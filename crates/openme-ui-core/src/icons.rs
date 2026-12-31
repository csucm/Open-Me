use std::{cell::OnceCell, collections::HashMap, rc::Rc};
use windows::{
    core::{Error, Result},
    Win32::{
        Foundation::E_FAIL,
        Graphics::{
            Direct2D::{Common::*, *},
            Imaging::*,
        },
        System::Com::*,
        UI::Shell::SHCreateMemStream,
    },
};
const FILES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/icons.rs"));
// Per Graphics, confined to its STA. One lazy slot per packaged key, even
// across device loss. No runtime strings or target resources live here.
struct Pixels<F, P> {
    factory: OnceCell<F>,
    decoded: [OnceCell<P>; FILES.len()],
}
impl<F, P> Default for Pixels<F, P> {
    fn default() -> Self {
        Self {
            factory: OnceCell::new(),
            decoded: std::array::from_fn(|_| OnceCell::new()),
        }
    }
}

#[derive(Default)]
pub(crate) struct IconSource(Rc<Pixels<IWICImagingFactory, IWICBitmap>>);
impl IconSource {
    pub(crate) fn target(&self) -> Icons {
        Icons {
            source: self.0.clone(),
            bitmaps: HashMap::new(),
        }
    }
}

pub struct Icons {
    source: Rc<Pixels<IWICImagingFactory, IWICBitmap>>,
    bitmaps: HashMap<&'static str, ID2D1Bitmap>,
}

fn cached<T>(cell: &OnceCell<T>, create: impl FnOnce() -> Result<T>) -> Result<&T> {
    if let Some(value) = cell.get() {
        return Ok(value);
    }
    let value = create()?;
    Ok(cell.get_or_init(|| value))
}

impl<F, P> Pixels<F, P> {
    fn prepare<B>(
        &self,
        target: &mut HashMap<&'static str, B>,
        key: &str,
        factory: impl FnOnce() -> Result<F>,
        decode: impl FnOnce(&F, usize) -> Result<P>,
        upload: impl FnOnce(&P) -> Result<B>,
    ) -> Result<()> {
        if target.contains_key(key) {
            return Ok(());
        }
        let index = FILES
            .binary_search_by_key(&key, |entry| entry.0)
            .map_err(|_| Error::new(E_FAIL, format!("Missing icon: {key}")))?;
        let pixels = cached(&self.decoded[index], || {
            decode(cached(&self.factory, factory)?, index)
        })?;
        target.insert(FILES[index].0, upload(pixels)?);
        Ok(())
    }
}

impl Icons {
    pub fn release_target(&mut self) {
        self.bitmaps.clear();
    }
    pub unsafe fn prepare(&mut self, rt: &ID2D1RenderTarget, key: &str) -> Result<()> {
        self.source.prepare(
            &mut self.bitmaps,
            key,
            || CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER),
            |factory, index| {
                let stream =
                    SHCreateMemStream(Some(FILES[index].1)).ok_or_else(|| Error::from(E_FAIL))?;
                let decoder = factory.CreateDecoderFromStream(
                    &stream,
                    std::ptr::null(),
                    WICDecodeMetadataCacheOnLoad,
                )?;
                let frame = decoder.GetFrame(0)?;
                let pixels = factory.CreateFormatConverter()?;
                pixels.Initialize(
                    &frame,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.,
                    WICBitmapPaletteTypeCustom,
                )?;
                let size = match key {
                    "OpenRevo" => Some((64, 64)),
                    // The dialog displays at most 420 DIPs. Keep only a 2x copy in the shared cache.
                    "sponsor-wechat" | "sponsor-alipay" | "group" => {
                        let (mut w, mut h) = (0, 0);
                        frame.GetSize(&mut w, &mut h)?;
                        (h > 840).then(|| ((w * 840 + h / 2) / h, 840))
                    }
                    _ => None,
                };
                let decoded = if let Some((width, height)) = size {
                    let scaled = factory.CreateBitmapScaler()?;
                    scaled.Initialize(&pixels, width, height, WICBitmapInterpolationModeFant)?;
                    factory.CreateBitmapFromSource(&scaled, WICBitmapCacheOnLoad)?
                } else {
                    factory.CreateBitmapFromSource(&pixels, WICBitmapCacheOnLoad)?
                };
                Ok(decoded)
            },
            |pixels| rt.CreateBitmapFromWicBitmap(pixels, None),
        )
    }
    pub unsafe fn draw_mask(
        &self,
        rt: &ID2D1RenderTarget,
        key: &str,
        dst: &D2D_RECT_F,
        brush: &ID2D1SolidColorBrush,
    ) {
        if let Some(image) = self.bitmaps.get(key) {
            // Direct2D requires aliased geometry during FillOpacityMask. The
            // antialiased contour comes from the mask's own alpha channel.
            let previous = rt.GetAntialiasMode();
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            rt.FillOpacityMask(
                image,
                brush,
                D2D1_OPACITY_MASK_CONTENT_GRAPHICS,
                Some(dst),
                None,
            );
            rt.SetAntialiasMode(previous);
        }
    }
    pub unsafe fn draw(&self, rt: &ID2D1RenderTarget, key: &str, dst: &D2D_RECT_F) {
        if let Some(image) = self.bitmaps.get(key) {
            rt.DrawBitmap(
                image,
                Some(dst),
                1.,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn one_decode_per_theme_but_upload_per_target() {
        let source = Pixels::default();
        let factories = Cell::new(0);
        let decodes = Cell::new(0);
        let uploads = Cell::new(0);
        let draw = |target: &mut HashMap<_, _>, key: &str| {
            source
                .prepare(
                    target,
                    key,
                    || {
                        factories.set(factories.get() + 1);
                        Ok(())
                    },
                    |_, i| {
                        decodes.set(decodes.get() + 1);
                        Ok(i)
                    },
                    |i| {
                        uploads.set(uploads.get() + 1);
                        Ok((*i, uploads.get()))
                    },
                )
                .unwrap();
        };
        let mut mini = HashMap::new();
        let mut full = HashMap::new();
        let dark = "awake-dark";
        let light = "awake-light";
        draw(&mut mini, dark);
        draw(&mut mini, dark);
        draw(&mut full, dark);
        assert_eq!(mini[dark].0, full[dark].0);
        assert_ne!(mini[dark].1, full[dark].1);
        draw(&mut full, light);
        assert_ne!(full[dark].0, full[light].0);
        mini.clear(); // ResizeBuffers
        draw(&mut mini, dark);
        draw(&mut full, dark);
        assert_eq!(full[dark].1, 2);
        drop((mini, full)); // device loss followed by CPU fallback
        let mut cpu = HashMap::new();
        draw(&mut cpu, dark);
        assert_eq!((factories.get(), decodes.get(), uploads.get()), (1, 2, 5));
    }

    #[test]
    fn failures_do_not_poison_decode_or_target() {
        let source = Pixels::<(), usize>::default();
        let mut target = HashMap::new();
        let key = "OpenRevo";
        let fail = || Error::from(E_FAIL);
        assert!(source
            .prepare(
                &mut target,
                "unknown",
                || panic!(),
                |_, _| panic!(),
                |_| -> Result<()> { panic!() }
            )
            .is_err());
        assert!(source
            .prepare(
                &mut target,
                key,
                || Err(fail()),
                |_, _| panic!(),
                |_| panic!()
            )
            .is_err());
        assert!(source
            .prepare(
                &mut target,
                key,
                || Ok(()),
                |_, _| Err(fail()),
                |_| panic!()
            )
            .is_err());
        assert!(source
            .prepare(&mut target, key, || panic!(), |_, i| Ok(i), |_| Err(fail()))
            .is_err());
        assert!(target.is_empty());
        source
            .prepare(&mut target, key, || panic!(), |_, _| panic!(), |_| Ok(()))
            .unwrap();
        assert_eq!(target.len(), 1);
    }

    #[test]
    fn community_images_are_embedded_in_each_ui_build() {
        for name in ["sponsor-wechat", "sponsor-alipay", "group"] {
            let i = FILES.binary_search_by_key(&name, |e| e.0).unwrap();
            assert!(!FILES[i].1.is_empty());
        }
    }

    #[test]
    fn targets_share_only_their_graphics_source() {
        let source = IconSource::default();
        let a = source.target();
        let b = source.target();
        let weak = Rc::downgrade(&a.source);
        assert!(Rc::ptr_eq(&a.source, &b.source));
        assert!(!Rc::ptr_eq(
            &a.source,
            &IconSource::default().target().source
        ));
        drop((a, b, source));
        assert!(weak.upgrade().is_none());
    }
}

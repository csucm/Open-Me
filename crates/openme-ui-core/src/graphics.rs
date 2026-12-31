use crate::view::{self, Scene};
use std::mem::size_of;
use windows::{
    core::{Error, Interface, Result},
    Win32::{
        Foundation::*,
        Graphics::{
            DXCore::*,
            Direct2D::{Common::*, *},
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::*,
            DirectComposition::*,
            DirectWrite::*,
            Dxgi::{Common::*, *},
            Gdi::*,
        },
        UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION},
    },
};

#[derive(Default)]
pub struct AdapterInfo {
    pub topology: Option<&'static str>,
    pub luid: Option<String>,
    pub actual: Option<String>,
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    pub fallback: Option<String>,
}

fn luid_text(id: LUID) -> String {
    format!("{:08X}:{:08X}", id.HighPart as u32, id.LowPart)
}

unsafe fn property(adapter: &IDXCoreAdapter, key: DXCoreAdapterProperty) -> Result<bool> {
    let mut value = 0u8;
    adapter.GetProperty(key, size_of::<u8>(), (&mut value as *mut u8).cast())?;
    Ok(value == 1)
}

struct Gpu {
    factory: IDXGIFactory6,
    device: ID3D11Device,
    composition: IDCompositionDevice,
}

use crate::icons::{IconSource, Icons};
struct Surface {
    paint: view::PaintCache,
    icons: Icons,
    chain: IDXGISwapChain1,
    target: ID2D1RenderTarget,
    _tree: IDCompositionTarget,
    _root: IDCompositionVisual,
    size: (u32, u32),
}

impl Surface {
    unsafe fn back_buffer(
        factory: &ID2D1Factory,
        chain: &IDXGISwapChain1,
    ) -> Result<ID2D1RenderTarget> {
        let buffer: IDXGISurface = chain.GetBuffer(0)?;
        factory.CreateDxgiSurfaceRenderTarget(&buffer, &properties(false))
    }

    unsafe fn resize(mut self, factory: &ID2D1Factory, size: (u32, u32)) -> Result<Self> {
        // The D2D target owns the last application reference to the old buffer.
        self.icons.release_target();
        self.paint = Default::default();
        drop(self.target);
        self.chain.ResizeBuffers(
            0,
            size.0,
            size.1,
            DXGI_FORMAT_UNKNOWN,
            DXGI_SWAP_CHAIN_FLAG(0),
        )?;
        let target = Self::back_buffer(factory, &self.chain)?;
        Ok(Self {
            target,
            size,
            ..self
        })
    }
}

// Called only if DXCore left a LUID unresolved and a discrete-only choice is
// being considered. Unknown vendors can also make real integrated GPUs.
unsafe fn software_or_indirect(luid: LUID) -> bool {
    use windows::Wdk::Graphics::Direct3D::*;
    let mut adapter = D3DKMT_OPENADAPTERFROMLUID {
        AdapterLuid: luid,
        hAdapter: 0,
    };
    if D3DKMTOpenAdapterFromLuid(&mut adapter).0 < 0 {
        return false;
    }
    let mut kind = D3DKMT_ADAPTERTYPE::default();
    let status = D3DKMTQueryAdapterInfo(&mut D3DKMT_QUERYADAPTERINFO {
        hAdapter: adapter.hAdapter,
        Type: KMTQAITYPE_ADAPTERTYPE,
        pPrivateDriverData: (&mut kind as *mut D3DKMT_ADAPTERTYPE).cast(),
        PrivateDriverDataSize: size_of::<D3DKMT_ADAPTERTYPE>() as u32,
    });
    let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER {
        hAdapter: adapter.hAdapter,
    });
    // Windows SDK d3dkmthk.h, D3DKMT_ADAPTERTYPE.Value
    const SOFTWARE_DEVICE: u32 = 1 << 2;
    const INDIRECT_DISPLAY_DEVICE: u32 = 1 << 6;
    status.0 >= 0 && kind.Anonymous.Value & (SOFTWARE_DEVICE | INDIRECT_DISPLAY_DEVICE) != 0
}

impl Gpu {
    unsafe fn create(info: &mut AdapterInfo) -> Result<Self> {
        if GetSystemMetrics(SM_REMOTESESSION) != 0 {
            return Err(Error::new(E_FAIL, "remote session"));
        }
        let factory: IDXGIFactory6 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
        let core: IDXCoreAdapterFactory = DXCoreCreateAdapterFactory()?;
        let mut integrated = None;
        let mut discrete = Vec::new();
        let mut unresolved = Vec::new();
        let mut finished = false;
        for index in 0..64 {
            let adapter: IDXGIAdapter1 = match factory
                .EnumAdapterByGpuPreference(index, DXGI_GPU_PREFERENCE_MINIMUM_POWER)
            {
                Ok(adapter) => adapter,
                Err(err) if err.code() == DXGI_ERROR_NOT_FOUND => {
                    finished = true;
                    break;
                }
                Err(err) => return Err(err),
            };
            let desc = adapter.GetDesc1()?;

            if desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 | DXGI_ADAPTER_FLAG_REMOTE.0) as u32 != 0
            {
                continue;
            }
            let Ok(candidate) = core.GetAdapterByLuid::<IDXCoreAdapter>(&desc.AdapterLuid) else {
                unresolved.push(desc.AdapterLuid);
                continue;
            };
            match property(&candidate, IsHardware) {
                Ok(false) => continue,
                Err(_) => {
                    unresolved.push(desc.AdapterLuid);
                    continue;
                }
                Ok(true) => (),
            }
            match property(&candidate, IsIntegrated) {
                Ok(true) => {
                    if integrated.is_none() {
                        integrated = Some((adapter, desc));
                    }
                }
                Ok(false) => {
                    if matches!(desc.VendorId, 0x10de | 0x1002 | 0x8086) && desc.DeviceId != 0 {
                        discrete.push((adapter, desc));
                    }
                }
                Err(_) => unresolved.push(desc.AdapterLuid),
            }
        }
        if !factory.IsCurrent().as_bool() {
            return Err(Error::new(E_FAIL, "adapter topology changed"));
        }
        let (adapter, desc) = if let Some(pair) = integrated {
            info.topology = Some("integrated_preferred");
            pair
        } else if finished
            && !discrete.is_empty()
            && unresolved.into_iter().all(|id| software_or_indirect(id))
        {
            // Never query dGPU outputs on the integrated path.
            let pair = discrete
                .into_iter()
                .find(|(adapter, _)| {
                    (0..32)
                        .map_while(|i| adapter.EnumOutputs(i).ok())
                        .any(|output| {
                            output
                                .GetDesc()
                                .is_ok_and(|d| d.AttachedToDesktop.as_bool())
                        })
                })
                .ok_or_else(|| {
                    Error::new(E_FAIL, "no verified display-driving hardware adapter")
                })?;
            info.topology = Some("discrete_only");
            pair
        } else {
            return Err(Error::new(
                E_FAIL,
                "no verified adapter or incomplete topology",
            ));
        };
        if !factory.IsCurrent().as_bool() {
            return Err(Error::new(
                E_FAIL,
                "adapter topology changed during selection",
            ));
        }
        let id = luid_text(desc.AdapterLuid);
        info.luid = Some(id.clone());
        info.name = String::from_utf16_lossy(
            desc.Description
                .split(|&c| c == 0)
                .next()
                .unwrap_or_default(),
        );
        info.vendor = desc.VendorId;
        info.device = desc.DeviceId;
        let mut raw = None;
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut raw),
            None,
            None,
        )?;
        let device = raw.ok_or_else(|| Error::from(E_FAIL))?;
        let dxgi: IDXGIDevice = device.cast()?;
        let actual = luid_text(dxgi.GetAdapter()?.GetDesc()?.AdapterLuid);
        info.actual = Some(actual.clone());
        if actual != id {
            return Err(Error::new(E_FAIL, "D3D11 adapter LUID mismatch"));
        }
        let composition: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
        return Ok(Self {
            factory,
            device,
            composition,
        });
    }

    unsafe fn surface(
        &self,
        factory: &ID2D1Factory,
        hwnd: HWND,
        size: (u32, u32),
        icons: Icons,
    ) -> Result<Surface> {
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: size.0,
            Height: size.1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            ..Default::default()
        };
        let chain = self
            .factory
            .CreateSwapChainForComposition(&self.device, &desc, None)?;
        let target = Surface::back_buffer(factory, &chain)?;
        let tree = self.composition.CreateTargetForHwnd(hwnd, false)?;
        let root = self.composition.CreateVisual()?;
        root.SetContent(&chain)?;
        tree.SetRoot(&root)?;
        Ok(Surface {
            paint: Default::default(),
            icons,
            chain,
            target,
            _tree: tree,
            _root: root,
            size,
        })
    }
}

fn properties(software: bool) -> D2D1_RENDER_TARGET_PROPERTIES {
    D2D1_RENDER_TARGET_PROPERTIES {
        r#type: if software {
            D2D1_RENDER_TARGET_TYPE_SOFTWARE
        } else {
            D2D1_RENDER_TARGET_TYPE_DEFAULT
        },
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: if software {
                D2D1_ALPHA_MODE_IGNORE
            } else {
                D2D1_ALPHA_MODE_PREMULTIPLIED
            },
        },
        ..Default::default()
    }
}

#[derive(Default)]
pub struct LiveStats {
    pub frames: u64,
    pub unchanged_frames: u64,
    pub duplicate_drops: u64,
    pub gap_slots: u64,
    pub modal_timers: u64,
    pub modal_due_checks: u64,
    pub modal_accepted: u64,
    pub modal_conflicts: u64,
    pub modal_gap_slots: u64,
    pub modal_paint_deferred: u64,
    pub stale: u64,
    pub coalesced: u64,
    pub rects: u64,
    pub pixels: u64,
    pub full: u64,
    pub cpu_full: u64,
    pub baseline_full: u64,
    pub error_full: u64,
    pub layouts: u64,
    pub grids: u64,
    pub last_fallback: Option<&'static str>,
    pub injected: Option<&'static str>,
    pub rejected_injection: bool,
}
pub struct Graphics {
    pub live: LiveStats,
    cpu: Option<(ID2D1DCRenderTarget, Icons, view::PaintCache)>,
    pub interactive: bool,
    pub live_resize: bool,
    surfaces: [Option<Surface>; 2],
    icon_source: IconSource,
    gpu: Option<Gpu>,
    factory: ID2D1Factory,
    fonts: view::Fonts,
    pub info: AdapterInfo,
    pub presents: u64,
    pub commits: u64,
    pub cpu_frames: u64,
    pub rebuilds: u32,
    pub recovered: u32,
    pub last_loss: Option<String>,
    dpi: [u32; 2],
}

impl Graphics {
    pub unsafe fn fit_menu(&self, menu: &mut crate::controls::Flyout, height: f32) {
        menu.fit_rates(height);
        self.fonts.fit_plan_menu(menu);
    }
    pub unsafe fn measure_update(&self,s:&mut view::State,w:f32,dpi:u32)->Result<()> {
        self.fonts.measure_update(s,w,dpi)
    }
    pub unsafe fn measure_tuning(&self, d: &mut view::Details, dpi: u32) {
        self.fonts.measure_tuning(d, dpi);
    }
    pub fn shared_width(&self, limit: u64, dpi: u32) -> view::SharedWidths {
        self.fonts.shared_width(limit, dpi)
    }
    pub fn swatch_text_width(&self) -> f32 {
        self.fonts.1
    }
    pub unsafe fn new() -> Result<Self> {
        let mut info = AdapterInfo::default();
        let gpu = Gpu::create(&mut info)
            .map_err(|e| info.fallback = Some(e.to_string()))
            .ok();
        let factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let fonts = view::Fonts::new(&write)?;
        Ok(Self {
            factory,
            fonts,
            gpu,
            info,
            surfaces: [None, None],
            icon_source: IconSource::default(),
            cpu: None,
            interactive: false,
            live_resize: false,
            live: LiveStats::default(),
            presents: 0,
            commits: 0,
            cpu_frames: 0,
            rebuilds: 0,
            recovered: 0,
            last_loss: None,
            dpi: [0; 2],
        })
    }

    pub fn is_gpu(&self) -> bool {
        self.gpu.is_some()
    }

    // Only at the hidden-to-visible boundary, never on animation ticks.
    pub unsafe fn wait_for_transition_frame(&self) -> Result<()> {
        if let Some(gpu) = &self.gpu {
            gpu.composition.WaitForCommitCompletion()?;
        }
        Ok(())
    }

    pub fn backend(&self) -> &'static str {
        if self.is_gpu() {
            "D3D11/D2D/DComp"
        } else {
            "CPU/D2D-GDI"
        }
    }

    /// Local refresh only after the target has a known full baseline. Each
    /// submitted pixel is repainted through the original stack of scene layers.
    pub unsafe fn draw_live(
        &mut self,
        index: usize,
        hwnd: HWND,
        scene: &Scene,
        mut damage: crate::controls::Damage,
    ) -> Result<()> {
        let (w, h) = scene.size;
        for r in &mut damage.0 {
            r.right = r.right.min(w as i32);
            r.bottom = r.bottom.min(h as i32);
        }
        damage.0.retain(|r| r.right > r.left && r.bottom > r.top);
        if damage.0.is_empty() {
            self.live.unchanged_frames += 1;
            return Ok(());
        }
        let area = damage
            .0
            .iter()
            .map(|r| (r.right - r.left) as u64 * (r.bottom - r.top) as u64)
            .sum::<u64>();
        self.live.frames += 1;
        self.live.rects += damage.0.len() as u64;
        self.live.pixels += area;
        let reason = if self.gpu.is_none() {
            self.live.cpu_full += 1;
            "cpu_cached_scene"
        } else if self.dpi[index] != scene.dpi
            || !self.surfaces[index]
                .as_ref()
                .is_some_and(|s| s.size == scene.size)
            || damage.0.len() > 24
            || area * 4 > w as u64 * h as u64 * 3
        {
            self.live.baseline_full += 1;
            "baseline_or_extent"
        } else {
            match self.present_regions(index, scene, &mut damage.0, 1) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    self.live.error_full += 1;
                    self.last_loss = Some(format!("dirty draw: {:?}", e.code()));
                    // A partial present may have failed after drawing; discard
                    // that surface before retrying the full cached command list.
                    self.surfaces[index] = None;
                    "partial_failed"
                }
            }
        };
        self.live.full += 1;
        self.live.last_fallback = Some(reason);
        self.draw(index, hwnd, scene)
    }
    // Composition flip chain, no tearing or DO_NOT_WAIT. Control damage may
    // include the sidebar, outside the sampling damage viewport.
    pub unsafe fn draw_control(
        &mut self,
        index: usize,
        hwnd: HWND,
        scene: &Scene,
        r: view::Box2,
    ) -> Result<()> {
        let (w, h) = scene.size;
        let k = scene.dpi as f32 / 96.;
        let rect = RECT {
            left: (r.x * k).floor().max(0.) as i32,
            top: (r.y * k).floor().max(0.) as i32,
            right: ((r.x + r.w) * k).ceil().min(w as f32) as i32,
            bottom: ((r.y + r.h) * k).ceil().min(h as f32) as i32,
        };
        if self.gpu.is_some()
            && self.dpi[index] == scene.dpi
            && self.surfaces[index]
                .as_ref()
                .is_some_and(|s| s.size == scene.size)
            && rect.right > rect.left
            && rect.bottom > rect.top
        {
            match self.present_regions(index, scene, &mut [rect], 0) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    self.last_loss = Some(format!("control draw: {:?}", e.code()));
                    self.surfaces[index] = None;
                }
            }
        }
        self.draw(index, hwnd, scene)
    }
    unsafe fn present_regions(
        &mut self,
        index: usize,
        scene: &Scene,
        rects: &mut [RECT],
        interval: u32,
    ) -> Result<()> {
        let gpu = self.gpu.as_ref().ok_or_else(|| Error::from(E_FAIL))?;
        let surface = self.surfaces[index]
            .as_mut()
            .ok_or_else(|| Error::from(E_FAIL))?;
        let k = 96. / scene.dpi as f32;
        let clips = rects
            .iter()
            .map(|q| {
                view::Box2::new(
                    q.left as f32 * k,
                    q.top as f32 * k,
                    (q.right - q.left) as f32 * k,
                    (q.bottom - q.top) as f32 * k,
                )
            })
            .collect::<Vec<_>>();
        view::draw_regions(
            &surface.target,
            &self.fonts,
            scene,
            true,
            &mut surface.icons,
            &mut surface.paint,
            &clips,
        )?;
        let params = DXGI_PRESENT_PARAMETERS {
            DirtyRectsCount: rects.len() as u32,
            pDirtyRects: rects.as_mut_ptr(),
            ..Default::default()
        };
        surface
            .chain
            .Present1(interval, DXGI_PRESENT(0), &params)
            .ok()?;
        self.presents += 1;
        gpu.composition.Commit()?;
        self.commits += 1;
        Ok(())
    }
    unsafe fn draw_gpu(&mut self, index: usize, hwnd: HWND, scene: &Scene) -> Result<()> {
        let gpu = self.gpu.as_ref().ok_or_else(|| Error::from(E_FAIL))?;
        let size = scene.size;
        let slot = &mut self.surfaces[index];
        if slot.as_ref().map(|s| s.size) != Some(size) {
            *slot = Some(match slot.take() {
                Some(surface) => surface.resize(&self.factory, size)?,
                None => gpu.surface(&self.factory, hwnd, size, self.icon_source.target())?,
            });
        }
        let surface = slot.as_mut().ok_or_else(|| Error::from(E_FAIL))?;
        view::draw(
            &surface.target,
            &self.fonts,
            scene,
            true,
            &mut surface.icons,
            &mut surface.paint,
        )?;
        surface
            .chain
            .Present(
                if self.live_resize || self.interactive {
                    0
                } else {
                    1
                },
                DXGI_PRESENT(0),
            )
            .ok()?;
        self.presents += 1;
        gpu.composition.Commit()?;
        self.commits += 1;
        Ok(())
    }

    pub unsafe fn draw(&mut self, index: usize, hwnd: HWND, scene: &Scene) -> Result<()> {
        if scene.dpi != self.dpi[index] {
            self.dpi[index] = scene.dpi;
            if let Some(surface) = &mut self.surfaces[index] {
                surface.icons.release_target()
            }
            if let Some((_, icons, _)) = &mut self.cpu {
                icons.release_target()
            }
        }
        if self.gpu.is_some() {
            if let Err(first) = self.draw_gpu(index, hwnd, scene) {
                let code = first.code();
                let recoverable = matches!(
                    code,
                    DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET | D2DERR_RECREATE_TARGET
                );
                self.last_loss = Some(format!("{code:?}"));
                self.surfaces = [None, None];
                self.gpu = None;
                let mut cause = first;
                // Two attempts total per process. Never retry on an idle timer.
                if recoverable && self.rebuilds < 2 {
                    self.rebuilds += 1;
                    let mut info = AdapterInfo::default();
                    match Gpu::create(&mut info) {
                        Ok(gpu) => {
                            self.gpu = Some(gpu);
                            self.info = info;
                            match self.draw_gpu(index, hwnd, scene) {
                                Ok(()) => {
                                    self.recovered += 1;
                                    return Ok(());
                                }
                                Err(err) => {
                                    cause = err;
                                    self.surfaces = [None, None];
                                    self.gpu = None;
                                }
                            }
                        }
                        Err(err) => cause = err,
                    }
                }
                self.info.fallback = Some(format!("composition: {cause}"));
            } else {
                return Ok(());
            }
        }
        if let Err(err) = self.draw_cpu(hwnd, scene) {
            self.cpu = None;
            if err.code() != D2DERR_RECREATE_TARGET {
                return Err(err);
            }
            self.last_loss = Some(format!("{:?}", err.code()));
            self.draw_cpu(hwnd, scene)?;
        }
        Ok(())
    }
    unsafe fn draw_cpu(&mut self, hwnd: HWND, scene: &Scene) -> Result<()> {
        let dc = GetDC(hwnd);
        if dc.is_invalid() {
            return Err(Error::from_win32());
        }
        let bounds = RECT {
            left: 0,
            top: 0,
            right: scene.size.0 as i32,
            bottom: scene.size.1 as i32,
        };
        let result = (|| {
            if self.cpu.is_none() {
                self.cpu = Some((
                    self.factory.CreateDCRenderTarget(&properties(true))?,
                    self.icon_source.target(),
                    Default::default(),
                ));
            }
            let (target, icons, paint) = self.cpu.as_mut().unwrap();
            target.BindDC(dc, &bounds)?;
            view::draw(target, &self.fonts, scene, false, icons, paint)
        })();
        ReleaseDC(hwnd, dc);
        result?;
        self.cpu_frames += 1;
        Ok(())
    }
}

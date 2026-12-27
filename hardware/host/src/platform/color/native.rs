//! Only the color owner thread constructs or uses these resources.
use super::*;
use std::{ffi::c_void, mem::size_of_val};
use windows::{
    core::{s, w, PCWSTR},
    Win32::{
        Devices::Display::*,
        Foundation::{FreeLibrary, BOOL, HANDLE, HMODULE, LUID},
        Graphics::Gdi::{CreateDCW, DeleteDC, HDC},
        System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
    },
};
#[link(name = "gdi32")]
extern "system" {
    fn GetDeviceGammaRamp(dc: HDC, ramp: *mut c_void) -> BOOL;
    fn SetDeviceGammaRamp(dc: HDC, ramp: *const c_void) -> BOOL;
}
type Init = unsafe extern "system" fn() -> BOOL;
type Get = unsafe extern "system" fn(*mut Matrix) -> BOOL;
type Set = unsafe extern "system" fn(*const Matrix) -> BOOL;
struct Module(HMODULE);
impl Drop for Module {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self.0);
        }
    }
}
pub(super) struct Native {
    _dll: Module,
    finish: Init,
    get: Get,
    set: Set,
}
impl Native {
    pub(super) fn open() -> Result<Self, ColorStatus> {
        // The fixed exports use BOOL and pointers to contiguous 25-float MAGCOLOREFFECT.
        // Module stays live until after MagUninitialize, including on unwind.
        unsafe {
            let dll = Module(
                LoadLibraryExW(
                    w!("Magnification.dll"),
                    HANDLE::default(),
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
                .map_err(|_| MISSING)?,
            );
            let init: Init =
                std::mem::transmute(GetProcAddress(dll.0, s!("MagInitialize")).ok_or(MISSING)?);
            let finish: Init =
                std::mem::transmute(GetProcAddress(dll.0, s!("MagUninitialize")).ok_or(MISSING)?);
            let get: Get = std::mem::transmute(
                GetProcAddress(dll.0, s!("MagGetFullscreenColorEffect")).ok_or(MISSING)?,
            );
            let set: Set = std::mem::transmute(
                GetProcAddress(dll.0, s!("MagSetFullscreenColorEffect")).ok_or(MISSING)?,
            );
            if !init().as_bool() {
                return Err(FAILED);
            }
            Ok(Self {
                _dll: dll,
                finish,
                get,
                set,
            })
        }
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.finish)();
        }
    }
}
#[derive(PartialEq, Eq)]
pub(in crate::platform) struct Target {
    name: [u16; 32],
    pub(in crate::platform) path: String,
    pub(in crate::platform) adapter: LUID,
    pub(in crate::platform) source: u32,
    pub(in crate::platform) target: u32,
    pub(in crate::platform) tech: i32,
}
fn string(s: &[u16]) -> Option<String> {
    let value = String::from_utf16(&s[..s.iter().position(|&c| c == 0)?]).ok()?;
    (!value.is_empty()).then_some(value)
}
fn eligible(n: u32, tech: i32, flags: Option<u32>) -> bool {
    n == 1
        && matches!(tech, 0 | 4 | 5 | 6 | 10..=13 | i32::MIN)
        && flags.is_some_and(|bits| bits & 2 == 0)
}
pub(in crate::platform) fn single_sdr() -> Option<Target> {
    // Packet headers always describe the complete containing structure.
    unsafe {
        let (mut n, mut m) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut n, &mut m).0 != 0
            || !(1..=256).contains(&n)
            || !(1..=1024).contains(&m)
        {
            return None;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); n as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); m as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut n,
            paths.as_mut_ptr(),
            &mut m,
            modes.as_mut_ptr(),
            None,
        )
        .0 != 0
            || n != 1
        {
            return None;
        }
        let p = &paths[0];
        let a = p.sourceInfo;
        let b = p.targetInfo;
        if p.flags & 1 == 0 || !b.targetAvailable.as_bool() || a.adapterId != b.adapterId {
            return None;
        }
        let mut info = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO::default();
        info.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            size: size_of_val(&info) as u32,
            adapterId: b.adapterId,
            id: b.id,
        };
        let flags =
            (DisplayConfigGetDeviceInfo(&mut info.header) == 0).then(|| info.Anonymous.value);
        if !eligible(n, b.outputTechnology.0, flags) {
            return None;
        }
        let mut adapter = DISPLAYCONFIG_ADAPTER_NAME::default();
        adapter.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME,
            size: size_of_val(&adapter) as u32,
            adapterId: a.adapterId,
            id: 0,
        };
        if DisplayConfigGetDeviceInfo(&mut adapter.header) != 0
            || !string(&adapter.adapterDevicePath)?
                .to_ascii_uppercase()
                .starts_with(r"\\?\PCI#")
        {
            return None;
        }
        let mut dst = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
        dst.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            size: size_of_val(&dst) as u32,
            adapterId: b.adapterId,
            id: b.id,
        };
        if DisplayConfigGetDeviceInfo(&mut dst.header) != 0
            || dst.outputTechnology != b.outputTechnology
        {
            return None;
        }
        let path = string(&dst.monitorDevicePath)?;
        let instance = openrevo_readonly::display_read::monitor_instance(&path)?;
        if !super::super::rates::physical_panel(
            &path,
            &instance,
            &string(&dst.monitorFriendlyDeviceName)?,
        ) {
            return None;
        }
        let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        src.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size: size_of_val(&src) as u32,
            adapterId: a.adapterId,
            id: a.id,
        };
        if DisplayConfigGetDeviceInfo(&mut src.header) != 0
            || !string(&src.viewGdiDeviceName)?.starts_with(r"\\.\DISPLAY")
        {
            return None;
        }
        Some(Target {
            name: src.viewGdiDeviceName,
            path,
            adapter: a.adapterId,
            source: a.id,
            target: b.id,
            tech: b.outputTechnology.0,
        })
    }
}
struct Dc(HDC);
impl Drop for Dc {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.0);
        }
    }
}
impl Target {
    fn dc(&self) -> Option<Dc> {
        if single_sdr().as_ref() != Some(self) {
            return None;
        }
        let h = unsafe {
            CreateDCW(
                w!("DISPLAY"),
                PCWSTR(self.name.as_ptr()),
                PCWSTR::null(),
                None,
            )
        };
        if h.is_invalid() {
            return None;
        }
        let dc = Dc(h);
        (single_sdr().as_ref() == Some(self)).then_some(dc)
    }
}
impl Device for Native {
    type Target = Target;
    fn matrix(&self) -> Option<Matrix> {
        let mut m = [0.; 25];
        unsafe { (self.get)(&mut m) }.as_bool().then_some(m)
    }
    fn set_matrix(&self, m: &Matrix) -> bool {
        unsafe { (self.set)(m) }.as_bool()
    }
    fn target(&self) -> Option<Target> {
        single_sdr()
    }
    fn read(&self, t: &Target) -> Option<Ramp> {
        let dc = t.dc()?;
        let mut r = [[0; 256]; 3];
        unsafe { GetDeviceGammaRamp(dc.0, r.as_mut_ptr().cast()) }
            .as_bool()
            .then_some(r)
    }
    fn set(&self, t: &Target, r: &Ramp) -> bool {
        let Some(dc) = t.dc() else { return false };
        unsafe { SetDeviceGammaRamp(dc.0, r.as_ptr().cast()) }.as_bool()
    }
}
#[test]
fn unknown_hdr_virtual_and_clones_never_qualify() {
    for tech in [-1, 15, 16, 17, 18] {
        assert!(!eligible(1, tech, Some(0)));
    }
    for flags in [Some(2), Some(3), None] {
        assert!(!eligible(1, 11, flags));
    }
    assert!(!eligible(2, 11, Some(1)));
    assert!(eligible(1, 11, Some(1)));
}

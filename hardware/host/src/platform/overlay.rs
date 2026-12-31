//! Query Windows directly. A custom GUID is restored verbatim, never mapped
//! to an approximate built-in scheme. DC policy shares only the library loader.
use windows::{
    core::{s, GUID},
    Win32::{
        Foundation::{FreeLibrary, HANDLE, HMODULE},
        System::LibraryLoader::*,
    },
};
pub(super) struct Library(pub(super) HMODULE);
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self.0);
        }
    }
}
pub(super) fn library() -> Option<Library> {
    unsafe {
        LoadLibraryExA(
            s!("powrprof.dll"),
            HANDLE::default(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .ok()
        .map(Library)
    }
}
pub(super) fn current() -> Option<u128> {
    let lib = library()?;
    let mut id = GUID::zeroed();
    unsafe {
        let f: unsafe extern "system" fn(*mut GUID) -> u32 =
            std::mem::transmute(GetProcAddress(lib.0, s!("PowerGetEffectiveOverlayScheme"))?);
        (f(&mut id) == 0).then(|| id.to_u128())
    }
}
pub(super) fn set(id: u128) -> bool {
    let mode = match id {
        0x961cc777_2547_4f9d_8174_7d86181b8a7a => 1,
        0 => 2,
        0xded574b5_45a0_4f42_8737_46345c09c238 => 3,
        _ => {
            let Some(lib) = library() else { return false };
            unsafe {
                let Some(f) = GetProcAddress(lib.0, s!("PowerSetActiveOverlayScheme")) else {
                    return false;
                };
                let apply: unsafe extern "system" fn(*const GUID) -> u32 = std::mem::transmute(f);
                return apply(&GUID::from_u128(id)) == 0;
            }
        }
    };
    openrevo_core::system::power::apply_native_windows_overlay(mode).is_ok()
}

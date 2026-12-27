//! Original registry-only presence gate and static cache; no worker or logger.
use std::sync::atomic::{AtomicI8, Ordering};
static HAS_NVIDIA_DGPU: AtomicI8 = AtomicI8::new(-1);
pub struct Observation { pub available: bool, pub fresh: bool }
pub fn observe() -> Observation {
    let cached = HAS_NVIDIA_DGPU.load(Ordering::Relaxed);
    if cached != -1 { return Observation { available: cached == 1, fresh: false }; }
    #[cfg(windows)]
    {
        let is_nv = probe_nvidia_presence_registry();
        HAS_NVIDIA_DGPU.store(if is_nv { 1 } else { 0 }, Ordering::SeqCst);
        Observation { available: is_nv, fresh: true }
    }
    #[cfg(not(windows))]
    { Observation { available: false, fresh: false } }
}
pub fn is_nvidia_dgpu_available() -> bool { observe().available }
pub fn is_discrete_gpu_name(name: &str) -> bool {
    let u = name.to_uppercase();
    if u.is_empty()
        || u.contains("BASIC")
        || u.contains("MIRAGE")
        || u.contains("REMOTE")
        || u.contains("VIRTUAL")
        || u.contains("ORAY")
        || u.contains("TODESK")
        || u.contains("MUMU")
        || u.contains("GAMEVIEWER")
        || u.contains("AUDIO")
    {
        return false;
    }

    if u.contains("UHD") || u.contains("IRIS") || u.contains("HD GRAPHICS") {
        return false;
    }

    let is_discrete_vendor_series = u.contains("NVIDIA")
        || u.contains("GEFORCE")
        || u.contains("RTX")
        || u.contains("GTX")
        || u.contains("QUADRO")
        || u.contains("TITAN")
        || u.contains("RADEON RX")
        || u.contains("RADEON PRO")
        || (u.contains("ARC") && (
            u.contains("A3") || u.contains("A5") || u.contains("A7")
            || u.contains("B5") || u.contains("B7") || u.contains("PRO A")
        ));

    is_discrete_vendor_series
}
pub fn is_nvidia_gpu_name(name: &str) -> bool {
    let u = name.to_uppercase();
    if !is_discrete_gpu_name(name) {
        return false;
    }
    u.contains("NVIDIA") || u.contains("GEFORCE") || u.contains("RTX") || u.contains("GTX") || u.contains("QUADRO") || u.contains("TITAN")
}
#[cfg(windows)]
fn probe_nvidia_presence_registry() -> bool {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ,
    };

    // 0. Quick OEM registry contract probe
    let oem_key_str: Vec<u16> = "SOFTWARE\\OEM\\GamingCenter2\\ItemSupport\0".encode_utf16().collect();
    let mut h_oem = HKEY::default();
    unsafe {
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(oem_key_str.as_ptr()), 0, KEY_READ, &mut h_oem).is_ok() {
            let mut val: u32 = 0;
            let mut val_size = std::mem::size_of::<u32>() as u32;
            let mut val_type = windows::Win32::System::Registry::REG_DWORD;
            let is_nv_val: Vec<u16> = "IsNvGpu\0".encode_utf16().collect();
            if RegQueryValueExW(
                h_oem,
                PCWSTR(is_nv_val.as_ptr()),
                None,
                Some(&mut val_type),
                Some(&mut val as *mut u32 as *mut _),
                Some(&mut val_size),
            ).is_ok() && val == 1 {
                let _ = RegCloseKey(h_oem);
                return true;
            }
            let _ = RegCloseKey(h_oem);
        }
    }

    // 1. Dynamic Win32 PnP Display Class Enumeration (handles unlimited driver reinstallations/reboots)
    let base_class_str: Vec<u16> = "SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\0".encode_utf16().collect();
    let mut h_base = HKEY::default();
    unsafe {
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(base_class_str.as_ptr()), 0, KEY_READ, &mut h_base).is_ok() {
            let mut index = 0;
            loop {
                let mut name_buf = [0u16; 64];
                let mut name_len = name_buf.len() as u32;
                let ret = RegEnumKeyExW(
                    h_base,
                    index,
                    PWSTR(name_buf.as_mut_ptr()),
                    &mut name_len,
                    None,
                    PWSTR::null(),
                    None,
                    None,
                );
                if ret.is_err() {
                    break;
                }

                let sub_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
                if sub_name.len() == 4 && sub_name.chars().all(|c| c.is_ascii_digit()) {
                    let full_subkey = format!("SYSTEM\\CurrentControlSet\\Control\\Class\\{{4d36e968-e325-11ce-bfc1-08002be10318}}\\{}\0", sub_name);
                    let wide_full: Vec<u16> = full_subkey.encode_utf16().collect();
                    let mut h_sub = HKEY::default();
                    if RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(wide_full.as_ptr()), 0, KEY_READ, &mut h_sub).is_ok() {
                        let mut buf = [0u16; 256];
                        let mut size = (buf.len() * 2) as u32;
                        let mut data_type = REG_SZ;
                        let val_name: Vec<u16> = "DriverDesc\0".encode_utf16().collect();

                        if RegQueryValueExW(
                            h_sub,
                            PCWSTR(val_name.as_ptr()),
                            None,
                            Some(&mut data_type),
                            Some(buf.as_mut_ptr() as *mut _),
                            Some(&mut size),
                        ).is_ok() {
                            let len = (size as usize / 2).saturating_sub(1);
                            let desc = String::from_utf16_lossy(&buf[..len]).trim().to_string();
                            if is_nvidia_gpu_name(&desc) {
                                let _ = RegCloseKey(h_sub);
                                let _ = RegCloseKey(h_base);
                                return true;
                            }
                        }
                        let _ = RegCloseKey(h_sub);
                    }
                }
                index += 1;
            }
            let _ = RegCloseKey(h_base);
        }
    }
    false
}

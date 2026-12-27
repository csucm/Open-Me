//! Isolated physical-panel and Win11 ACM resolver for ICC operations.
//! The gamma/filter resolver remains in `platform::color::native`.
use super::{digest, Panel, Res};
use openme_protocol::{AcmStatus, ColorMode, IccReason};
use std::mem::{offset_of, size_of};
use windows::{
    core::{s, w},
    Win32::{
        Devices::Display::*,
        Foundation::{HMODULE, LUID},
        System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
    },
};

const GET_ACM2: DISPLAYCONFIG_DEVICE_INFO_TYPE = DISPLAYCONFIG_DEVICE_INFO_TYPE(15);
const SET_WCG: DISPLAYCONFIG_DEVICE_INFO_TYPE = DISPLAYCONFIG_DEVICE_INFO_TYPE(17);
const GET_LEGACY: DISPLAYCONFIG_DEVICE_INFO_TYPE = DISPLAYCONFIG_DEVICE_INFO_TYPE(9);
const ACTIVE_SDR: u32 = 0;
const ACTIVE_WCG: u32 = 1;
const ACTIVE_HDR: u32 = 2;
const VALUE_SUPPORTED: u32 = 1 << 6;
const VALUE_USER_ENABLE: u32 = 1 << 7;
const VALUE_LIMITED: u32 = 1 << 3;

#[repr(C)]
#[derive(Clone, Copy)]
struct GetAdvancedColorInfo2 {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    value: u32,
    color_encoding: u32,
    bits_per_channel: u32,
    active_color_mode: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct SetWcgState {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    enable_wcg: u32,
}
const _: () = assert!(size_of::<DISPLAYCONFIG_DEVICE_INFO_HEADER>() == 20);
const _: () = assert!(offset_of!(DISPLAYCONFIG_DEVICE_INFO_HEADER, id) == 16);
const _: () = assert!(size_of::<GetAdvancedColorInfo2>() == 36);
const _: () = assert!(offset_of!(GetAdvancedColorInfo2, value) == 20);
const _: () = assert!(offset_of!(GetAdvancedColorInfo2, color_encoding) == 24);
const _: () = assert!(offset_of!(GetAdvancedColorInfo2, bits_per_channel) == 28);
const _: () = assert!(offset_of!(GetAdvancedColorInfo2, active_color_mode) == 32);
const _: () = assert!(size_of::<SetWcgState>() == 24);
const _: () = assert!(offset_of!(SetWcgState, enable_wcg) == 20);

type SetDeviceInfo = unsafe extern "system" fn(*const DISPLAYCONFIG_DEVICE_INFO_HEADER) -> i32;

#[derive(Clone, Debug)]
pub(super) struct Route {
    pub(super) panel: Panel,
    pub(super) topology: [u8; 32],
    pub(super) acm: AcmStatus,
    setter: Option<SetDeviceInfo>,
}

impl Route {
    pub(super) fn adapter(&self) -> LUID {
        LUID {
            HighPart: self.panel.adapter_luid_hi,
            LowPart: self.panel.adapter_luid_lo,
        }
    }
    pub(super) fn set(&self, enabled: bool) -> Res<()> {
        let Some(setter) = self.setter.filter(|_| self.acm.writable()) else {
            return Err(diag!(
                acm_guard,
                IccReason::Unsupported,
                supported = self.acm.supported,
                limited = self.acm.limited,
                setter = self.setter.is_some()
            ));
        };
        let packet = SetWcgState {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: SET_WCG,
                size: size_of::<SetWcgState>() as u32,
                adapterId: self.adapter(),
                id: self.panel.target_id,
            },
            enable_wcg: u32::from(enabled),
        };
        let code = unsafe { setter(&packet.header) };
        if code == 0 {
            Ok(())
        } else {
            Err(diag!(acm_write, IccReason::Readback, code = code))
        }
    }
}

fn optional_text(value: &[u16]) -> Option<String> {
    let end = value.iter().position(|v| *v == 0)?;
    String::from_utf16(&value[..end]).ok()
}

fn text(value: &[u16]) -> Option<String> {
    optional_text(value).filter(|s| !s.is_empty())
}

fn setter() -> Option<SetDeviceInfo> {
    let module: HMODULE = unsafe { GetModuleHandleW(w!("user32.dll")) }
        .map_err(|e| diag!(user32, IccReason::Unsupported, code = e.code().0))
        .ok()?;
    unsafe {
        GetProcAddress(module, s!("DisplayConfigSetDeviceInfo")).map(|p| std::mem::transmute(p))
    }
    .or_else(|| {
        diag!(acm_setter, IccReason::Unsupported);
        None
    })
}

fn check_adapter(adapter: LUID) -> Res<()> {
    let mut packet = DISPLAYCONFIG_ADAPTER_NAME::default();
    packet.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME,
        size: size_of::<DISPLAYCONFIG_ADAPTER_NAME>() as u32,
        adapterId: adapter,
        id: 0,
    };
    let code = unsafe { DisplayConfigGetDeviceInfo(&mut packet.header) };
    if code != 0 {
        return Err(diag!(adapter_query, IccReason::Panel, code = code));
    }
    let path =
        text(&packet.adapterDevicePath).ok_or_else(|| diag!(adapter_path, IccReason::Panel))?;
    if !path.to_ascii_uppercase().starts_with(r"\\?\PCI#") {
        return Err(diag!(adapter_pci, IccReason::Panel));
    }
    Ok(())
}

fn decode(
    code: i32,
    value: u32,
    mode: u32,
    setter: bool,
    legacy: impl FnOnce() -> Res<u32>,
) -> Res<AcmStatus> {
    match code {
        0 => {
            let active = match mode {
                ACTIVE_SDR => ColorMode::Sdr,
                ACTIVE_WCG => ColorMode::Wcg,
                ACTIVE_HDR => {
                    return Err(diag!(
                        acm_mode,
                        IccReason::Hdr,
                        acm_mode = mode,
                        acm_flags = value
                    ))
                }
                _ => {
                    return Err(diag!(
                        acm_mode,
                        IccReason::AmbiguousColor,
                        acm_mode = mode,
                        acm_flags = value
                    ))
                }
            };
            if value & VALUE_SUPPORTED == 0 || value & VALUE_LIMITED != 0 {
                diag!(
                    acm_readonly,
                    IccReason::Unsupported,
                    acm_mode = mode,
                    acm_flags = value
                );
            }
            Ok(AcmStatus {
                supported: value & VALUE_SUPPORTED != 0,
                enabled: value & VALUE_USER_ENABLE != 0,
                limited: value & VALUE_LIMITED != 0,
                setter,
                mode: active,
            })
        }
        50 | 87 | 120 => {
            diag!(acm_legacy, IccReason::Unsupported, code = code);
            let flags = legacy()?;
            if flags & 2 != 0 {
                return Err(diag!(
                    legacy_mode,
                    IccReason::AmbiguousColor,
                    acm_flags = flags
                ));
            }
            Ok(AcmStatus {
                mode: ColorMode::Sdr,
                ..Default::default()
            })
        }
        _ => Err(diag!(acm_query, IccReason::Readback, code = code)),
    }
}

fn advanced(adapter: LUID, target: u32, can_set: bool) -> Res<AcmStatus> {
    unsafe {
        let mut packet = GetAdvancedColorInfo2 {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: GET_ACM2,
                size: size_of::<GetAdvancedColorInfo2>() as u32,
                adapterId: adapter,
                id: target,
            },
            value: 0,
            color_encoding: 0,
            bits_per_channel: 0,
            active_color_mode: 0,
        };
        let code = DisplayConfigGetDeviceInfo(&mut packet.header);
        decode(
            code,
            packet.value,
            packet.active_color_mode,
            can_set,
            || {
                let mut legacy = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO::default();
                legacy.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: GET_LEGACY,
                    size: size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>() as u32,
                    adapterId: adapter,
                    id: target,
                };
                let code = DisplayConfigGetDeviceInfo(&mut legacy.header);
                if code != 0 {
                    return Err(diag!(legacy_query, IccReason::Unsupported, code = code));
                }
                Ok(legacy.Anonymous.value)
            },
        )
    }
}

fn query_paths() -> Res<Vec<DISPLAYCONFIG_PATH_INFO>> {
    unsafe {
        for _ in 0..2 {
            let (mut count, mut modes) = (0, 0);
            let code = GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut count, &mut modes).0;
            if code != 0 || !(1..=256).contains(&count) || !(1..=1024).contains(&modes) {
                return Err(diag!(
                    path_sizes,
                    IccReason::Panel,
                    code = code,
                    count = count,
                    modes = modes
                ));
            }
            let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); count as usize];
            let mut mode_count = modes;
            let mut path_count = count;
            let code = QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize].as_mut_ptr(),
                None,
            )
            .0;
            if code == 0 {
                paths.truncate(path_count as usize);
                return Ok(paths);
            }
            if code != 122 {
                return Err(diag!(paths, IccReason::Panel, code = code));
            }
        }
        Err(diag!(paths_changed, IccReason::Panel, code = 122))
    }
}

// Resolve clones before any device lookup. A virtual target can share the
// internal source even if it cannot supply a PCI adapter or a monitor name.
fn internal(paths: &[DISPLAYCONFIG_PATH_INFO]) -> Res<(&DISPLAYCONFIG_PATH_INFO, [u8; 32])> {
    let active = paths.iter().filter(|p| p.flags & 1 != 0);
    let mut embedded = active
        .clone()
        .filter(|p| matches!(p.targetInfo.outputTechnology.0, 6 | 11 | 13 | i32::MIN));
    let chosen = embedded
        .next()
        .ok_or_else(|| diag!(no_internal, IccReason::Panel, count = paths.len() as u32))?;
    let src = chosen.sourceInfo;
    let dst = chosen.targetInfo;
    let tech = dst.outputTechnology.0;
    let count = 1 + embedded.count();
    if count != 1 {
        return Err(diag!(many_internal, IccReason::Panel, count = count as u32));
    }
    if !dst.targetAvailable.as_bool() || src.adapterId != dst.adapterId {
        return Err(diag!(
            route,
            IccReason::Panel,
            tech = tech,
            available = dst.targetAvailable.0,
            same_adapter = src.adapterId == dst.adapterId
        ));
    }
    let count = active
        .clone()
        .filter(|p| p.sourceInfo.adapterId == src.adapterId && p.sourceInfo.id == src.id)
        .count();
    if count != 1 {
        return Err(diag!(
            clone_source,
            IccReason::Panel,
            count = count as u32,
            tech = tech
        ));
    }
    // Path order alone can change while the display routes remain identical.
    let mut keys: Vec<_> = active
        .map(|p| {
            let a = p.sourceInfo;
            let b = p.targetInfo;
            [
                a.adapterId.LowPart,
                a.adapterId.HighPart as u32,
                a.id,
                b.adapterId.LowPart,
                b.adapterId.HighPart as u32,
                b.id,
                b.outputTechnology.0 as u32,
                b.targetAvailable.0 as u32,
            ]
        })
        .collect();
    keys.sort_unstable();
    let mut hash = super::Sha256::new();
    use super::Digest;
    for field in keys.into_iter().flatten() {
        hash.update(field.to_le_bytes());
    }
    Ok((chosen, hash.finalize().into()))
}

pub(super) fn current() -> Res<Route> {
    let paths = query_paths()?;
    let (p, topology) = internal(&paths)?;
    let adapter = p.targetInfo.adapterId;
    let source = p.sourceInfo.id;
    let target = p.targetInfo.id;
    check_adapter(adapter)?;
    let mut info = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
    info.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
        size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
        adapterId: adapter,
        id: target,
    };
    let code = unsafe { DisplayConfigGetDeviceInfo(&mut info.header) };
    let tech = p.targetInfo.outputTechnology.0;
    if code != 0 || info.outputTechnology != p.targetInfo.outputTechnology {
        return Err(diag!(
            target,
            IccReason::Panel,
            code = code,
            tech = tech,
            reported = info.outputTechnology.0
        ));
    }
    let path = text(&info.monitorDevicePath)
        .ok_or_else(|| diag!(monitor_path, IccReason::Panel, tech = tech))?;
    let instance = openrevo_readonly::display_read::monitor_instance(&path)
        .ok_or_else(|| diag!(monitor_instance, IccReason::Panel, tech = tech))?;
    // CCD may omit the EDID friendly name even on a physical laptop panel.
    let friendly = optional_text(&info.monitorFriendlyDeviceName)
        .ok_or_else(|| diag!(friendly_utf16, IccReason::Panel, tech = tech))?;
    if !super::super::rates::physical_panel(&path, &instance, &friendly) {
        return Err(diag!(
            physical,
            IccReason::Panel,
            tech = tech,
            has_friendly = !friendly.is_empty()
        ));
    }
    let setter = setter();
    let acm = advanced(adapter, target, setter.is_some())?;
    Ok(Route {
        panel: Panel {
            adapter_luid_hi: adapter.HighPart,
            adapter_luid_lo: adapter.LowPart,
            source_id: source,
            target_id: target,
            monitor_hash: digest(path.to_ascii_uppercase().as_bytes()),
        },
        topology,
        acm,
        setter,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_friendly_is_optional_but_paths_and_virtual_filters_are_not() {
        let friendly = optional_text(&[0; 64]).unwrap();
        assert_eq!(friendly, "");
        assert!(text(&[0; 128]).is_none());
        assert_eq!(optional_text(&[65, 0, 66]).as_deref(), Some("A"));
        assert!(optional_text(&[65, 66]).is_none());
        assert!(optional_text(&[0xd800, 0]).is_none());
        let physical = |label| {
            super::super::super::rates::physical_panel(
                r"\\?\DISPLAY#ABC1234#4&abc&0&UID123#{guid}",
                r"DISPLAY\ABC1234\4&abc&0&UID123",
                label,
            )
        };
        assert!(physical(&friendly));
        assert!(physical("Internal display"));
        assert!(!physical("Virtual display"));
        assert!(!physical("Miracast"));
    }
    #[test]
    fn packet_layout_is_sdk_compatible() {
        assert_eq!(size_of::<GetAdvancedColorInfo2>(), 36);
        assert_eq!(size_of::<SetWcgState>(), 24);
        assert_eq!(offset_of!(GetAdvancedColorInfo2, active_color_mode), 32);
    }
    fn route(src: u32, dst: u32, tech: i32) -> DISPLAYCONFIG_PATH_INFO {
        let mut p = DISPLAYCONFIG_PATH_INFO::default();
        p.flags = 1;
        p.sourceInfo.id = src;
        p.targetInfo.id = dst;
        p.targetInfo.targetAvailable = true.into();
        p.targetInfo.outputTechnology = DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY(tech);
        p
    }
    #[test]
    fn independent_extensions_and_all_active_clones() {
        let panel = route(1, 7, 11);
        let ext = route(2, 8, 5);
        let hash = |p: &[DISPLAYCONFIG_PATH_INFO]| internal(p).map(|(_, h)| h);
        assert_eq!(internal(&[ext, panel]).unwrap().0.targetInfo.id, 7);
        assert_eq!(hash(&[panel, ext]), hash(&[ext, panel]));
        assert_ne!(hash(&[panel]), hash(&[panel, ext]));
        for tech in [5, 15, 17] {
            let mut mirror = route(1, 9, tech);
            if tech != 5 {
                mirror.targetInfo.adapterId.LowPart = 42;
            }
            assert_eq!(hash(&[panel, mirror]), Err(IccReason::Panel));
            mirror.sourceInfo.adapterId.LowPart = 99;
            assert!(hash(&[panel, mirror]).is_ok());
            assert_ne!(hash(&[panel]), hash(&[panel, mirror]));
            mirror.flags = 0;
            assert_eq!(hash(&[panel]), hash(&[panel, mirror]));
        }
        for tech in [6, 11, 13, i32::MIN] {
            let second = route(2, 9, tech);
            assert!(hash(&[second]).is_ok());
            assert_eq!(hash(&[panel, second]), Err(IccReason::Panel));
        }
        for paths in [vec![], vec![ext], vec![route(0, 8, 17)]] {
            assert_eq!(hash(&paths), Err(IccReason::Panel));
        }
    }
    #[test]
    fn get2_mode_policy_missing_setter_and_legacy_fallback() {
        let read = |flags, mode, set| decode(0, flags, mode, set, || panic!("unexpected fallback"));
        let sdr = read(64, 0, true).unwrap();
        assert!(sdr.writable() && !sdr.enabled && !sdr.pending());
        let wcg = read(192, 1, true).unwrap();
        assert!(wcg.writable() && wcg.enabled && !wcg.pending());
        assert!(read(192, 0, true).unwrap().pending());
        assert!(read(64, 1, true).unwrap().pending());
        assert!(!read(72, 0, true).unwrap().writable());
        assert!(!read(64, 0, false).unwrap().writable());
        assert!(!read(0, 0, true).unwrap().writable());
        assert_eq!(read(192, 2, true), Err(IccReason::Hdr));
        assert_eq!(read(192, 3, true), Err(IccReason::AmbiguousColor));
        for code in [50, 87, 120] {
            let old = decode(code, 192, 1, true, || Ok(1)).unwrap();
            assert_eq!(old.mode, ColorMode::Sdr);
            assert!(!old.writable() && !old.setter);
            assert_eq!(
                decode(code, 0, 0, true, || Ok(2)),
                Err(IccReason::AmbiguousColor)
            );
            assert_eq!(
                decode(code, 0, 0, true, || Err(IccReason::Unsupported)),
                Err(IccReason::Unsupported)
            );
        }
        assert_eq!(decode(5, 0, 0, true, || panic!()), Err(IccReason::Readback));
    }
}

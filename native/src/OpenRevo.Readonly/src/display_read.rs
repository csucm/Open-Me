use serde::Serialize;
use std::mem::size_of;
use windows::{core::{PCWSTR,HRESULT},Win32::{Foundation::{ERROR_INSUFFICIENT_BUFFER,HWND},Devices::{Display::*,DeviceAndDriverInstallation::{SetupDiCreateDeviceInfoList,SetupDiDestroyDeviceInfoList,SetupDiGetDeviceInstanceIdW,SetupDiGetDeviceInterfaceDetailW,SetupDiOpenDeviceInterfaceW,SP_DEVICE_INTERFACE_DATA,SP_DEVINFO_DATA}},Graphics::Gdi::*}};
pub fn text(bytes: &[u16]) -> String {
    String::from_utf16_lossy(&bytes[..bytes.iter().position(|v| *v == 0).unwrap_or(bytes.len())])
}
pub fn panel_code(name: &str) -> Option<String> {
    let normalized = name.replace('#', "\\");
    let parts: Vec<_> = normalized.split('\\').filter(|s| !s.is_empty()).collect();
    parts
        .windows(2)
        .find(|p| p[0].eq_ignore_ascii_case("DISPLAY") || p[0].eq_ignore_ascii_case("MONITOR"))
        .map(|p| p[1].to_owned())
}
pub fn monitor_instance(path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    unsafe {
        let set = SetupDiCreateDeviceInfoList(None, HWND::default()).ok()?;
        let instance = (|| {
            let path = wide(path);
            let mut interface = SP_DEVICE_INTERFACE_DATA {
                cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                ..Default::default()
            };
            SetupDiOpenDeviceInterfaceW(set, PCWSTR(path.as_ptr()), 0, Some(&mut interface))
                .ok()?;
            let mut device = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            let error =
                SetupDiGetDeviceInterfaceDetailW(set, &interface, None, 0, None, Some(&mut device))
                    .err()?;
            if error.code() != HRESULT::from_win32(ERROR_INSUFFICIENT_BUFFER.0) {
                return None;
            }
            // MAX_DEVICE_ID_LEN includes the trailing null.
            let mut id = [0u16; 200];
            SetupDiGetDeviceInstanceIdW(set, &device, Some(&mut id), None).ok()?;
            let id = text(&id);
            (!id.is_empty()).then(|| id.to_ascii_uppercase())
        })();
        let _ = SetupDiDestroyDeviceInfoList(set);
        instance
    }
}
pub fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
pub fn adapter_description(name: &str) -> String {
    unsafe {
        for index in 0..64 {
            let mut device = DISPLAY_DEVICEW {
                cb: size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            if !EnumDisplayDevicesW(PCWSTR::null(), index, &mut device, 0).as_bool() {
                break;
            }
            if text(&device.DeviceName).eq_ignore_ascii_case(name) {
                return text(&device.DeviceString);
            }
        }
        String::new()
    }
}
pub unsafe fn read_mode(device: &str, index: ENUM_DISPLAY_SETTINGS_MODE) -> Result<DEVMODEW, String> {
    let name = wide(device);
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    if !EnumDisplaySettingsExW(PCWSTR(name.as_ptr()), index, &mut mode, EDS_ROTATEDMODE).as_bool() {
        mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        if !EnumDisplaySettingsW(PCWSTR(name.as_ptr()), index, &mut mode).as_bool() {
            return Err("无法读取内屏显示模式".into());
        }
    }
    Ok(mode)
}
#[derive(Clone,Debug,Serialize)]
#[serde(rename_all="PascalCase")]
pub struct PanelRead {
    pub width: u32,
    pub height: u32,
    pub hertz: u32,
    pub rates: Vec<u32>,
    pub device: String,
    pub panel: String,
    #[serde(skip)]
    pub monitor_path: String,
    #[serde(skip)]
    pub instance: Option<String>,
    #[serde(skip)]
    pub source_adapter: windows::Win32::Foundation::LUID,
    #[serde(skip)]
    pub target_adapter: windows::Win32::Foundation::LUID,
}
impl PanelRead {
 pub fn read()->Result<Self,String> { Self::read_with_rates(true) }
    pub fn read_with_rates(include_rates: bool) -> Result<Self, String> {
        unsafe {
            let mut paths = Vec::new();
            let mut read_ok = false;
            for _ in 0..3 {
                let (mut path_count, mut mode_count) = (0, 0);
                let status = GetDisplayConfigBufferSizes(
                    QDC_ONLY_ACTIVE_PATHS,
                    &mut path_count,
                    &mut mode_count,
                );
                if status.0 != 0 {
                    return Err(format!("无法枚举活动显示路径 ({})", status.0));
                }
                if path_count > 256 || mode_count > 1024 {
                    return Err("显示路径超出边界".into());
                }
                paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
                let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
                let status = QueryDisplayConfig(
                    QDC_ONLY_ACTIVE_PATHS,
                    &mut path_count,
                    paths.as_mut_ptr(),
                    &mut mode_count,
                    modes.as_mut_ptr(),
                    None,
                );
                if status.0 == 122 {
                    continue;
                }
                if status.0 != 0 {
                    return Err(format!("读取显示路径失败 ({})", status.0));
                }
                if path_count as usize > paths.len() {
                    return Err("显示路径返回边界无效".into());
                }
                paths.truncate(path_count as usize);
                read_ok = true;
                break;
            }
            if !read_ok {
                return Err("显示拓扑持续变化，请重试".into());
            }
            let mut candidates = Vec::new();
            for path in &paths {
                if path.flags & 1 == 0
                    || !path.targetInfo.targetAvailable.as_bool()
                    || !matches!(path.targetInfo.outputTechnology.0, 6 | 11 | 13 | i32::MIN)
                {
                    continue;
                }
                let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                    header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                        size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                        adapterId: path.sourceInfo.adapterId,
                        id: path.sourceInfo.id,
                    },
                    ..Default::default()
                };
                let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                    header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                        size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                        adapterId: path.targetInfo.adapterId,
                        id: path.targetInfo.id,
                    },
                    ..Default::default()
                };
                if DisplayConfigGetDeviceInfo(&mut source.header) != 0
                    || DisplayConfigGetDeviceInfo(&mut target.header) != 0
                {
                    continue;
                }
                let device = text(&source.viewGdiDeviceName);
                let name = text(&target.monitorFriendlyDeviceName);
                let description =
                    format!("{} {name}", adapter_description(&device)).to_ascii_lowercase();
                if [
                    "virtual",
                    "remote",
                    "gameviewer",
                    "easy&light",
                    "indirect",
                    "miracast",
                ]
                .iter()
                .any(|s| description.contains(s))
                {
                    continue;
                }
                let path_name = text(&target.monitorDevicePath);
                let panel = panel_code(&path_name).unwrap_or_else(|| "未知".into());
                let shared = paths
                    .iter()
                    .filter(|p| {
                        p.sourceInfo.adapterId == path.sourceInfo.adapterId
                            && p.sourceInfo.id == path.sourceInfo.id
                    })
                    .count()
                    > 1;
                candidates.push((
                    device,
                    panel,
                    path_name,
                    shared,
                    path.sourceInfo.adapterId,
                    path.targetInfo.adapterId,
                ));
            }
            if candidates.len() != 1 {
                return Err(format!(
                    "活动内置屏候选数量为{}，未选择外接或虚拟屏",
                    candidates.len()
                ));
            }
            let (device, panel, monitor_path, shared, source_adapter, target_adapter) =
                candidates.remove(0);
            if shared {
                return Err("内置屏共用克隆显示源，未开放控制".into());
            }
            let mode = read_mode(&device, ENUM_CURRENT_SETTINGS)?;
            if mode.dmPelsWidth == 0 || mode.dmPelsHeight == 0 || mode.dmDisplayFrequency <= 1 {
                return Err("内屏当前模式无效".into());
            }
            let mut rates = std::collections::BTreeSet::new();
            if include_rates {
                for index in 0..1024 {
                    let Ok(candidate) = read_mode(&device, ENUM_DISPLAY_SETTINGS_MODE(index)) else {
                        break;
                    };
                    let resolution = candidate.dmPelsWidth == mode.dmPelsWidth
                        && candidate.dmPelsHeight == mode.dmPelsHeight
                        || candidate.dmPelsWidth == mode.dmPelsHeight
                            && candidate.dmPelsHeight == mode.dmPelsWidth;
                    if resolution
                        && candidate.dmBitsPerPel == mode.dmBitsPerPel
                        && candidate.dmDisplayFrequency > 1
                    {
                        rates.insert(candidate.dmDisplayFrequency);
                    }
                }
            }
            if rates.is_empty() {
                rates.insert(mode.dmDisplayFrequency);
            }
            Ok(Self {
                width: mode.dmPelsWidth,
                height: mode.dmPelsHeight,
                hertz: mode.dmDisplayFrequency,
                rates: rates.into_iter().collect(),
                device,
                panel,
                instance: include_rates.then(|| monitor_instance(&monitor_path)).flatten(),
                monitor_path,
                source_adapter,
                target_adapter,
            })
        }
    }
}

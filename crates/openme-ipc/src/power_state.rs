//! Consult cached PnP power data, never load a display driver to test residency.
use windows::{
    core::PCWSTR,
    Win32::{
        Devices::DeviceAndDriverInstallation::*,
        Foundation::{ERROR_NO_MORE_ITEMS, HWND},
        System::Power::{PowerDeviceD0, PowerDeviceD3, CM_POWER_DATA},
    },
};
struct Devices(HDEVINFO);
impl Drop for Devices {
    fn drop(&mut self) {
        unsafe {
            let _ = SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}
pub fn discrete_awake() -> bool {
    discrete_state().is_some_and(|(_, awake)| awake)
}
/// A local adapter key and D0 (true) or D3 (false). Never export the instance ID.
pub fn discrete_state() -> Option<(u64, bool)> {
    let mut sample = None;
    display_state(false, &mut sample)
        .then_some(sample)
        .flatten()
}
fn classify(size: u32, power: &CM_POWER_DATA) -> Option<bool> {
    if size as usize != size_of::<CM_POWER_DATA>() || power.PD_Size != size {
        return None;
    }
    let d = power.PD_MostRecentPowerState;
    (d == PowerDeviceD0 || d == PowerDeviceD3).then_some(d == PowerDeviceD0)
}
/// UEFI alone is a boot preference, not proof of the running topology.
/// Require successful enumeration and exactly one present PCI display.
pub fn only_nvidia_display() -> bool {
    display_state(true, &mut None)
}
fn display_state(topology: bool, sample: &mut Option<(u64, bool)>) -> bool {
    unsafe {
        let Ok(set) = SetupDiGetClassDevsW(
            Some(&GUID_DEVCLASS_DISPLAY),
            PCWSTR::null(),
            HWND::default(),
            DIGCF_PRESENT,
        ) else {
            return false;
        };
        let set = Devices(set);
        let mut found = false;
        for index in 0..64 {
            let mut d = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            if let Err(e) = SetupDiEnumDeviceInfo(set.0, index, &mut d) {
                return found && e.code() == ERROR_NO_MORE_ITEMS.to_hresult();
            }
            let mut id = [0u16; 512];
            if SetupDiGetDeviceInstanceIdW(set.0, &d, Some(&mut id), None).is_err() {
                return false;
            }
            let instance = String::from_utf16_lossy(&id).to_ascii_uppercase();
            if !instance.starts_with(r"PCI\VEN_10DE&") {
                if topology && !instance.starts_with(r"ROOT\") && !instance.starts_with(r"SWD\") {
                    return false;
                }
                continue;
            }
            if topology {
                if found {
                    return false;
                }
                found = true;
                continue;
            }
            let mut bytes = [0u8; size_of::<CM_POWER_DATA>()];
            let mut size = 0;
            if found
                || SetupDiGetDeviceRegistryPropertyW(
                    set.0,
                    &d,
                    SPDRP_DEVICE_POWER_DATA,
                    None,
                    Some(&mut bytes),
                    Some(&mut size),
                )
                .is_err()
                || size as usize != bytes.len()
            {
                return false;
            }
            let data = bytes.as_ptr().cast::<CM_POWER_DATA>().read_unaligned();
            let Some(awake) = classify(size, &data) else {
                return false;
            };
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut hash = DefaultHasher::new();
            instance.hash(&mut hash);
            *sample = Some((hash.finish(), awake));
            found = true;
        }
        false
    }
}

#[test]
fn only_complete_d0_or_d3_are_observations() {
    use windows::Win32::System::Power::{PowerDeviceD1, PowerDeviceD2};
    let size = size_of::<CM_POWER_DATA>() as u32;
    for (state, result) in [
        (PowerDeviceD0, Some(true)),
        (PowerDeviceD3, Some(false)),
        (PowerDeviceD1, None),
        (PowerDeviceD2, None),
    ] {
        let p = CM_POWER_DATA {
            PD_Size: size,
            PD_MostRecentPowerState: state,
            ..Default::default()
        };
        assert_eq!(classify(size, &p), result);
        assert_eq!(classify(size - 1, &p), None)
    }
}

use super::{check, invalid, io, Policy};
use crate::platform::{overlay, switches};
use windows::{
    core::{s, GUID},
    Win32::{
        Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS},
        System::{LibraryLoader::GetProcAddress, Power::*, Registry::HKEY},
    },
};

pub(super) struct Windows;
const CPU: GUID = GUID::from_u128(0x54533251_82be_4824_96c1_47b60b740d00);
const KEYS: [(GUID, GUID); 5] = [
    (CPU, GUID::from_u128(0xbc5038f7_23e0_4960_96da_33abaf5935ec)),
    (CPU, GUID::from_u128(0xbe337238_0d82_4146_a960_4f3749d470c7)),
    (CPU, GUID::from_u128(0x36687f9e_e3a5_4dbf_b1dc_15eb381c6863)),
    (CPU, GUID::from_u128(0x36687f9e_e3a5_4dbf_b1dc_15eb381c6864)),
    (
        GUID::from_u128(0x501a4d13_42af_4429_9fd1_a8218c268e20),
        GUID::from_u128(0xee12f906_d277_404b_b6da_e5fa1a576df5),
    ),
];

type GetDc = unsafe extern "system" fn(*mut GUID) -> u32;
type SetDc = unsafe extern "system" fn(*const GUID) -> u32;
fn configured(value: Option<u128>) -> io::Result<Option<u128>> {
    let lib = overlay::library().ok_or_else(invalid)?;
    // x64 powrprof 10.0.26100.9949: get writes 16 bytes through RCX,
    // set forwards RCX as the GUID pointer and passes DC (DL=0). Both
    // return a Win32 status in EAX. The library lives through both calls.
    unsafe {
        let get = GetProcAddress(lib.0, s!("PowerGetUserConfiguredDCPowerMode"));
        let set = GetProcAddress(lib.0, s!("PowerSetUserConfiguredDCPowerMode"));
        let (Some(get), Some(set)) = (get, set) else {
            // A supply check followed by SetActiveOverlay is racy on replug.
            // Older Windows gets DC indices only, never the generic setter.
            return if value.is_none() {
                Ok(None)
            } else {
                Err(invalid())
            };
        };
        let get: GetDc = std::mem::transmute(get);
        if let Some(v) = value {
            let set: SetDc = std::mem::transmute(set);
            check(set(&GUID::from_u128(v)) == 0)?;
        }
        let mut guid = GUID::zeroed();
        check(get(&mut guid) == 0)?;
        Ok(Some(guid.to_u128()))
    }
}
impl Policy for Windows {
    fn active(&self) -> io::Result<u128> {
        switches::active().map(|g| g.to_u128()).ok_or_else(invalid)
    }
    fn exists(&self, plan: u128) -> io::Result<bool> {
        // Only a successful complete enumeration proves deletion. A missing
        // setting, access error, or truncated enumeration must retain backup.
        for index in 0..=1024 {
            let mut g = GUID::zeroed();
            let mut size = size_of::<GUID>() as u32;
            let status = unsafe {
                PowerEnumerate(
                    HKEY::default(),
                    None,
                    None,
                    ACCESS_SCHEME,
                    index,
                    Some((&mut g as *mut GUID).cast()),
                    &mut size,
                )
            };
            if status == ERROR_NO_MORE_ITEMS {
                return Ok(false);
            }
            check(status == ERROR_SUCCESS && size == 16)?;
            if g.to_u128() == plan {
                return Ok(true);
            }
        }
        Err(invalid())
    }
    fn read(&self, plan: u128, i: usize) -> io::Result<u32> {
        let (group, key) = KEYS.get(i).ok_or_else(invalid)?;
        let mut value = 0;
        check(
            unsafe {
                PowerReadDCValueIndex(
                    HKEY::default(),
                    Some(&GUID::from_u128(plan)),
                    Some(group),
                    Some(key),
                    &mut value,
                )
            } == 0,
        )?;
        Ok(value)
    }
    fn write(&self, plan: u128, i: usize, value: u32) -> io::Result<()> {
        let (group, key) = KEYS.get(i).ok_or_else(invalid)?;
        check(
            unsafe {
                PowerWriteDCValueIndex(
                    HKEY::default(),
                    &GUID::from_u128(plan),
                    Some(group),
                    Some(key),
                    value,
                )
            } == 0,
        )
    }
    fn refresh_if_active(&self, plan: u128) -> io::Result<()> {
        if self.active()? != plan {
            return Ok(());
        }
        let g = GUID::from_u128(plan);
        check(
            unsafe { PowerSetActiveScheme(HKEY::default(), Some(&g)) } == ERROR_SUCCESS
                && self.active()? == plan,
        )
    }
    fn mode(&self) -> io::Result<Option<u128>> {
        configured(None)
    }
    fn set_mode(&self, value: u128) -> io::Result<()> {
        check(configured(Some(value))? == Some(value))
    }
    fn effective_dc(&self) -> io::Result<()> {
        if crate::platform::online() == Some(false) {
            let mode = overlay::current();
            if crate::platform::online() == Some(false) {
                check(mode == Some(super::BEST))?;
            }
        }
        Ok(())
    }
}

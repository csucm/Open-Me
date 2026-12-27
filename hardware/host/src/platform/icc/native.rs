//! Windows SDK icm.h ABI. The library outlives all calls and returned buffers.
use super::panel;
use super::*;
use std::os::windows::ffi::OsStrExt;
use windows::{
    core::{s, w},
    Win32::{
        Foundation::{FreeLibrary, LocalFree, HANDLE, HLOCAL, HMODULE, LUID},
        System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
    },
};

type Scope = unsafe extern "system" fn(LUID, u32, *mut i32) -> i32;
type List = unsafe extern "system" fn(i32, LUID, u32, *mut *mut *mut u16, *mut u32) -> i32;
type DefaultName = unsafe extern "system" fn(i32, LUID, u32, i32, i32, *mut *mut u16) -> i32;
type Add = unsafe extern "system" fn(i32, *const u16, LUID, u32, i32, i32) -> i32;
type Set = unsafe extern "system" fn(i32, *const u16, i32, i32, LUID, u32) -> i32;
type Remove = unsafe extern "system" fn(i32, *const u16, LUID, u32, i32) -> i32;
type Install = unsafe extern "system" fn(*const u16, *const u16) -> i32;
type Uninstall = unsafe extern "system" fn(*const u16, *const u16, i32) -> i32;
const ICC: i32 = 0;
const SDR: i32 = 7;
#[link(name = "kernel32")]
extern "system" {
    fn GetSystemDirectoryW(path: *mut u16, size: u32) -> u32;
}
fn system_dir() -> Res<PathBuf> {
    let mut p = [0u16; 512];
    let len = unsafe { GetSystemDirectoryW(p.as_mut_ptr(), p.len() as u32) } as usize;
    if len == 0 || len >= p.len() {
        return Err(diag!(
            system_directory,
            IccReason::Storage,
            len = len as u32
        ));
    }
    Ok(PathBuf::from(
        String::from_utf16(&p[..len])
            .map_err(|_| diag!(system_directory_utf16, IccReason::Storage))?,
    )
    .join(r"spool\drivers\color"))
}
struct Module(HMODULE);
impl Drop for Module {
    fn drop(&mut self) {
        unsafe {
            if let Err(e) = FreeLibrary(self.0) {
                diag!(free_module, IccReason::Storage, code = e.code().0);
            }
        }
    }
}
struct Buffer(HLOCAL);
impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            if !self.0 .0.is_null() && !LocalFree(self.0).0.is_null() {
                diag!(free_buffer, IccReason::Storage);
            }
        }
    }
}
pub(super) struct Api {
    _module: Module,
    route: panel::Route,
    adapter: LUID,
    selected: ProfileScope,
    scope: Scope,
    list: List,
    default: DefaultName,
    add: Add,
    set: Set,
    remove: Remove,
    install: Install,
    uninstall: Uninstall,
}
fn selected_scope(hr: i32, scope: i32) -> Res<ProfileScope> {
    match (hr, scope) {
        (0, 0) => Ok(ProfileScope::SystemWide),
        (0, 1) => Ok(ProfileScope::CurrentUser),
        _ => Err(diag!(
            user_scope,
            IccReason::Scope,
            code = hr,
            scope = scope
        )),
    }
}
// Only an independently confirmed empty list can corroborate a missing
// default. A missing file in an existing association is not a clean baseline.
unsafe fn default_name(hr: i32, value: *mut u16, empty: bool) -> Res<Option<String>> {
    if empty && value.is_null() && matches!(hr as u32, 0 | 0x8007_0002) {
        return Ok(None);
    }
    if hr != 0 {
        return Err(diag!(
            default_query,
            IccReason::Readback,
            code = hr,
            empty = empty,
            has_default = !value.is_null()
        ));
    }
    if empty && !value.is_null() && *value == 0 {
        return Ok(None);
    }
    name(value).map(Some).map_err(|r| {
        diag!(
            default_name,
            r,
            empty = empty,
            has_default = !value.is_null()
        )
    })
}
#[test]
fn default_uses_unique_list_spelling_only_for_ascii_case() {
    let list = vec!["OEM.icm".to_owned(), "second.icc".to_owned()];
    assert_eq!(
        canonical_default(Some("oem.ICM".into()), &list)
            .unwrap()
            .as_deref(),
        Some("OEM.icm")
    );
    assert!(canonical_default(Some("missing.icm".into()), &list).is_err());
    assert!(canonical_default(Some("ä.icm".into()), &["Ä.icm".into()]).is_err());
    assert!(canonical_default(
        Some("OEM.icm".into()),
        &["OEM.icm".into(), "oem.ICM".into()]
    )
    .is_err());
    assert!(canonical_default(None, &list).is_err());
    assert_eq!(canonical_default(None, &[]).unwrap(), None);
}
#[test]
fn scope_and_empty_readback_are_fail_closed() {
    assert_eq!(selected_scope(0, 1), Ok(ProfileScope::CurrentUser));
    assert_eq!(selected_scope(0, 0), Ok(ProfileScope::SystemWide));
    for (hr, scope) in [(0, -1), (0, 2), (-1, 0), (-1, 1)] {
        assert_eq!(selected_scope(hr, scope), Err(IccReason::Scope));
    }
    let null = std::ptr::null_mut();
    unsafe {
        for hr in [0, 0x8007_0002u32 as i32] {
            assert_eq!(default_name(hr, null, true), Ok(None));
            assert!(default_name(hr, null, false).is_err());
        }
        assert!(default_name(0x8007_0005u32 as i32, null, true).is_err());
        assert!(default_name(0, wide("../bad.icm").as_mut_ptr(), false).is_err());
    }
}
// Keep one spelling for directory IDs, default comparison and persisted snapshots.
fn canonical_default(mut default: Option<String>, list: &[String]) -> Res<Option<String>> {
    let missing = || {
        diag!(
            default_list,
            IccReason::Readback,
            list_len = list.len() as u32,
            has_default = default.is_some()
        )
    };
    let Some(value) = default.as_ref() else {
        return if list.is_empty() {
            Ok(None)
        } else {
            Err(missing())
        };
    };
    let mut matches = list.iter().filter(|item| item.eq_ignore_ascii_case(value));
    let Some(item) = matches.next() else {
        return Err(missing());
    };
    if matches.next().is_some() {
        return Err(missing());
    }
    if item != value {
        default = Some(item.clone());
    }
    Ok(default)
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
unsafe fn name(p: *const u16) -> Res<String> {
    if p.is_null() {
        return Err(IccReason::Readback);
    }
    for n in 0..=240 {
        if *p.add(n) == 0 {
            let text = String::from_utf16(std::slice::from_raw_parts(p, n))
                .map_err(|_| IccReason::Readback)?;
            return if safe(&text) {
                Ok(text)
            } else {
                Err(IccReason::Readback)
            };
        }
    }
    Err(IccReason::Readback)
}
impl Api {
    pub fn open() -> Res<Self> {
        let route = panel::current()?;
        let panel = &route.panel;
        let adapter = LUID {
            HighPart: panel.adapter_luid_hi,
            LowPart: panel.adapter_luid_lo,
        };
        unsafe {
            let dll = Module(
                LoadLibraryExW(
                    w!("mscms.dll"),
                    HANDLE::default(),
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
                .map_err(|e| diag!(load_module, IccReason::Unsupported, code = e.code().0))?,
            );
            macro_rules! export {
                ($symbol:literal,$ty:ident) => {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(
                        GetProcAddress(dll.0, s!($symbol))
                            .ok_or_else(|| diag!($ty, IccReason::Unsupported))?,
                    )
                };
            }
            let mut raw_scope = -1;
            let scope_fn: Scope = export!("ColorProfileGetDisplayUserScope", Scope);
            let selected = selected_scope(
                scope_fn(adapter, panel.source_id, &mut raw_scope),
                raw_scope,
            )?;
            Ok(Self {
                adapter,
                route,
                selected,
                scope: scope_fn,
                list: export!("ColorProfileGetDisplayList", List),
                default: export!("ColorProfileGetDisplayDefault", DefaultName),
                add: export!("ColorProfileAddDisplayAssociation", Add),
                set: export!("ColorProfileSetDisplayDefaultAssociation", Set),
                remove: export!("ColorProfileRemoveDisplayAssociation", Remove),
                install: export!("InstallColorProfileW", Install),
                uninstall: export!("UninstallColorProfileW", Uninstall),
                _module: dll,
            })
        }
    }
    fn guard(&self) -> Res<()> {
        let current = panel::current()?;
        if current.panel != self.route.panel || current.topology != self.route.topology {
            return Err(diag!(
                panel_drift,
                IccReason::Panel,
                topology = current.topology != self.route.topology
            ));
        }
        let mut scope = -1;
        let hr = unsafe { (self.scope)(self.adapter, self.route.panel.source_id, &mut scope) };
        if selected_scope(hr, scope)? != self.selected || current.acm != self.route.acm {
            return Err(diag!(
                guard_drift,
                IccReason::Conflict,
                scope = scope,
                acm_changed = current.acm != self.route.acm
            ));
        }
        Ok(())
    }
    fn pair(&self) -> Res<(Vec<String>, Option<String>)> {
        let src = self.route.panel.source_id;
        unsafe {
            let mut ptr = std::ptr::null_mut();
            let mut count = 0;
            let hr = (self.list)(
                self.selected as i32,
                self.adapter,
                src,
                &mut ptr,
                &mut count,
            );
            if hr != 0 {
                return Err(diag!(
                    list_query,
                    IccReason::Readback,
                    scope = self.selected as i32,
                    code = hr
                ));
            }
            let _list = Buffer(HLOCAL(ptr.cast()));
            if count > 128 || (count != 0 && ptr.is_null()) {
                return Err(diag!(list_buffer, IccReason::Readback, count = count));
            }
            let mut list = if count == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(ptr, count as usize)
                    .iter()
                    .map(|p| name(*p).map_err(|r| diag!(list_name, r, count = count)))
                    .collect::<Res<Vec<_>>>()?
            };
            list.sort();
            let mut value = std::ptr::null_mut();
            let default_hr = (self.default)(
                self.selected as i32,
                self.adapter,
                src,
                ICC,
                SDR,
                &mut value,
            );
            let _name = Buffer(HLOCAL(value.cast()));
            let default = default_name(default_hr, value, list.is_empty())?;
            Ok((list, default))
        }
    }
}

// CCD and the two profile queries are not an atomic snapshot. Retry only this
// specific contradictory pair, never a mutation or a different scope.
fn guarded_pair(
    stage: ReadStage,
    scope: ProfileScope,
    mode: ColorMode,
    guard: impl Fn() -> Res<()>,
    mut pair: impl FnMut() -> Res<(Vec<String>, Option<String>)>,
) -> Res<(Vec<String>, Option<String>)> {
    guard()?;
    for retry in [false, true] {
        let (list, default) = pair()?;
        guard()?;
        if list.is_empty() && default.is_some() {
            diag!(
                default_list,
                IccReason::Readback,
                stage = stage as u8,
                scope = scope as i32,
                count = list.len() as u32,
                has_default = true,
                mode = mode as u8,
                retry = retry
            );
            if retry {
                return Err(IccReason::Readback);
            }
            continue;
        }
        let default = canonical_default(default, &list)?;
        return Ok((list, default));
    }
    unreachable!()
}
#[test]
fn contradictory_pair_only_retries_once_under_same_guard() {
    use std::cell::Cell;
    for case in [
        "consistent",
        "settled",
        "missing",
        "drift",
        "persistent",
        "fault",
    ] {
        let calls = Cell::new(0);
        let result = guarded_pair(
            ReadStage::Post,
            ProfileScope::CurrentUser,
            ColorMode::Sdr,
            || {
                if case == "drift" && calls.get() == 1 {
                    Err(IccReason::Conflict)
                } else {
                    Ok(())
                }
            },
            || {
                calls.set(calls.get() + 1);
                match case {
                    "fault" => Err(IccReason::Scope),
                    "missing" => Ok((vec![], None)),
                    "consistent" => Ok((vec!["a.icm".into()], Some("a.icm".into()))),
                    "settled" if calls.get() == 2 => {
                        Ok((vec!["b.icm".into()], Some("B.icm".into())))
                    }
                    _ => Ok((vec![], Some("a.icm".into()))),
                }
            },
        );
        assert_eq!(
            calls.get(),
            if matches!(case, "settled" | "persistent") {
                2
            } else {
                1
            }
        );
        match case {
            "drift" => assert_eq!(result, Err(IccReason::Conflict)),
            "fault" => assert_eq!(result, Err(IccReason::Scope)),
            "persistent" => assert_eq!(result, Err(IccReason::Readback)),
            "settled" => assert_eq!(result.unwrap().1.as_deref(), Some("b.icm")),
            _ => assert!(result.is_ok()),
        }
    }
}
impl System for Api {
    fn live(&self, stage: ReadStage) -> Res<Live> {
        let (list, default) = guarded_pair(
            stage,
            self.selected,
            self.route.acm.mode,
            || self.guard(),
            || self.pair(),
        )?;
        Ok(Live {
            panel: self.route.panel.clone(),
            topology: self.route.topology,
            scope: self.selected,
            acm: self.route.acm,
            default,
            list,
        })
    }
    fn installed(&self, n: &str) -> Res<Option<[u8; 32]>> {
        if !safe(n) {
            return Err(diag!(installed_name, IccReason::Invalid));
        }
        let path = system_dir()?.join(n);
        match std::fs::symlink_metadata(&path) {
            Ok(_) => Ok(Some(digest(
                &files::profile(&path).map_err(|r| diag!(installed_read, r))?,
            ))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(diag!(
                installed_stat,
                IccReason::Storage,
                code = e.raw_os_error().unwrap_or(0)
            )),
        }
    }
    fn install(&self, path: &Path) -> Res<()> {
        let n = path
            .file_name()
            .and_then(|x| x.to_str())
            .ok_or_else(|| diag!(install_name, IccReason::Invalid))?;
        if !n.starts_with("OpenMe_") || self.installed(n)?.is_some() {
            return Err(diag!(install_conflict, IccReason::Install));
        }
        let arg: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        self.guard()?;
        if unsafe { (self.install)(std::ptr::null(), arg.as_ptr()) } == 0 {
            return Err(diag!(
                install,
                IccReason::Install,
                code = std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
            ));
        }
        Ok(())
    }
    fn associate(&self, n: &str, op: Association) -> Res<()> {
        self.guard()?;
        let name = wide(n);
        let hr = unsafe {
            if op != Association::Remove {
                (self.add)(
                    self.selected as i32,
                    name.as_ptr(),
                    self.adapter,
                    self.route.panel.source_id,
                    i32::from(op == Association::AddDefault),
                    0,
                )
            } else {
                (self.remove)(
                    self.selected as i32,
                    name.as_ptr(),
                    self.adapter,
                    self.route.panel.source_id,
                    0,
                )
            }
        };
        if hr != 0 {
            return Err(diag!(
                association,
                IccReason::Readback,
                code = hr,
                scope = self.selected as i32,
                remove = op == Association::Remove
            ));
        }
        Ok(())
    }
    fn select(&self, n: &str) -> Res<()> {
        self.guard()?;
        let hr = unsafe {
            (self.set)(
                self.selected as i32,
                wide(n).as_ptr(),
                ICC,
                SDR,
                self.adapter,
                self.route.panel.source_id,
            )
        };
        if hr != 0 {
            return Err(diag!(
                select,
                IccReason::Readback,
                code = hr,
                scope = self.selected as i32
            ));
        }
        Ok(())
    }
    fn set_acm(&self, enabled: bool) -> Res<Live> {
        self.guard()?;
        self.route.set(enabled)?;
        let fresh = Self::open()?;
        fresh.live(ReadStage::Post)
    }
    fn unreferenced(&self, _: &str) -> bool {
        // A per-display list cannot prove absence of references by another
        // user or disconnected display. Never infer global ownership from it.
        false
    }
    fn uninstall(&self, n: &str) -> Res<()> {
        self.guard()?;
        if !self.unreferenced(n) {
            return Err(diag!(uninstall_guard, IccReason::Conflict));
        }
        if unsafe { (self.uninstall)(std::ptr::null(), wide(n).as_ptr(), 1) } == 0 {
            return Err(diag!(
                uninstall,
                IccReason::Conflict,
                code = std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
            ));
        }
        Ok(())
    }
}

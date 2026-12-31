use crate::{cache, wire::Failure::*, Result};
use std::{
    fs::File,
    path::{Path, PathBuf},
    ptr,
};
use windows::{
    core::{w, HSTRING, PWSTR},
    Win32::{
        Foundation::*,
        Security::{Authorization::*, *},
        System::{Registry::*, Threading::*},
    },
};
struct Owned(HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
struct Local(HLOCAL);
impl Drop for Local {
    fn drop(&mut self) {
        unsafe {
            let _ = LocalFree(self.0);
        }
    }
}
fn sid(p: PSID) -> Result<String> {
    let mut out = PWSTR::null();
    unsafe {
        ConvertSidToStringSidW(p, &mut out).map_err(|_| Identity)?;
        let _mem = Local(HLOCAL(out.0.cast()));
        out.to_string().map_err(|_| Identity)
    }
}
fn account(process: HANDLE) -> Result<(String, u32, i32, u32)> {
    unsafe {
        let mut h = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut h).map_err(|_| Identity)?;
        let token = Owned(h);
        let mut bytes = 0;
        let mut user = [0u64; 128];
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(user.as_mut_ptr().cast()),
            size_of_val(&user) as u32,
            &mut bytes,
        )
        .map_err(|_| Identity)?;
        let name = sid((*(user.as_ptr().cast::<TOKEN_USER>())).User.Sid)?;
        let mut session = 0u32;
        GetTokenInformation(
            token.0,
            TokenSessionId,
            Some(ptr::addr_of_mut!(session).cast()),
            4,
            &mut bytes,
        )
        .map_err(|_| Identity)?;
        let mut stats = TOKEN_STATISTICS::default();
        GetTokenInformation(
            token.0,
            TokenStatistics,
            Some(ptr::addr_of_mut!(stats).cast()),
            size_of_val(&stats) as u32,
            &mut bytes,
        )
        .map_err(|_| Identity)?;
        Ok((
            name,
            session,
            stats.AuthenticationId.HighPart,
            stats.AuthenticationId.LowPart,
        ))
    }
}
fn trusted(s: &str) -> bool {
    matches!(
        s,
        "S-1-5-18"
            | "S-1-5-32-544"
            | "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464"
    )
}
// Mirror InstallLocation.Check on the pinned chain, including OWNER RIGHTS.
fn protected(path: &Path, volume: bool) -> Result<()> {
    let mut owner = PSID::default();
    let mut acl = ptr::null_mut();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        GetNamedSecurityInfoW(
            &HSTRING::from(path.as_os_str()),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            Some(&mut acl),
            None,
            &mut sd,
        )
        .ok()
        .map_err(|_| Identity)?;
        let _mem = Local(HLOCAL(sd.0));
        if acl.is_null() || owner.0.is_null() {
            return Err(Identity);
        }
        let mut owned = trusted(&sid(owner)?);
        let forbidden = 0x100c0040u32 | if volume { 0 } else { 0x40010116 };
        for i in 0..(*acl).AceCount {
            let mut p = ptr::null_mut();
            GetAce(acl, i as u32, &mut p).map_err(|_| Identity)?;
            let h = &*p.cast::<ACE_HEADER>();
            if h.AceFlags & 8 != 0 || h.AceType == 1 {
                continue;
            }
            if h.AceType != 0 || h.AceSize < 16 {
                return Err(Identity);
            }
            let a = &*p.cast::<ACCESS_ALLOWED_ACE>();
            let name = sid(PSID(ptr::addr_of!(a.SidStart).cast_mut().cast()))?;
            if !trusted(&name) && a.Mask & forbidden != 0 {
                return Err(Identity);
            }
            owned |= name == "S-1-3-4";
        }
        if !owned {
            return Err(Identity);
        }
    }
    Ok(())
}
fn registration() -> Result<PathBuf> {
    let mut b = [0u16; 260];
    let mut size = size_of_val(&b) as u32;
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\OpenMe"),
            w!("InstallRoot"),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            None,
            Some(b.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .map_err(|_| Identity)?;
    }
    let n = b.iter().position(|&x| x == 0).ok_or(Identity)?;
    let s = String::from_utf16(&b[..n]).map_err(|_| Identity)?;
    if (n + 1) * 2 != size as usize
        || n > 170
        || !s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        || s.as_bytes().get(1..3) != Some(b":\\")
        || s[3..].split('\\').any(|p| {
            p.is_empty()
                || p.ends_with([' ', '.'])
                || p.contains(['/', ':', '%', '$', '"'])
                || p.chars().any(char::is_control)
        })
    {
        return Err(Identity);
    }
    Ok(s.into())
}
pub struct Installation {
    pub root: PathBuf,
    pub cache: PathBuf,
    _pins: Vec<File>,
}
impl Installation {
    pub fn open() -> Result<Self> {
        let root = registration()?;
        let binary = root.join("OpenMe.Update.exe");
        if !same(&std::env::current_exe().map_err(|_| Identity)?, &binary) {
            return Err(Identity);
        }
        let mut pins = Vec::new();
        for p in root.ancestors().collect::<Vec<_>>().into_iter().rev() {
            pins.push(local_files::pin_list(p).map_err(|_| Identity)?);
            protected(p, p.parent().is_none())?;
        }
        let runtime = root.join("Runtime");
        pins.push(local_files::pin_list(&runtime).map_err(|_| Identity)?);
        protected(&runtime, false)?;
        let owner = root.join("launch-owner.txt");
        for path in [
            &owner,
            &binary,
            &runtime.join("OpenMe.Core.exe"),
            &runtime.join("manifest.json"),
        ] {
            pins.push(local_files::pin_read(path).map_err(|_| Identity)?);
            protected(path, false)?;
        }
        let user = account(unsafe { GetCurrentProcess() })?;
        let build = env!("OPENME_PACKAGE_BUILD");
        if user.1 == 0 || cache::small(&owner)?.as_deref() != Some(&format!("{}\n{build}", user.0))
        {
            return Err(Identity);
        }
        let manifest: serde_json::Value =
            serde_json::from_str(&cache::small(&runtime.join("manifest.json"))?.ok_or(Identity)?)
                .map_err(|_| Identity)?;
        if manifest["build"] != build || manifest["frontend"] != 72 {
            return Err(Identity);
        }
        let mut cache = root.clone();
        for child in ["state", "maintenance", "updates"] {
            cache.push(child);
            pins.push(cache::directory(&cache)?);
            protected(&cache, false)?;
        }
        Ok(Self {
            root,
            cache,
            _pins: pins,
        })
    }
}
fn same(a: &Path, b: &Path) -> bool {
    let mut left = a.components();
    let mut right = b.components();
    loop {
        match (left.next(), right.next()) {
            (Some(a), Some(b)) if a.as_os_str().eq_ignore_ascii_case(b.as_os_str()) => (),
            (None, None) => return true,
            _ => return false,
        }
    }
}
pub struct Resident(Owned);
impl Resident {
    pub fn attach(pid: u32, expected: &Path) -> Result<Self> {
        unsafe {
            let h = Owned(
                OpenProcess(
                    PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    pid,
                )
                .map_err(|_| Identity)?,
            );
            let mut b = [0u16; 1024];
            let mut n = b.len() as u32;
            QueryFullProcessImageNameW(h.0, PROCESS_NAME_FORMAT(0), PWSTR(b.as_mut_ptr()), &mut n)
                .map_err(|_| Identity)?;
            if !same(
                Path::new(&String::from_utf16(&b[..n as usize]).map_err(|_| Identity)?),
                expected,
            ) || account(h.0)? != account(GetCurrentProcess())?
                || WaitForSingleObject(h.0, 0) != WAIT_TIMEOUT
            {
                return Err(Identity);
            }
            Ok(Self(h))
        }
    }
    pub fn wait(&self, ms: u32) -> Result<u32> {
        unsafe {
            match WaitForSingleObject(self.0 .0, ms) {
                WAIT_OBJECT_0 => {
                    let mut code = 0;
                    GetExitCodeProcess(self.0 .0, &mut code).map_err(|_| Exit)?;
                    Ok(code)
                }
                WAIT_TIMEOUT => Err(Timeout),
                _ => Err(Exit),
            }
        }
    }
}

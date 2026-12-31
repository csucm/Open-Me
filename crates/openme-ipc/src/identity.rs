use super::*;
use std::{
    fs::{File, OpenOptions},
    io::Read,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
};
use windows::Win32::{
    Security::{Authorization::*, Cryptography::*, *},
    System::RemoteDesktop::ProcessIdToSessionId,
};
pub const UI: &str = "openme-ui.exe";
#[cfg(feature = "candidate")]
pub const RUNTIME_FILES: [&str; 4] = [
    "OpenMe.UI.exe",
    "OpenMe.Core.exe",
    "pair.sha256",
    "manifest.json",
];

fn image_names(_path: &Path) -> [&'static str; 3] {
    #[cfg(feature = "candidate")]
    if _path.parent().and_then(Path::file_name) == Some("Runtime".as_ref()) {
        let [ui, core, pair, _] = RUNTIME_FILES;
        return [ui, core, pair];
    }
    [UI, CORE, "openme-pair.sha256"]
}
#[cfg(feature = "candidate")]
pub const CORE: &str = "RevoCore.exe";
#[cfg(not(feature = "candidate"))]
pub const CORE: &str = "openme-core-isolated.exe";
pub fn random() -> Result<u64> {
    let mut bytes = [0; 8];
    unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG).ok()? }
    Ok(u64::from_le_bytes(bytes).max(1))
}
pub fn created(h: HANDLE) -> Result<u64> {
    let (mut a, mut b, mut c, mut d) = Default::default();
    unsafe {
        GetProcessTimes(h, &mut a, &mut b, &mut c, &mut d)?;
    }
    Ok(((a.dwHighDateTime as u64) << 32) | a.dwLowDateTime as u64)
}
fn identity(h: HANDLE) -> Result<(String, u64, u32)> {
    unsafe {
        let mut raw = HANDLE::default();
        OpenProcessToken(h, TOKEN_QUERY, &mut raw)?;
        let token = Handle(raw);
        let mut session = 0;
        ProcessIdToSessionId(GetProcessId(h), &mut session)?;
        let mut count = 0;
        let mut user = [0u64; 128];
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(user.as_mut_ptr().cast()),
            size_of_val(&user) as u32,
            &mut count,
        )?;
        let mut text = PWSTR::null();
        ConvertSidToStringSidW((*(user.as_ptr() as *const TOKEN_USER)).User.Sid, &mut text)?;
        let sid = text.to_string();
        let _ = LocalFree(HLOCAL(text.0.cast()));
        let mut stats = TOKEN_STATISTICS::default();
        GetTokenInformation(
            token.0,
            TokenStatistics,
            Some((&mut stats as *mut TOKEN_STATISTICS).cast()),
            size_of_val(&stats) as u32,
            &mut count,
        )?;
        let id = stats.AuthenticationId;
        Ok((
            sid?,
            ((id.HighPart as u64) << 32) | id.LowPart as u64,
            session,
        ))
    }
}
pub struct Private(pub SECURITY_ATTRIBUTES);
impl Private {
    pub fn new() -> Result<Self> {
        unsafe {
            let sid = identity(GetCurrentProcess())?.0;
            let mut sd = PSECURITY_DESCRIPTOR::default();
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &HSTRING::from(format!("D:P(A;;GA;;;{sid})")),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )?;
            Ok(Self(SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: FALSE,
            }))
        }
    }
}
impl Drop for Private {
    fn drop(&mut self) {
        unsafe {
            let _ = LocalFree(HLOCAL(self.0.lpSecurityDescriptor));
        }
    }
}

#[cfg(feature = "candidate")]
pub fn interactive_sid() -> Result<String> {
    let (sid, _, session) = unsafe { identity(GetCurrentProcess())? };
    if session == 0 {
        return Err("interactive account required".into());
    }
    Ok(sid)
}
fn checked_file(path: &Path) -> Result<PathBuf> {
    use std::os::windows::fs::MetadataExt;
    let actual = path.canonicalize()?;
    #[cfg(feature = "candidate")]
    let installed = {
        let base = super::installation().ok();
        let ordinary = actual
            .to_str()
            .and_then(|s| s.strip_prefix(r"\\?\"))
            .map(Path::new);
        ordinary
            .and_then(Path::parent)
            .is_some_and(|d| base.is_some_and(|root| d == root.join("Runtime")))
    };
    #[cfg(not(feature = "candidate"))]
    let installed = false;
    if !actual.is_file() || (!installed && !actual.starts_with(openme_protocol::isolation::root()?))
    {
        return Err("image outside isolated root".into());
    }
    for entry in path.ancestors() {
        if entry.as_os_str().is_empty() || entry.symlink_metadata()?.file_attributes() & 0x400 != 0
        {
            return Err("reparse component".into());
        }
    }
    Ok(actual)
}
pub struct Image {
    pub path: PathBuf,
    pub hash: String,
    _pin: File,
}
impl Image {
    pub fn sibling(name: &str) -> Result<Self> {
        if !matches!(name, UI | CORE) {
            return Err("unexpected image".into());
        }
        let here = checked_file(&std::env::current_exe()?)?;
        let [ui, core, _] = image_names(&here);
        let expected = here.with_file_name(if name == UI { ui } else { core });
        let path = checked_file(&expected)?;
        if path != expected {
            return Err("image alias".into());
        }
        let mut pin = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&path)?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe {
            GetFileInformationByHandle(HANDLE(pin.as_raw_handle()), &mut info)?;
        }
        if info.dwFileAttributes & 0x400 != 0
            || info.nNumberOfLinks != 1
            || !(1..=64 << 20).contains(&pin.metadata()?.len())
        {
            return Err("invalid paired file".into());
        }
        let mut bytes = Vec::new();
        pin.read_to_end(&mut bytes)?;
        let mut digest = [0u8; 32];
        unsafe {
            BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, &bytes, &mut digest).ok()?;
        }
        let hash = digest
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<String>();
        Ok(Self {
            path,
            hash,
            _pin: pin,
        })
    }
    pub fn verify_manifest(&self, ui: &Image) -> Result<()> {
        let [panel, resident, pair] = image_names(&self.path);
        if self.path.file_name() != Some(resident.as_ref())
            || ui.path != self.path.with_file_name(panel)
        {
            return Err("invalid pair roles".into());
        }
        let manifest = checked_file(&self.path.with_file_name(pair))?;
        let mut bytes = Vec::new();
        File::open(manifest)?.take(513).read_to_end(&mut bytes)?;
        if !matches_pair(&bytes, &ui.hash, &self.hash, panel, resident) {
            return Err("build pair mismatch".into());
        }
        Ok(())
    }
    pub fn authenticate(&self, pid: u32, expected: Option<(u32, u64)>) -> Result<u64> {
        authenticate_process(pid, expected, |actual| {
            Ok(checked_file(actual)? == self.path)
        })
    }
}

/// Only the protected, installed task entry can vouch for a logon. Its
/// location is not a valid Runtime image and must stay out of checked_file.
#[cfg(feature = "candidate")]
pub fn authenticate_launcher(pid: u32) -> Result<()> {
    let launcher = super::installation()?.join("OpenMe.exe");
    let _pin = super::local::pin_read(&launcher)?;
    authenticate_process(pid, None, |actual| Ok(actual == launcher))?;
    Ok(())
}

fn authenticate_process(
    pid: u32,
    expected: Option<(u32, u64)>,
    matches: impl FnOnce(&Path) -> Result<bool>,
) -> Result<u64> {
    unsafe {
        let proc = Handle(OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            false,
            pid,
        )?);
        let birth = created(proc.0)?;
        if expected.is_some_and(|id| id != (pid, birth)) {
            return Err("PID or creation time mismatch".into());
        }
        if identity(GetCurrentProcess())? != identity(proc.0)? {
            return Err("SID/logon/session mismatch".into());
        }
        let mut path = [0u16; 32768];
        let mut count = path.len() as u32;
        QueryFullProcessImageNameW(
            proc.0,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut count,
        )?;
        let actual = PathBuf::from(String::from_utf16(&path[..count as usize])?);
        if !matches(&actual)? || WaitForSingleObject(proc.0, 0) != WAIT_TIMEOUT {
            return Err("image path or process lifetime mismatch".into());
        }
        Ok(birth)
    }
}

fn matches_pair(bytes: &[u8], ui: &str, core: &str, panel: &str, resident: &str) -> bool {
    // Both hashes are computed from pinned images, not taken from the manifest.
    bytes == format!("{ui}  {panel}\r\n{core}  {resident}\r\n").as_bytes()
}

#[test]
fn canonical_pair_only() {
    let (u, c) = ("A".repeat(64), "B".repeat(64));
    let ui = format!("{u}  {UI}\r\n");
    let core = format!("{c}  {CORE}\r\n");
    let good = format!("{ui}{core}");
    assert!(matches_pair(good.as_bytes(), &u, &c, UI, CORE));
    #[cfg(feature = "candidate")]
    {
        let [a, b, p] = image_names(Path::new(r"D:\App\Runtime\OpenMe.Core.exe"));
        assert_eq!(
            [a, b, p],
            ["OpenMe.UI.exe", "OpenMe.Core.exe", "pair.sha256"]
        );
        assert!(!matches_pair(good.as_bytes(), &u, &c, a, b));
        assert!(matches_pair(
            format!("{u}  {a}\r\n{c}  {b}\r\n").as_bytes(),
            &u,
            &c,
            a,
            b
        ));
    }
    for bad in [
        ui.clone(),
        core.clone(),
        format!("{ui}{ui}"),
        format!("{core}{ui}"),
        format!("{good}{core}"),
        format!("{good}\0"),
        good.replace(&u, &c),
        good.replace(&c, &u),
        good.replace(UI, "../openme-ui.exe"),
        good.replace("  ", " "),
    ] {
        assert!(!matches_pair(bad.as_bytes(), &u, &c, UI, CORE));
    }
}

pub fn profile_digest(bytes: &[u8]) -> Result<[u8; 32]> {
    let mut digest = [0; 32];
    unsafe {
        BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut digest).ok()?;
    }
    Ok(digest)
}

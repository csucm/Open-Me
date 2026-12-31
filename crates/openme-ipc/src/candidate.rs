//! One random, private pipe per child. The separate stop endpoint uses the verified build ID.
use super::Result;
use std::path::{Path, PathBuf};
/// Only the machine registration written by the elevated installer is authoritative.
pub fn installation() -> Result<PathBuf> {
    use windows::{core::w, Win32::System::Registry::*};
    let mut buf = [0u16; 260];
    let mut size = size_of_val(&buf) as u32;
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\OpenMe"),
            w!("InstallRoot"),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()?
    };
    let n = buf
        .iter()
        .position(|&v| v == 0)
        .ok_or("invalid registration")?;
    if (n + 1) * 2 != size as usize {
        return Err("invalid registration length".into());
    }
    registered(&String::from_utf16(&buf[..n])?)
}
fn registered(s: &str) -> Result<PathBuf> {
    if s.len() < 4
        || !s.as_bytes()[0].is_ascii_alphabetic()
        || s.as_bytes().get(1..3) != Some(b":\\")
        || s[3..].split('\\').any(|p| {
            p.is_empty()
                || p.ends_with([' ', '.'])
                || p.contains(['/', ':', '%', '$', '"'])
                || p.chars().any(char::is_control)
        })
    {
        return Err("invalid installation root".into());
    }
    Ok(PathBuf::from(s))
}
#[test]
fn q45_local_registration() {
    for s in [
        r"D:\OpenMe",
        r"E:\应用 程序\OpenMe",
        r"C:\Program Files\OpenMe",
    ] {
        assert_eq!(registered(s).unwrap(), Path::new(s))
    }
    for s in [
        r"D:\",
        r"\\share\OpenMe",
        r"C:\Apps\..\Other",
        r"E:\link:stream",
        r".\OpenMe",
        r"C:\%temp%",
        r"X:\foo.",
    ] {
        assert!(registered(s).is_err())
    }
}
pub struct Namespace {
    tag: String,
    pipe: String,
    root: PathBuf,
}
impl Namespace {
    /// A per-launch endpoint, disjoint from panel and stop pipes even if a
    /// caller supplies an existing build ID in the environment.
    pub fn login(tag: &str) -> Result<Self> {
        let mut ns = Self::paired(tag)?;
        ns.pipe = format!(r"\\.\pipe\OpenMe.Logon.{tag}");
        Ok(ns)
    }
    pub fn paired(tag: &str) -> Result<Self> {
        if tag.len() != 32
            || !tag
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err("invalid nonce".into());
        }
        let root = std::env::current_exe()?
            .parent()
            .ok_or("missing directory")?
            .to_owned();
        let local = root
            .to_str()
            .and_then(|s| s.strip_prefix(r"\\?\"))
            .map(Path::new)
            .unwrap_or(&root);
        if root.file_name() != Some("candidate".as_ref())
            && local != installation()?.join("Runtime")
        {
            return Err("invalid endpoint directory".into());
        }
        Ok(Self {
            pipe: format!(r"\\.\pipe\OpenMe.Candidate.{tag}"),
            tag: tag.to_owned(),
            root,
        })
    }
    pub fn tag(&self) -> &str {
        &self.tag
    }
    pub fn names(&self) -> (&str, &str, &Path) {
        ("", &self.pipe, &self.root)
    }
    pub fn allows(&self, m: &str, p: &str, d: &Path) -> bool {
        m.is_empty() && p == self.pipe && d == self.root
    }
}

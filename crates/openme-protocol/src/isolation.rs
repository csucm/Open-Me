//! Fail closed. This module never opens a named object or a production directory.
use std::{
    fs, io,
    path::{Path, PathBuf},
};
pub const PRODUCTION: [&str; 4] = [
    r"Local\OpenRevo.Native.InstalledPreview",
    r"Global\OpenRevo.RevoCore.HardwareOwner",
    "OpenRevo.Resident.Panel.",
    "OpenRevo.Plugin.",
];
const BASE: &str = r"D:\OpenMe\build-out";

#[cfg(windows)]
pub(crate) fn ordinary(attributes: u32) -> bool {
    attributes & 0x410 == 0x10
}
pub fn reserved(tag: &str) -> bool {
    let tag = tag.to_ascii_lowercase();
    [
        "p3-core-",
        "p3-ui-r1",
        "p3-ui-r2",
        "p3-ui-r3",
        "p3-ui-r4",
        "p3-ui-r5",
        "p3-ui-r6",
        "p3-ui-r7",
        "p3-ui-r8",
        "p3-ui-r9",
        "p3-ui-r10",
        "p3-ui-r11",
        "p2-",
    ]
    .iter()
    .any(|prefix| tag.starts_with(prefix))
}

pub fn root() -> io::Result<PathBuf> {
    let base = PathBuf::from(BASE);
    for path in base.ancestors() {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_dir() || meta.is_symlink() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if !ordinary(meta.file_attributes()) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
    }
    let actual = base.canonicalize()?;
    if actual != Path::new(r"\\?\D:\OpenMe\build-out") {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(actual)
}
#[derive(Debug)]
pub struct Namespace {
    tag: String,
    mutex: String,
    pipe: String,
    dir: PathBuf,
}
impl Namespace {
    pub fn new(tag: &str) -> io::Result<Self> {
        if reserved(tag) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Self::create(tag, true)
    }
    // Only the fixed fixture names may travel from host to its paired child.
    pub fn paired(tag: &str) -> io::Result<Self> {
        use crate::{
            LayoutExample::*, ALL_HOT_TAG, BATTERY_TAG, DISCONNECT_TAG, HOT_TAG, LATE_TAG,
            RESOURCES_TAG, SHARED_TAG, SLEEP_TAG,
        };
        if [
            Default.tag(),
            Compact.tag(),
            Empty.tag(),
            Invalid.tag(),
            BATTERY_TAG,
            SHARED_TAG,
            RESOURCES_TAG,
            LATE_TAG,
            DISCONNECT_TAG,
            SLEEP_TAG,
            HOT_TAG,
            ALL_HOT_TAG,
        ]
        .contains(&tag)
        {
            Self::create(tag, true)
        } else {
            Self::new(tag)
        }
    }
    pub fn memory(tag: &str) -> io::Result<Self> {
        Self::create(tag, false)
    }
    fn normalize(tag: &str) -> io::Result<String> {
        let tag = tag.to_ascii_lowercase();
        if !(1..=48).contains(&tag.len())
            || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || matches!(tag.as_str(), "con" | "prn" | "aux" | "nul")
            || (tag.len() == 4
                && (tag.starts_with("com") || tag.starts_with("lpt"))
                && tag.as_bytes()[3].is_ascii_digit())
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(tag)
    }
    fn create(tag: &str, isolated: bool) -> io::Result<Self> {
        let tag = Self::normalize(tag)?;
        Ok(Self {
            mutex: format!(r"Local\OpenMe.Isolated.{tag}"),
            pipe: format!(r"\\.\pipe\OpenMe.Isolated.{tag}"),
            dir: if isolated {
                run_path(&tag, true)?
            } else {
                root()?
            },
            tag,
        })
    }
    pub fn names(&self) -> (&str, &str, &Path) {
        (&self.mutex, &self.pipe, &self.dir)
    }
    pub fn tag(&self) -> &str {
        &self.tag
    }
    pub fn control(&self) -> String {
        format!("{}.Activate", self.pipe)
    }
    pub fn allows(&self, mutex: &str, pipe: &str, data: &Path) -> bool {
        self.matches_names(mutex, pipe, data)
            && root().is_ok_and(|r| {
                r == self.dir || run_path(&self.tag, false).is_ok_and(|d| d == self.dir)
            })
    }
    fn matches_names(&self, mutex: &str, pipe: &str, data: &Path) -> bool {
        !PRODUCTION
            .iter()
            .any(|s| mutex.contains(s) || pipe.contains(s))
            && mutex == self.mutex
            && pipe == self.pipe
            && data.as_os_str() == self.dir.as_os_str()
    }
}
#[cfg(test)]
#[test]
fn n10_production_alias_reparse() {
    let n = Namespace {
        tag: "fixture".into(),
        mutex: "Local\\OpenMe.Isolated.fixture".into(),
        pipe: r"\\.\pipe\OpenMe.Isolated.fixture".into(),
        dir: PathBuf::from(r"D:\OpenMe\build-out\runs\fixture"),
    };
    let (m, p, d) = n.names();
    assert!(n.matches_names(m, p, d));
    for prod in PRODUCTION {
        assert!(!n.matches_names(prod, p, d));
        assert!(!n.matches_names(m, prod, d));
    }
    assert!(!n.matches_names(m, p, Path::new(r"D:\OpenMe\build-out\runs\.\fixture")));
    assert!(!n.matches_names(
        m,
        p,
        Path::new(r"D:\OpenMe\build-out\runs\fixture\..\fixture")
    ));
    assert!(!n.matches_names(m, p, Path::new(r"D:\OpenRevo\fixture")));
    #[cfg(windows)]
    assert!(!ordinary(0x410) && !ordinary(0x80) && ordinary(0x10));
}
#[test]
fn sampling_default_family_is_internal_only() {
    assert_eq!(crate::LayoutExample::Default.tag(), "p3-ui-r11");
    for i in 1..=11 {
        for suffix in ["", "-empty", "custom"] {
            let tag = format!("P3-UI-R{i}{suffix}");
            assert!(reserved(&tag) && Namespace::new(&tag).is_err());
        }
    }
}
#[test]
fn namespace_limits_and_reserved_families() {
    for tag in [
        "",
        ".",
        "..",
        "a/b",
        "a\\b",
        "a:",
        "x ",
        "x\0",
        "COn",
        "lPt1",
        "COM0",
        "Nul",
        "目录",
        &"a".repeat(49),
    ] {
        assert!(Namespace::normalize(tag).is_err());
    }
    assert_eq!(
        Namespace::normalize(&"A".repeat(48)).unwrap(),
        "a".repeat(48)
    );
    for tag in [
        "P2-Hardening-a",
        "P2-UIA",
        "P3-Core-R1",
        "P3-Core-R1-battery",
        "P3-CORE-R2",
        crate::LayoutExample::Default.tag(),
        crate::LayoutExample::Compact.tag(),
        "P2-Uia-late",
        "P2-Power",
        "P2-PoWeR-r3",
        crate::SHARED_TAG,
        crate::BATTERY_TAG,
        crate::RESOURCES_TAG,
        crate::SLEEP_TAG,
        crate::HOT_TAG,
        crate::ALL_HOT_TAG,
        crate::DISCONNECT_TAG,
        crate::LATE_TAG,
    ] {
        assert!(reserved(tag));
    }
    for tag in [
        "p3-core-r2",
        "P3-Core-R2-private",
        "p3-ui-r1",
        "p3-ui-r1-compact",
        "p3-ui-r2",
        "p3-ui-r2-battery",
        "p3-ui-r3",
        "p3-ui-r3-extra",
        "p3-ui-r4",
        "p3-ui-r4-extra",
        "p3-ui-r40",
        "p3-ui-r5",
        "p3-ui-r5-extra",
        "p3-ui-r50",
        "p3-core-new",
        "p2-test",
    ] {
        assert!(reserved(tag) && Namespace::new(tag).is_err());
    }
    assert!(!reserved("my-fixture"));
}
fn run_path(tag: &str, create: bool) -> io::Result<PathBuf> {
    let mut p = root()?;
    for part in ["runs", tag] {
        p.push(part);
        if create {
            if let Err(e) = fs::create_dir(&p) {
                if e.kind() != io::ErrorKind::AlreadyExists {
                    return Err(e);
                }
            }
        }
        let meta = fs::symlink_metadata(&p)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if !ordinary(meta.file_attributes()) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
        if !meta.is_dir() || meta.is_symlink() || p.canonicalize()? != p {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(p)
}

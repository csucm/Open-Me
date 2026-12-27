//! Inspect a build snapshot under the isolated build root. A self-consistent
//! manifest is not a signing authority and never grants runtime admission.
use serde::Deserialize;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    },
};
const MIB: u64 = 1 << 20;
const ROLES: [(&str, &str, u64); 3] = [
    ("rust-ui", "openme-ui.exe", 64 * MIB),
    ("isolated-core", "openme-core-isolated.exe", 64 * MIB),
    ("pair", "openme-pair.sha256", 512),
];
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inventory {
    schema: u8,
    frontend: u16,
    build: String,
    files: [Item; 3],
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    role: String,
    path: String,
    bytes: u64,
    sha256: String,
}
#[derive(Debug, serde::Serialize)]
pub struct Report {
    pub static_verified: bool,
    pub runtime_verified: bool,
}
fn require(ok: bool) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}
fn ordinary(attributes: u32, links: u32, dir: bool) -> bool {
    attributes & 0x400 == 0 && (attributes & 0x10 != 0) == dir && (dir || links == 1)
}
pub(super) fn pin(path: &Path, dir: bool) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(
            FILE_FLAG_OPEN_REPARSE_POINT.0 | if dir { FILE_FLAG_BACKUP_SEMANTICS.0 } else { 0 },
        )
        .open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe {
        GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info)?;
    }
    let meta = file.metadata()?;
    require(
        ordinary(info.dwFileAttributes, info.nNumberOfLinks, dir)
            && if dir { meta.is_dir() } else { meta.is_file() },
    )?;
    Ok(file)
}
fn bounded(file: &File, max: u64) -> io::Result<Vec<u8>> {
    let len = file.metadata()?.len();
    require((1..=max).contains(&len))?;
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(max + 1).read_to_end(&mut bytes)?;
    require(bytes.len() as u64 == len)?;
    Ok(bytes)
}
fn parse(bytes: &[u8], id: &str) -> io::Result<Inventory> {
    require(bytes.len() <= 4 * 1024 * 1024)?;
    let inv: Inventory = serde_json::from_slice(bytes)?;
    require(
        inv.schema == 1 && inv.build == id && inv.frontend == openme_protocol::FRONTEND_CONTRACT,
    )?;
    // Exact ordered names are stronger than path normalization: no subtrees,
    // aliases, mutable roots, reserved devices or case-folded duplicates.
    for (item, (role, name, max)) in inv.files.iter().zip(ROLES) {
        require(
            item.role == role
                && item.path == name
                && (1..=max).contains(&item.bytes)
                && item.sha256.len() == 64
                && item
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_lowercase()),
        )?;
    }
    Ok(inv)
}
fn exact_set(dir: &Path) -> io::Result<()> {
    let mut seen = 0;
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        require(ROLES.iter().any(|(_, n, _)| name == *n))?;
        seen += 1;
    }
    require(seen == 3)
}
pub fn inspect(id: &str) -> io::Result<Report> {
    require(
        id.len() == 32
            && id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
    )?;
    let root = openme_protocol::isolation::root()?.join(id);
    inspect_at(&root, id)
}
pub(super) fn inspect_at(root: &Path, id: &str) -> io::Result<Report> {
    let _build = pin(root, true)?;
    let dir = root.join("pair");
    let _dir = pin(&dir, true)?;
    let manifest = pin(&root.join("single-ui.json"), false)?;
    let inv = parse(&bounded(&manifest, 4 * MIB)?, id)?;
    exact_set(&dir)?;
    let mut pins = Vec::new();
    for (item, (_, name, max)) in inv.files.iter().zip(ROLES) {
        let f = pin(&dir.join(name), false)?;
        require(f.metadata()?.len() == item.bytes)?;
        let bytes = bounded(&f, max)?;
        require(super::hash(&bytes).map_err(io::Error::other)? == item.sha256)?;
        if name == "openme-pair.sha256" {
            let expected = format!(
                "{}  openme-ui.exe\r\n{}  openme-core-isolated.exe\r\n",
                inv.files[0].sha256, inv.files[1].sha256
            );
            require(bytes == expected.as_bytes())?;
        }
        pins.push(f);
    }
    exact_set(&dir)?;
    Ok(Report {
        static_verified: true,
        runtime_verified: false,
    })
}
#[cfg(test)]
mod tests;

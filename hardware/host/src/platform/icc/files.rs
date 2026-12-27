//! All state and staging I/O stays below the pinned candidate root.
use super::*;
use local_files::{dispose, open, optional, pin, pin_read, rename};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::Path,
};
const STATE: &str = "icc-state.json";
const TEMP: &str = "icc-state.pending";
const WRITE: u32 = 0x40000000;
const DELETE: u32 = 0x10000;
const READ: u32 = 0x80000000;
fn pins(dir: &Path) -> Res<Vec<File>> {
    let chain: Vec<_> = dir.ancestors().collect();
    chain
        .into_iter()
        .rev()
        .map(|d| pin(d).map_err(|_| IccReason::Storage))
        .collect()
}
fn read(file: File, limit: usize) -> Res<Vec<u8>> {
    let mut b = vec![];
    file.take(limit as u64 + 1)
        .read_to_end(&mut b)
        .map_err(|_| IccReason::Storage)?;
    if b.len() > limit {
        return Err(IccReason::Invalid);
    }
    Ok(b)
}
pub(super) fn profile(path: &Path) -> Res<Vec<u8>> {
    let _pins = pins(path.parent().ok_or(IccReason::Storage)?)?;
    let data = read(pin_read(path).map_err(|_| IccReason::Storage)?, ICC_LIMIT)?;
    validate_icc(&data).map_err(|_| IccReason::Invalid)?;
    Ok(data)
}
pub(super) struct Disk {
    dir: PathBuf,
    _pins: Vec<File>,
    saved: Option<Vec<u8>>,
}
impl Disk {
    pub fn load(root: &Path) -> Res<(Self, Option<State>)> {
        let mut chain = pins(root)?;
        let dir = root.join("icc");
        if let Err(e) = fs::create_dir(&dir) {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(IccReason::Storage);
            }
        }
        chain.push(pin(&dir).map_err(|_| IccReason::Storage)?);
        let mut disk = Self {
            dir,
            _pins: chain,
            saved: None,
        };
        disk.saved = disk.current()?;
        let state = disk
            .saved
            .as_ref()
            .map(|b| serde_json::from_slice(b))
            .transpose()
            .map_err(|_| IccReason::Storage)?;
        Ok((disk, state))
    }
    fn current(&self) -> Res<Option<Vec<u8>>> {
        if optional(&self.dir.join(TEMP), READ)
            .map_err(|_| IccReason::Storage)?
            .is_some()
        {
            return Err(IccReason::Storage);
        }
        optional(&self.dir.join(STATE), READ)
            .map_err(|_| IccReason::Storage)?
            .map(|f| read(f, 128 * 1024))
            .transpose()
    }
    pub fn save(&mut self, state: &State) -> Res<()> {
        if self.current()? != self.saved {
            return Err(IccReason::Conflict);
        }
        let data = serde_json::to_vec(state).map_err(|_| IccReason::Storage)?;
        if data.len() > 128 * 1024 {
            return Err(IccReason::Storage);
        }
        let mut f =
            open(&self.dir.join(TEMP), WRITE | DELETE, true).map_err(|_| IccReason::Storage)?;
        if f.write_all(&data)
            .and_then(|_| f.sync_all())
            .and_then(|_| rename(&f, &self.dir.join(STATE), self.saved.is_some()))
            .is_err()
        {
            let _ = dispose(&f);
            return Err(IccReason::Storage);
        }
        drop(f);
        self.saved = Some(data);
        if self.current()? != self.saved {
            return Err(IccReason::Storage);
        }
        Ok(())
    }
    pub fn stage(
        &self,
        name: &str,
        data: &[u8],
        install: impl FnOnce(&Path) -> Res<()>,
    ) -> Res<()> {
        if !owned(name, data) {
            return Err(IccReason::Invalid);
        }
        let path = self.dir.join(name);
        let mut f = open(&path, WRITE | DELETE, true).map_err(|_| IccReason::Storage)?;
        if f.write_all(data).and_then(|_| f.sync_all()).is_err() {
            let _ = dispose(&f);
            return Err(IccReason::Storage);
        }
        drop(f);
        let guard = pin_read(&path).map_err(|_| IccReason::Storage)?;
        if read(
            guard.try_clone().map_err(|_| IccReason::Storage)?,
            ICC_LIMIT,
        )? != data
        {
            return Err(IccReason::Conflict);
        }
        let result = install(&path);
        drop(guard);
        if let Ok(f) = open(&path, DELETE | READ, false) {
            if f.try_clone()
                .ok()
                .and_then(|f| read(f, ICC_LIMIT).ok())
                .as_deref()
                == Some(data)
            {
                let _ = dispose(&f);
            }
        }
        result
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Asset {
    name: String,
    bytes: usize,
    sha256: String,
    spdx: (),
    local_only: bool,
    redistribution: String,
}
pub(super) const PRESETS: [(&str, usize, &str, IccLabel); 3] = [
    (
        "AdobeRGB.icm",
        35776,
        "60a98e4d1ab15e061cf9e4e4010dcd08e49f0fc1febda9055755f9ad78648c77",
        IccLabel::AdobeRgb,
    ),
    (
        "DCIP3.icm",
        35768,
        "8c083a0ea6fa7a6265f91a7c19e6f914fc35588c409c2e08f2ff6014149401da",
        IccLabel::DciP3,
    ),
    (
        "sRGB.icm",
        35768,
        "d0c74a129948f9b9ad4e3bdc28b2e6a38244cdc3d46d86cfb37972b274111845",
        IccLabel::Srgb,
    ),
];
fn assets(root: &Path) -> PathBuf {
    root.with_file_name("icc-assets")
}
pub(super) fn inventory(root: &Path) -> Res<Vec<[u8; 32]>> {
    let dir = assets(root);
    let _pins = pins(&dir)?;
    let f = pin_read(&dir.join("icc-assets.json")).map_err(|_| IccReason::Storage)?;
    let rows: [Asset; 3] =
        serde_json::from_slice(&read(f, 4096)?).map_err(|_| IccReason::Invalid)?;
    let mut hashes = vec![];
    for (r, (name, size, hex, _)) in rows.into_iter().zip(PRESETS) {
        let () = r.spdx;
        if r.name != name
            || r.bytes != size
            || r.sha256 != hex
            || !r.local_only
            || r.redistribution != "prohibited"
        {
            return Err(IccReason::Invalid);
        }
        let f = pin_read(&dir.join(name)).map_err(|_| IccReason::Storage)?;
        if f.metadata().map_err(|_| IccReason::Storage)?.len() != size as u64 {
            return Err(IccReason::Invalid);
        }
        let mut hash = [0; 32];
        for (i, b) in hash.iter_mut().enumerate() {
            *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|_| IccReason::Invalid)?;
        }
        hashes.push(hash);
    }
    Ok(hashes)
}
pub(super) fn preset(root: &Path, i: usize) -> Res<Vec<u8>> {
    let hashes = inventory(root)?;
    let (name, size, ..) = PRESETS[i];
    let bytes = profile(&assets(root).join(name))?;
    if bytes.len() != size || digest(&bytes) != hashes[i] {
        return Err(IccReason::Invalid);
    }
    Ok(bytes)
}

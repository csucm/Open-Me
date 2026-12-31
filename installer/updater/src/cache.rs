use crate::{
    catalog::Release,
    http::{self, Transport},
    wire::Failure::*,
    Result,
};
use local_files::{dispose, open, optional, pin_list, pin_read, rename};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
const ACCESS: u32 = 0xc0010000; // GENERIC_READ | GENERIC_WRITE | DELETE
pub const STAMP: &str = "checked-github-open-me-v1";
pub const PREFS: &str = "update-prefs.json";
pub const STAGE: &str = "update-stage.json";
pub fn directory(p: &Path) -> Result<File> {
    if let Err(e) = std::fs::create_dir(p) {
        if e.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(Storage);
        }
    }
    pin_list(p).map_err(|_| Storage)
}
pub fn small(path: &Path) -> Result<Option<String>> {
    let f = match pin_read(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        _ => return Err(Storage),
    };
    let mut s = String::new();
    f.take(8193).read_to_string(&mut s).map_err(|_| Storage)?;
    if s.len() > 8192 {
        return Err(Storage);
    }
    Ok(Some(s))
}
pub fn atomic(path: &Path, s: &str) -> Result<()> {
    small(path)?;
    let tmp = path.with_extension(format!("{}.tmp", crate::nonce()?));
    let mut f = open(&tmp, ACCESS, true).map_err(|_| Storage)?;
    if f.write_all(s.as_bytes())
        .and_then(|_| f.sync_all())
        .and_then(|_| rename(&f, path, true))
        .is_err()
    {
        let _ = dispose(&f);
        return Err(Storage);
    }
    Ok(())
}
pub fn due(last: SystemTime, now: SystemTime) -> bool {
    now.duration_since(last)
        .map_or(true, |age| age >= Duration::from_secs(86400))
}
pub fn recent(root: &Path) -> Result<bool> {
    let p = root.join(STAMP);
    if small(&p)?.is_none() {
        return Ok(false);
    }
    let last = pin_read(&p)
        .and_then(|f| f.metadata()?.modified())
        .map_err(|_| Storage)?;
    Ok(!due(last, SystemTime::now()))
}
fn exclusive(p: &Path) -> Result<File> {
    match optional(p, ACCESS).map_err(|_| Storage)? {
        Some(f) => Ok(f),
        None => open(p, ACCESS, true).map_err(|_| Storage),
    }
}
pub struct Cache {
    pub image: PathBuf,
    partial: PathBuf,
    _lease: File,
    _dir: File,
}
impl Cache {
    pub fn acquire(root: &Path, r: &Release) -> Result<Self> {
        let k = format!("{}|{}|{}", r.url(false), r.size, r.hash);
        let dir = root.join(&format!("{:x}", Sha256::digest(k.as_bytes()))[..32]);
        let pin = directory(&dir)?;
        let lease = exclusive(&dir.join("download.lock"))?;
        Ok(Self {
            image: dir.join("Open-Me-Setup-x64.exe"),
            partial: dir.join("installer.partial"),
            _lease: lease,
            _dir: pin,
        })
    }
    pub fn verified(&self, r: &Release) -> Result<File> {
        let mut f = pin_read(&self.image).map_err(|_| Storage)?;
        verify(&mut f, r)?;
        Ok(f)
    }
    pub fn download(
        &self,
        t: &impl Transport,
        r: &Release,
        live: &impl Fn() -> Result<()>,
        mut progress: impl FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        live()?;
        if let Some(mut f) = optional(&self.image, ACCESS).map_err(|_| Storage)? {
            if verify(&mut f, r).is_ok() {
                return live();
            }
            dispose(&f).map_err(|_| Storage)?;
        }
        let mut f = exclusive(&self.partial)?;
        let outcome = (|| {
            let mut err = Network;
            for mirror in [true, false, false, false] {
                live()?;
                let mut offset = f.metadata().map_err(|_| Storage)?.len();
                if offset > r.size {
                    f.set_len(0).map_err(|_| Storage)?;
                    offset = 0;
                }
                let step = if offset == r.size {
                    Ok(())
                } else {
                    // A rejected hop or response has no authority to invalidate a saved prefix.
                    let res = match http::asset(t, r, mirror, offset, live) {
                        Ok(res) => res,
                        Err(e @ (Integrity | Network)) => {
                            err = e;
                            continue;
                        }
                        Err(e) => return Err(e),
                    };
                    let start = match res.code {
                        206 if res.range.as_deref()
                            == Some(&format!("bytes {offset}-{}/{}", r.size - 1, r.size)) =>
                        {
                            offset
                        }
                        206 => {
                            f.set_len(0).map_err(|_| Storage)?;
                            err = Integrity;
                            continue;
                        }
                        200 if res.range.is_none() => 0,
                        _ => {
                            err = Integrity;
                            continue;
                        }
                    };
                    if res.length.is_some_and(|n| n != r.size - start) {
                        err = Integrity;
                        continue;
                    }
                    match transfer(&mut f, res, r.size, start, live, &mut progress) {
                        Ok(Transfer::RejectedBeforeWrite) => {
                            err = Integrity;
                            continue;
                        }
                        Ok(Transfer::Complete) => Ok(()),
                        Err(e) => Err(e),
                    }
                };
                match step.and_then(|_| verify(&mut f, r)) {
                    Ok(()) => {
                        live()?;
                        f.sync_all()
                            .and_then(|_| rename(&f, &self.image, false))
                            .map_err(|_| Storage)?;
                        return Ok(());
                    }
                    Err(e @ Network) => {
                        err = e;
                    }
                    Err(e @ Integrity) => {
                        f.set_len(0).map_err(|_| Storage)?;
                        err = e;
                        if !mirror && offset == 0 {
                            break;
                        }
                    }
                    Err(e) => return Err(e),
                }
            }
            Err(err)
        })();
        let untouched_prefix =
            outcome == Err(Integrity) && f.metadata().map_err(|_| Storage)?.len() > 0;
        if !untouched_prefix && !matches!(outcome, Ok(()) | Err(Network | Timeout)) {
            dispose(&f).map_err(|_| Storage)?
        }
        outcome
    }
}
fn verify(f: &mut File, r: &Release) -> Result<()> {
    if f.metadata().map_err(|_| Storage)?.len() != r.size {
        return Err(Integrity);
    }
    f.rewind().map_err(|_| Storage)?;
    let mut sha = Sha256::new();
    let n = std::io::copy(f, &mut sha).map_err(|_| Storage)?;
    if n != r.size || format!("{:X}", sha.finalize()) != r.hash {
        return Err(Integrity);
    }
    Ok(())
}
enum Transfer {
    Complete,
    RejectedBeforeWrite,
}
fn transfer(
    f: &mut File,
    mut res: http::Response,
    size: u64,
    mut offset: u64,
    live: &impl Fn() -> Result<()>,
    progress: &mut impl FnMut(u64) -> Result<()>,
) -> Result<Transfer> {
    // A 200 restart must not erase the prefix if the response body never arrives.
    let mut started = false;
    let mut buf = [0; 65536];
    loop {
        live()?;
        let n = res.body.read(&mut buf).map_err(|_| Network)?;
        if n == 0 {
            break;
        }
        if offset + n as u64 > size {
            if !started {
                return Ok(Transfer::RejectedBeforeWrite);
            }
            return Err(Integrity);
        }
        if !started {
            f.set_len(offset)
                .and_then(|_| f.seek(SeekFrom::Start(offset)))
                .map_err(|_| Storage)?;
            started = true;
        }
        offset += n as u64;
        f.write_all(&buf[..n]).map_err(|_| Storage)?;
        progress(offset)?;
    }
    if offset != size {
        return Err(Network);
    }
    Ok(Transfer::Complete)
}

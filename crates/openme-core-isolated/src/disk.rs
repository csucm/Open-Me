//! All names are constants under the authenticated, pinned isolated run directory.
//! No caller-provided path (including a legacy profile file_name) is opened.
use openme_protocol::isolation::{self, Namespace};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use windows::Win32::{
    Foundation::{GENERIC_READ, GENERIC_WRITE},
    Storage::FileSystem::*,
};

pub const CURRENT: &str = "openme-config.json";
pub const LEGACY: &str = "legacy-074.json";
pub const PENDING: &str = "openme-config.pending";
const LOCK: &str = "openme-config.lock";
pub const LIMIT: usize = 1024 * 1024;
pub struct Disk {
    dir: PathBuf,
    _pins: Vec<File>,
    _lock: File,
    #[cfg(test)]
    pub fault: Option<Fault>,
}
#[cfg(test)]
#[derive(Clone, Copy, PartialEq)]
pub enum Fault {
    PartialWrite,
    BeforeRename,
}
use openme_ipc::local::{dispose, invalid, open, optional, pin, rename};
pub enum Input {
    Missing,
    Bytes(Vec<u8>),
    TooLarge,
}
fn read(file: &File) -> io::Result<Input> {
    if file.metadata()?.len() > LIMIT as u64 {
        return Ok(Input::TooLarge);
    }
    let mut buf = Vec::new();
    file.take(LIMIT as u64 + 1).read_to_end(&mut buf)?;
    if buf.len() > LIMIT {
        return Ok(Input::TooLarge);
    }
    Ok(Input::Bytes(buf))
}
impl Disk {
    pub fn new(ns: &Namespace) -> io::Result<Self> {
        let (mutex, pipe, actual) = ns.names();
        let expected = isolation::root()?.join("runs").join(ns.tag());
        if actual.as_os_str() != expected.as_os_str() || !ns.allows(mutex, pipe, actual) {
            return Err(invalid());
        }
        let dir = Path::new(r"D:\OpenMe\build-out\runs").join(ns.tag());
        let mut chain: Vec<_> = dir.ancestors().collect();
        chain.reverse();
        let pins = chain.into_iter().map(pin).collect::<io::Result<Vec<_>>>()?;
        if dir.canonicalize()?.as_os_str() != expected.as_os_str() {
            return Err(invalid());
        }
        // An exclusive handle also serializes startup recovery across logon sessions.
        let path = dir.join(LOCK);
        let lock = match optional(&path, FILE_READ_ATTRIBUTES.0 | DELETE.0)? {
            Some(f) => f,
            None => open(&path, GENERIC_WRITE.0 | DELETE.0, true)?,
        };
        dispose(&lock)?;
        if let Some(f) = optional(&dir.join(PENDING), FILE_READ_ATTRIBUTES.0 | DELETE.0)? {
            dispose(&f)?;
        }
        Ok(Self {
            dir,
            _pins: pins,
            _lock: lock,
            #[cfg(test)]
            fault: None,
        })
    }
    pub fn current(&self) -> io::Result<Option<File>> {
        optional(&self.dir.join(CURRENT), GENERIC_READ.0 | DELETE.0)
    }
    pub fn input(file: &File) -> io::Result<Input> {
        read(file)
    }
    pub fn quarantined(&self) -> io::Result<bool> {
        Ok(optional(
            &self.dir.join("openme-config.corrupt-0"),
            FILE_READ_ATTRIBUTES.0,
        )?
        .is_some())
    }
    pub fn legacy(&self) -> io::Result<Input> {
        match optional(&self.dir.join(LEGACY), GENERIC_READ.0)? {
            Some(f) => read(&f),
            None => Ok(Input::Missing),
        }
    }
    pub fn quarantine(&self, f: &File) -> io::Result<()> {
        for n in 0..128 {
            let path = self.dir.join(format!("openme-config.corrupt-{n}"));
            match rename(f, &path, false) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                result => return result,
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }
    fn matches(&self, expected: Option<&[u8]>) -> io::Result<bool> {
        let Some(file) = self.current()? else {
            return Ok(expected.is_none());
        };
        Ok(matches!(read(&file)?,Input::Bytes(data) if Some(data.as_slice())==expected))
    }
    pub fn replace(
        &mut self,
        expected: Option<&[u8]>,
        bytes: &[u8],
    ) -> Result<(), openme_core_domain::SaveError> {
        use openme_core_domain::SaveError;
        if bytes.is_empty() || bytes.len() > LIMIT || !matches!(self.matches(expected), Ok(true)) {
            return Err(SaveError::Blocked);
        }
        self.write(expected, bytes).map_err(|_| SaveError::Write)
    }
    fn write(&mut self, expected: Option<&[u8]>, bytes: &[u8]) -> io::Result<()> {
        let mut f = open(&self.dir.join(PENDING), GENERIC_WRITE.0 | DELETE.0, true)?;
        let result = (|| {
            #[cfg(test)]
            if self.fault == Some(Fault::PartialWrite) {
                f.write_all(&bytes[..bytes.len() / 2])?;
                return Err(io::Error::other("injected write failure"));
            }
            f.write_all(bytes)?;
            f.flush()?;
            f.sync_all()?;
            #[cfg(test)]
            if self.fault == Some(Fault::BeforeRename) {
                return Err(io::Error::other("injected rename failure"));
            }
            if !self.matches(expected)? {
                return Err(invalid());
            }
            rename(&f, &self.dir.join(CURRENT), expected.is_some())
        })();
        if result.is_err() {
            dispose(&f)?;
        }
        result
    }
}

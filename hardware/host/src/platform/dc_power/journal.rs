//! Store::open pins all ancestors and the data directory. Hold the actual
//! file exclusively across policy changes, verification and config commit.
use super::{check, invalid, io, Backup, Journal, Path};
use local_files::{dispose, open, optional, rename};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{Read, Seek, Write},
    path::PathBuf,
    ptr,
};
use windows::{
    core::{s, PCWSTR, PWSTR},
    Win32::{
        Foundation::{FreeLibrary, LocalFree, BOOL, HANDLE, HLOCAL},
        Security::Cryptography::{CRYPTPROTECT_PROMPTSTRUCT as Prompt, CRYPT_INTEGER_BLOB as Blob},
        System::LibraryLoader::{GetProcAddress, LoadLibraryExA, LOAD_LIBRARY_SEARCH_SYSTEM32},
    },
};

const FILE: &str = "dc-power-backup.json";
const ACCESS: u32 = 0x80000000 | 0x10000; // GENERIC_READ | DELETE
const LIMIT: u64 = 16 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    version: u8,
    protected: Vec<u8>,
}

// Current-user DPAPI authenticates the payload. No plaintext digest that
// could be silently recomputed by modifying the JSON. No prompts or machine key.
fn protect(input: &[u8], encrypt: bool) -> io::Result<Vec<u8>> {
    type Protect = unsafe extern "system" fn(
        *const Blob,
        PCWSTR,
        *const Blob,
        *const std::ffi::c_void,
        *const Prompt,
        u32,
        *mut Blob,
    ) -> BOOL;
    type Unprotect = unsafe extern "system" fn(
        *const Blob,
        *mut PWSTR,
        *const Blob,
        *const std::ffi::c_void,
        *const Prompt,
        u32,
        *mut Blob,
    ) -> BOOL;
    fn blob(bytes: &[u8]) -> Blob {
        Blob {
            cbData: bytes.len() as u32,
            pbData: bytes.as_ptr().cast_mut(),
        }
    }
    check(!input.is_empty() && input.len() <= LIMIT as usize)?;
    let src = blob(input);
    let entropy = blob(b"OpenMe/DC policy/v1");
    let mut dst = Blob::default();
    // Same signatures as the pinned windows 0.58 Win32 metadata. DPAPI
    // owns the returned allocation until LocalFree; no module pointer escapes.
    unsafe {
        let dll = LoadLibraryExA(
            s!("crypt32.dll"),
            HANDLE::default(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )?;
        let ok = if encrypt {
            GetProcAddress(dll, s!("CryptProtectData")).is_some_and(|f| {
                let f: Protect = std::mem::transmute(f);
                f(
                    &src,
                    PCWSTR::null(),
                    &entropy,
                    ptr::null(),
                    ptr::null(),
                    1,
                    &mut dst,
                )
                .as_bool()
            })
        } else {
            GetProcAddress(dll, s!("CryptUnprotectData")).is_some_and(|f| {
                let f: Unprotect = std::mem::transmute(f);
                f(
                    &src,
                    ptr::null_mut(),
                    &entropy,
                    ptr::null(),
                    ptr::null(),
                    1,
                    &mut dst,
                )
                .as_bool()
            })
        };
        let _ = FreeLibrary(dll);
        check(ok && !dst.pbData.is_null())?;
        let result = if (1..=LIMIT).contains(&u64::from(dst.cbData)) {
            Ok(std::slice::from_raw_parts(dst.pbData, dst.cbData as usize).to_vec())
        } else {
            Err(invalid())
        };
        let _ = LocalFree(HLOCAL(dst.pbData.cast()));
        result
    }
}

fn read(file: &mut File) -> io::Result<Backup> {
    file.rewind()?;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    check(bytes.len() <= LIMIT as usize)?;
    let env: Envelope = serde_json::from_slice(&bytes)?;
    check(env.version == 1)?;
    let b: Backup = serde_json::from_slice(&protect(&env.protected, false)?)?;
    check(b.valid())?;
    Ok(b)
}
pub(super) struct FileJournal {
    dest: PathBuf,
    held: Option<File>,
}
impl FileJournal {
    pub(super) fn new(data: &Path) -> Self {
        Self {
            dest: data.join(FILE),
            held: None,
        }
    }
}
impl Journal for FileJournal {
    fn load(&mut self) -> io::Result<Option<Backup>> {
        self.held = optional(&self.dest, ACCESS)?;
        self.held.as_mut().map(read).transpose()
    }
    fn create(&mut self, saved: Backup) -> io::Result<()> {
        check(self.held.is_none() && saved.valid())?;
        let bytes = serde_json::to_vec(&Envelope {
            version: 1,
            protected: protect(&serde_json::to_vec(&saved)?, true)?,
        })?;
        let path = self.dest.with_extension("pending");
        // A crash before publication cannot have changed any system setting.
        // Discard only a previously staged, verified object via its own handle.
        if let Some(mut old) = optional(&path, ACCESS)? {
            read(&mut old)?;
            dispose(&old)?;
        }
        let mut file = open(&path, ACCESS | 0x40000000, true)?;
        let result = (|| {
            file.write_all(&bytes)?;
            file.sync_all()?;
            check(read(&mut file)? == saved)?;
            rename(&file, &self.dest, false)
        })();
        if let Err(e) = result {
            let _ = dispose(&file);
            return Err(e);
        }
        self.held = Some(file);
        Ok(())
    }
    fn remove(&mut self) -> io::Result<()> {
        dispose(self.held.as_ref().ok_or_else(invalid)?)
    }
}

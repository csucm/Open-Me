//! Shared Windows handle primitives. Callers own directory and data policy.
use std::{
    fs::{File, OpenOptions},
    io,
    mem::{offset_of, size_of},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};
use windows::Win32::{
    Foundation::{BOOLEAN, HANDLE},
    Storage::FileSystem::*,
};

fn raw(file: &File) -> HANDLE {
    HANDLE(file.as_raw_handle())
}
pub fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}
fn check_info(attributes: u32, links: u32, directory: bool) -> io::Result<()> {
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || (attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0) != directory
        || (!directory && links != 1)
    {
        return Err(invalid());
    }
    Ok(())
}
fn check(file: &File, directory: bool) -> io::Result<()> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // The file owns this handle for the entire query.
    unsafe { GetFileInformationByHandle(raw(file), &mut info) }?;
    check_info(info.dwFileAttributes, info.nNumberOfLinks, directory)
}
pub fn pin(dir: &Path) -> io::Result<File> {
    directory_handle(dir, FILE_READ_ATTRIBUTES.0)
}
/// Metadata-only opens do not participate in NTFS delete sharing. Hold list
/// access while resolving mutable package paths or passing a path to WinRT.
pub fn pin_list(dir: &Path) -> io::Result<File> {
    directory_handle(dir, FILE_READ_ATTRIBUTES.0 | FILE_LIST_DIRECTORY.0)
}
fn directory_handle(dir: &Path, access: u32) -> io::Result<File> {
    let file = OpenOptions::new()
        .access_mode(access)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
        .open(dir)?;
    check(&file, true)?;
    Ok(file)
}
/// Keep an image or inventory pinned while still permitting the loader to read it.
pub fn pin_read(path: &Path) -> io::Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    check(&f, false)?;
    Ok(f)
}
pub fn open(path: &Path, access: u32, create: bool) -> io::Result<File> {
    let f = OpenOptions::new()
        .access_mode(access)
        .share_mode(0)
        .write(create)
        .create_new(create)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    check(&f, false)?;
    Ok(f)
}
pub fn optional(path: &Path, access: u32) -> io::Result<Option<File>> {
    match open(path, access, false) {
        Ok(f) => Ok(Some(f)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
pub fn dispose(file: &File) -> io::Result<()> {
    check(file, false)?;
    let info = FILE_DISPOSITION_INFO {
        DeleteFile: BOOLEAN(1),
    };
    // Delete only this verified object on close, never a re-resolved path.
    unsafe {
        SetFileInformationByHandle(
            raw(file),
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    }?;
    Ok(())
}
pub fn rename(file: &File, to: &Path, replace: bool) -> io::Result<()> {
    check(file, false)?;
    let name: Vec<_> = to.as_os_str().encode_wide().collect();
    let bytes = name.len() * 2;
    let size = size_of::<FILE_RENAME_INFO>() + bytes;
    let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
    // On x64 this storage has FILE_RENAME_INFO alignment, a zero root handle
    // and room for the complete absolute UTF-16 name plus trailing padding.
    unsafe {
        let info = storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        (*info).Anonymous.ReplaceIfExists = BOOLEAN(replace as u8);
        (*info).FileNameLength = bytes as u32;
        let dst = info
            .cast::<u8>()
            .add(offset_of!(FILE_RENAME_INFO, FileName));
        std::ptr::copy_nonoverlapping(name.as_ptr().cast::<u8>(), dst, bytes);
        SetFileInformationByHandle(raw(file), FileRenameInfo, info.cast(), size as u32).map_err(
            |e| {
                // windows-result 0.2 preserves the HRESULT in io::Error. Unwrap
                // FACILITY_WIN32 so collisions advance the backup suffix.
                let code = e.code().0 as u32;
                if code >> 16 == 0x8007 {
                    io::Error::from_raw_os_error((code & 0xffff) as i32)
                } else {
                    e.into()
                }
            },
        )?;
    }
    Ok(())
}
#[test]
fn attributes_reject_reparse_objects_and_non_unique_files() {
    for dir in [false, true] {
        let attrs = if dir { 0x10 } else { 0x80 };
        assert!(check_info(attrs, 1, dir).is_ok());
        assert!(check_info(attrs | 0x400, 1, dir).is_err());
        assert!(check_info(attrs, 1, !dir).is_err());
    }
    assert!(check_info(0x80, 2, false).is_err());
}

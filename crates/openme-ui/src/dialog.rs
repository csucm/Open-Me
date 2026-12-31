//! The owner is the active Full HWND on the STA thread. Paths never cross IPC.
use openme_ipc::local;
use openme_protocol::Checked;
use openme_ui::files::{Kind, Picker};
use std::os::windows::io::AsRawHandle;
use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Component, Path, PathBuf, Prefix},
};
use windows::{
    core::{w, Result, HSTRING},
    Win32::{
        Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE, HWND},
        Storage::FileSystem::{
            GetDriveTypeW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, DELETE,
            FILE_READ_ATTRIBUTES,
        },
        System::Com::*,
        UI::Shell::*,
    },
};
pub struct Native(pub HWND);
impl Picker for Native {
    fn pick(&mut self, kind: Kind) -> Checked<Option<PathBuf>> {
        unsafe { self.show(kind) }.map_err(|_| "无法完成系统文件选择")
    }
}
impl Native {
    unsafe fn show(&self, kind: Kind) -> Result<Option<PathBuf>> {
        let save = matches!(kind, Kind::Report | Kind::Export);
        let dlg: IFileDialog = CoCreateInstance(
            if save {
                &FileSaveDialog
            } else {
                &FileOpenDialog
            },
            None,
            CLSCTX_INPROC_SERVER,
        )?;
        let filter = |name, pattern| Common::COMDLG_FILTERSPEC {
            pszName: name,
            pszSpec: pattern,
        };
        let ext = match kind {
            Kind::Report => {
                dlg.SetFileTypes(&[
                    filter(w!("JSON 诊断报告 (*.json)"), w!("*.json")),
                    filter(w!("纯文本 (*.txt)"), w!("*.txt")),
                    filter(w!("Markdown (*.md)"), w!("*.md")),
                    filter(w!("逐行 JSON (*.jsonl)"), w!("*.jsonl")),
                ])?;
                dlg.SetFileTypeIndex(1)?;
                w!("json")
            }
            Kind::Icc => {
                dlg.SetFileTypes(&[filter(w!("显示器颜色配置"), w!("*.icc;*.icm"))])?;
                w!("icc")
            }
            _ => {
                dlg.SetFileTypes(&[filter(w!("调校方案"), w!("*.json"))])?;
                w!("json")
            }
        };
        dlg.SetDefaultExtension(ext)?;
        if save {
            dlg.SetFileName(if matches!(kind, Kind::Report) {
                w!("OpenMe-report.json")
            } else {
                w!("OpenMe-preset.json")
            })?
        }
        dlg.SetOptions(
            dlg.GetOptions()?
                | FOS_FORCEFILESYSTEM
                | FOS_NOCHANGEDIR
                | FOS_DONTADDTORECENT
                | FOS_PATHMUSTEXIST
                | FOS_NODEREFERENCELINKS
                | FOS_NOTESTFILECREATE
                | if save {
                    FOS_OVERWRITEPROMPT | FOS_STRICTFILETYPES
                } else {
                    FOS_FILEMUSTEXIST
                },
        )?;
        if let Err(e) = dlg.Show(self.0) {
            if e.code().0 as u32 == 0x800704c7 {
                return Ok(None);
            }
            return Err(e);
        }
        let raw = dlg.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let value = raw.to_string();
        CoTaskMemFree(Some(raw.0.cast()));
        Ok(Some(PathBuf::from(value?)))
    }
}
fn pin_parents(path: &Path) -> io::Result<Vec<File>> {
    let mut components = path.components();
    if !matches!(components.next(),Some(Component::Prefix(prefix)) if matches!(prefix.kind(),Prefix::Disk(_)))
 ||components.next()!=Some(Component::RootDir)||path.file_name().is_none()
 ||components.any(|c|!matches!(c,Component::Normal(s) if !s.to_string_lossy().contains(':')&&!s.to_string_lossy().ends_with([' ','.']))){
 return Err(local::invalid())
 }
    let mut chain = path.ancestors().skip(1).collect::<Vec<_>>();
    chain.reverse();
    // Only local removable, fixed and RAM disks. No UNC or mapped network volumes.
    if !matches!(
        unsafe { GetDriveTypeW(&HSTRING::from(chain[0].as_os_str())) },
        2 | 3 | 6
    ) {
        return Err(local::invalid());
    }
    chain.into_iter().map(local::pin).collect()
}
pub fn read(path: &Path, limit: usize) -> Checked<Vec<u8>> {
    let _pins = pin_parents(path).map_err(|_| "仅支持无重解析点的本地文件")?;
    let f = local::open(path, GENERIC_READ.0, false).map_err(|_| "无法安全打开所选文件")?;
    let mut bytes = vec![];
    f.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "读取文件失败")?;
    if bytes.len() > limit {
        return Err("文件超过大小限制");
    }
    Ok(bytes)
}
pub fn save(path: &Path, bytes: &[u8]) -> Checked<()> {
    prepare(path.to_owned())?(bytes)
}
// Pin the destination and capture its identity before asking the Core for any data.
pub fn prepare(path: PathBuf) -> Checked<impl FnOnce(&[u8]) -> Checked<()>> {
    let pins = pin_parents(&path).map_err(|_| "仅支持无重解析点的本地目录")?;
    // Existing files require the shell's overwrite confirmation. Refuse links.
    fn fingerprint(path: &Path) -> io::Result<Option<(u32, u32, u32, u64, std::time::SystemTime)>> {
        let Some(f) = local::optional(path, FILE_READ_ATTRIBUTES.0)? else {
            return Ok(None);
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(HANDLE(f.as_raw_handle()), &mut info) }?;
        let m = f.metadata()?;
        Ok(Some((
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
            m.len(),
            m.modified()?,
        )))
    }
    let original = fingerprint(&path).map_err(|_| "目标不安全或正在使用")?;
    Ok(move |bytes: &[u8]| {
        let _pins = pins;
        let temp = path.with_file_name(format!(
            ".openme-{:016x}.tmp",
            openme_ipc::random().map_err(|_| "无法生成临时文件名")?
        ));
        let mut f =
            local::open(&temp, GENERIC_WRITE.0 | DELETE.0, true).map_err(|_| "无法创建临时文件")?;
        let result = (|| {
            f.write_all(bytes)?;
            f.flush()?;
            f.sync_all()?;
            if fingerprint(&path)? != original {
                return Err(local::invalid());
            }
            local::rename(&f, &path, original.is_some())
        })();
        if result.is_err() {
            local::dispose(&f).map_err(|_| "保存失败，请检查目标目录中的临时文件")?;
            return Err("保存失败，原文件未替换");
        }
        Ok(())
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires NTFS symlink privileges"]
    fn color_ntfs_links() {
        use std::fs;
        let dir = Path::new(r"D:\OpenMe\build-out").join(format!(
            "color-links-{:016x}",
            openme_ipc::random().unwrap()
        ));
        fs::create_dir(&dir).unwrap();
        let real = dir.join("base.json");
        let link = dir.join("link.json");
        fs::write(&real, b"original").unwrap();
        for target in [&real, &dir.join("absent.json")] {
            std::os::windows::fs::symlink_file(target, &link).unwrap();
            use std::os::windows::fs::MetadataExt;
            let flags = fs::symlink_metadata(&link).unwrap().file_attributes();
            assert_eq!(flags & 0x420, 0x420);
            eprintln!("color link flags={flags:#x}");
            assert!(read(&link, 65536).is_err() && save(&link, b"new").is_err());
            fs::remove_file(&link).unwrap();
        }
        fs::hard_link(&real, &link).unwrap();
        assert!(read(&link, 65536).is_err() && save(&link, b"new").is_err());
        assert_eq!(fs::read(&real).unwrap(), b"original");
        fs::remove_file(link).unwrap();
        fs::remove_file(real).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn isolated_bounded_read_and_commit() {
        let dir = Path::new(r"D:\OpenMe\build-out").join(format!(
            "p3-file-test-{:016x}",
            openme_ipc::random().unwrap()
        ));
        std::fs::create_dir(&dir).unwrap();
        let p = dir.join("fixture.json");
        let late = prepare(p.clone()).unwrap();
        save(&p, b"old").unwrap();
        assert!(late(b"race").is_err());
        assert!(read(&p, 2).is_err());
        let locked = local::open(&p, GENERIC_READ.0, false).unwrap();
        assert!(save(&p, b"lost").is_err());
        drop(locked);
        assert_eq!(read(&p, 3).unwrap(), b"old");
        save(&p, b"new").unwrap();
        assert_eq!(read(&p, 3).unwrap(), b"new");
        assert!(pin_parents(&dir.join("..\\other.json")).is_err());
        assert!(pin_parents(&dir.join("file:stream.json")).is_err());
        std::fs::remove_file(p).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}

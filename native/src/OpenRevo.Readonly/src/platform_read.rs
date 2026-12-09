use std::path::PathBuf;
pub fn system_library(name: &str) -> Result<libloading::Library, String> {
    if name.contains(['/', '\\', ':']) {
        return Err("系统模块名无效".into());
    }
    let mut buffer = [0u16; 32768];
    let length = unsafe {
        windows::Win32::System::SystemInformation::GetSystemDirectoryW(Some(&mut buffer))
    } as usize;
    if length == 0 || length >= buffer.len() {
        return Err("无法取得 Windows 系统目录".into());
    }
    let root = PathBuf::from(String::from_utf16(&buffer[..length]).map_err(|e| e.to_string())?);
    unsafe { libloading::Library::new(root.join(name)) }.map_err(|e| e.to_string())
}

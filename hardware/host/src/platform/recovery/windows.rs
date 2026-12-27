//! Windows backend for the user-confirmed transaction only. All executable
//! paths and arguments are fixed here. Panel data never becomes script text.
use super::{switches, OemRecovery, Operations, PowerSnapshot, ResetReport, BALANCED};
use crate::platform::overlay;
use local_files::{pin, pin_read};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use windows::{
    core::{w, GUID, HSTRING},
    Win32::{
        Foundation::{LocalFree, ERROR_SUCCESS, HLOCAL},
        Security::{Authorization::*, *},
        Storage::FileSystem::CreateDirectoryW,
        System::{Power::*, Registry::HKEY},
    },
};
#[link(name = "kernel32")]
extern "system" {
    fn GetSystemDirectoryW(path: *mut u16, size: u32) -> u32;
}
fn system() -> Option<PathBuf> {
    let mut buf = [0u16; 512];
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), 512) } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    Some(PathBuf::from(String::from_utf16(&buf[..n]).ok()?))
}

fn create_private(dir: &Path) -> Option<File> {
    let name = HSTRING::from(dir.as_os_str());
    unsafe {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            w!("O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
        .ok()?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: Default::default(),
        };
        let made = CreateDirectoryW(&name, Some(&sa));
        let _ = LocalFree(HLOCAL(descriptor.0));
        made.ok()?;
    }
    pin(dir).ok()
}
fn run(mut cmd: Command, seconds: u64) -> Option<i32> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x08000000)
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.code(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(60)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}
fn tool(sys: &Path) -> Command {
    let mut cmd = Command::new(sys.join("powercfg.exe"));
    cmd.current_dir(sys);
    cmd
}
fn transfer(sys: &Path, export: bool, dir: &Path, id: &str) -> bool {
    if !super::guid(id) {
        return false;
    }
    let mut cmd = tool(sys);
    cmd.arg(if export { "/export" } else { "/import" })
        .arg(dir.join(format!("{id}.pow")))
        .arg(id);
    run(cmd, 20) == Some(0)
}
fn balanced(sys: &Path) -> bool {
    let mut cmd = tool(sys);
    cmd.args(["/setactive", BALANCED]);
    run(cmd, 20) == Some(0) && switches::schemes(false).is_some_and(|p| p.active_plan == BALANCED)
}
fn processor(write: bool) -> bool {
    let plan = GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e);
    let group = GUID::from_u128(0x54533251_82be_4824_96c1_47b60b740d00);
    let root = HKEY::default();
    let mut ok = true;
    for (id, value) in [
        (0xbc5038f7_23e0_4960_96da_33abaf5935ec, 100),
        (0x893dee8e_2bef_41e0_89c6_b55d0929964c, 5),
        (0xbe337238_0d82_4146_a960_4f3749d470c7, 2),
    ] {
        let k = GUID::from_u128(id);
        unsafe {
            if write {
                ok &= PowerWriteACValueIndex(root, &plan, Some(&group), Some(&k), value)
                    == ERROR_SUCCESS;
                ok &= PowerWriteDCValueIndex(root, &plan, Some(&group), Some(&k), value) == 0;
            }
            let mut a = 0;
            let mut b = 0;
            ok &= PowerReadACValueIndex(root, Some(&plan), Some(&group), Some(&k), &mut a)
                == ERROR_SUCCESS
                && a == value;
            ok &= PowerReadDCValueIndex(root, Some(&plan), Some(&group), Some(&k), &mut b) == 0
                && b == value;
        }
    }
    ok
}

pub(super) struct Windows {
    root: PathBuf,
    system: Option<PathBuf>,
    backup: PathBuf,
    pins: Vec<File>,
}
impl Windows {
    pub(super) fn new(root: PathBuf) -> Self {
        Self {
            root,
            system: system(),
            backup: PathBuf::new(),
            pins: vec![],
        }
    }
    fn export(&mut self, s: &PowerSnapshot) -> Option<String> {
        let sys = self.system.as_ref()?;
        let maintenance = self.root.join("maintenance");
        self.pins.push(pin(&self.root).ok()?);
        self.pins.push(pin(&maintenance).ok()?);
        let dir = maintenance.join(format!("power-plans-{:016x}", openme_ipc::random().ok()?));
        self.pins.push(create_private(&dir)?);
        let mut rows = Vec::new();
        for plan in &s.plans {
            if !transfer(sys, true, &dir, &plan.id) {
                return None;
            }
            let mut f = pin_read(&dir.join(format!("{}.pow", plan.id))).ok()?;
            let len = f.metadata().ok()?.len();
            if len == 0 || len > 16 * 1024 * 1024 {
                return None;
            }
            let mut hash = Sha256::new();
            if io::copy(&mut f, &mut hash).ok()? != len {
                return None;
            }
            rows.push(serde_json::json!({"id":plan.id,"name":plan.name,"bytes":len,"sha256":format!("{:x}",hash.finalize())}));
            self.pins.push(f);
        }
        let path = dir.join("manifest.json");
        let data =
            serde_json::to_vec_pretty(&serde_json::json!({"active":s.active_plan,"plans":rows}))
                .ok()?;
        let mut f = File::create_new(&path).ok()?;
        f.write_all(&data).ok()?;
        f.sync_all().ok()?;
        drop(f);
        let mut f = pin_read(&path).ok()?;
        let mut readback = Vec::new();
        f.read_to_end(&mut readback).ok()?;
        if readback != data {
            return None;
        }
        self.pins.push(f);
        self.backup = dir;
        Some(self.backup.display().to_string())
    }
}
impl Operations for Windows {
    fn read(&self) -> Option<PowerSnapshot> {
        switches::schemes(false)
    }
    fn backup(&mut self, expected: &PowerSnapshot) -> Option<String> {
        self.export(expected)
    }
    fn reset(&self) -> ResetReport {
        let skipped = ResetReport {
            windows_confirmed: false,
            oem: OemRecovery::NotAttempted,
        };
        let Some(sys) = &self.system else {
            return skipped;
        };
        let Some(old) = overlay::current() else {
            return skipped;
        };
        if !overlay::set(0) {
            return skipped;
        }
        let mut cmd = tool(sys);
        cmd.arg("-restoredefaultschemes");
        if run(cmd, 30) != Some(0) {
            let _ = overlay::set(old);
            return skipped;
        }
        if !balanced(sys) {
            return skipped;
        }
        let written = processor(true);
        let mut ps = Command::new(sys.join(r"WindowsPowerShell\v1.0\powershell.exe"));
        let bld = openrevo_core::hal::declarative::matched_manifest()
            .is_some_and(|m| m.id.to_ascii_lowercase().contains("bld"));
        ps.current_dir(sys)
            .env("PSModulePath", sys.join(r"WindowsPowerShell\v1.0\Modules"))
            .env("OPENME_BLD", if bld { "1" } else { "0" })
            .args([
                "-NoLogo",
                "-NonInteractive",
                "-NoProfile",
                "-Command",
                include_str!("oem.ps1"),
            ]);
        let status = run(ps, 180);
        ResetReport {
            windows_confirmed: balanced(sys)
                && written
                && processor(false)
                && overlay::current() == Some(0),
            oem: match status {
                Some(0) => OemRecovery::PackageApplied,
                Some(10) => OemRecovery::NoPackage,
                Some(11) => OemRecovery::Failed,
                _ => OemRecovery::Unconfirmed,
            },
        }
    }
    fn import(&self, id: &str) -> bool {
        self.system
            .as_ref()
            .is_some_and(|sys| transfer(sys, false, &self.backup, id))
    }
}

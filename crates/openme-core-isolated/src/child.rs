use openme_ipc::Namespace;
use openme_ipc::{created, Handle, Image, Result};
use openme_protocol::{OperationLease, Target};
use windows::{
    core::{HSTRING, PWSTR},
    Win32::{
        Foundation::*,
        Storage::FileSystem::{GetFileType, FILE_TYPE, FILE_TYPE_DISK, FILE_TYPE_PIPE},
        System::{JobObjects::*, Threading::*},
    },
};

// Console bindings are not enabled in either locked workspace.
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetStdHandle(which: u32) -> HANDLE;
}
fn redirected(h: HANDLE, kind: FILE_TYPE) -> bool {
    !h.is_invalid() && matches!(kind, FILE_TYPE_DISK | FILE_TYPE_PIPE)
}

// The attribute list borrows both buffers until DeleteProcThreadAttributeList.
// Moving this owner does not move either allocation.
struct StderrList {
    _storage: Vec<usize>,
    error: Box<Handle>,
    list: LPPROC_THREAD_ATTRIBUTE_LIST,
}
impl Drop for StderrList {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.list) }
    }
}
impl StderrList {
    unsafe fn capture() -> Option<Self> {
        let stderr = GetStdHandle(-12i32 as u32);
        if stderr.is_invalid() || !redirected(stderr, GetFileType(stderr)) {
            return None;
        }
        let process = GetCurrentProcess();
        let mut handle = HANDLE::default();
        DuplicateHandle(
            process,
            stderr,
            process,
            &mut handle,
            0,
            true,
            DUPLICATE_SAME_ACCESS,
        )
        .ok()?;
        let error = Box::new(Handle(handle));
        if !redirected(handle, GetFileType(handle)) {
            return None;
        }
        let mut bytes = 0;
        let _ = InitializeProcThreadAttributeList(Default::default(), 1, 0, &mut bytes);
        if bytes == 0 {
            return None;
        }
        let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(storage.as_mut_ptr().cast());
        InitializeProcThreadAttributeList(list, 1, 0, &mut bytes).ok()?;
        let owner = Self {
            _storage: storage,
            error,
            list,
        };
        UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            Some(std::ptr::addr_of!(owner.error.0).cast()),
            size_of::<HANDLE>(),
            None,
            None,
        )
        .ok()?;
        Some(owner)
    }
}
fn startup(
    redirect: Option<(HANDLE, LPPROC_THREAD_ATTRIBUTE_LIST)>,
) -> (STARTUPINFOEXW, PROCESS_CREATION_FLAGS, bool) {
    let mut si = STARTUPINFOEXW::default();
    si.StartupInfo.cb = size_of::<STARTUPINFOW>() as u32;
    if let Some((h, list)) = redirect.filter(|(h, l)| !h.is_invalid() && !l.0.is_null()) {
        si.lpAttributeList = list;
        si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.StartupInfo.hStdError = h;
        (si, CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT, true)
    } else {
        (si, CREATE_SUSPENDED, false)
    }
}
#[test]
fn stderr_only_with_complete_allowlist() {
    use windows::Win32::Storage::FileSystem::{FILE_TYPE_CHAR, FILE_TYPE_UNKNOWN};
    let h = HANDLE(std::ptr::dangling_mut());
    let list = LPPROC_THREAD_ATTRIBUTE_LIST(std::ptr::dangling_mut());
    assert!(redirected(h, FILE_TYPE_PIPE) && redirected(h, FILE_TYPE_DISK));
    assert!(!redirected(h, FILE_TYPE_CHAR) && !redirected(h, FILE_TYPE_UNKNOWN));
    assert!(!redirected(INVALID_HANDLE_VALUE, FILE_TYPE_DISK));
    for fallback in [
        None,
        Some((HANDLE::default(), list)),
        Some((h, Default::default())),
    ] {
        let (si, flags, inherit) = startup(fallback);
        assert!(!inherit && flags == CREATE_SUSPENDED && si.lpAttributeList.0.is_null());
        assert!(si.StartupInfo.hStdError.is_invalid());
    }
    let (si, flags, inherit) = startup(Some((h, list)));
    assert!(inherit && flags.contains(EXTENDED_STARTUPINFO_PRESENT));
    assert!(si.StartupInfo.hStdInput.is_invalid() && si.StartupInfo.hStdOutput.is_invalid());
    assert_eq!(si.StartupInfo.hStdError, h);
    assert_eq!(si.lpAttributeList, list);
}

// The job is private, never inherited, and owns only the child created here.
pub struct Child {
    job: Handle,
    process: Handle,
    pub id: (u32, u64),
}
impl Drop for Child {
    fn drop(&mut self) {
        // On a protocol fault the UI may still be running. Reap our own
        // isolated job before allowing a replacement process to attach.
        unsafe {
            if WaitForSingleObject(self.process.0, 0) == WAIT_TIMEOUT {
                let _ = TerminateJobObject(self.job.0, 1);
                let _ = WaitForSingleObject(self.process.0, 4000);
            }
        }
    }
}
impl Child {
    pub fn handle(&self) -> HANDLE {
        self.process.0
    }
    pub fn launch(
        ns: &Namespace,
        ui: &Image,
        lease: OperationLease,
        target: Target,
        profile: usize,
    ) -> Result<Self> {
        let (_, pipe, dir) = ns.names();
        let path = ui.path.to_str().ok_or("UI path encoding")?;
        let server = std::process::id();
        let birth = created(unsafe { GetCurrentProcess() })?;
        let start = if target == Target::Mini {
            "mini"
        } else {
            "full"
        };
        let profile = ["rgb", "white", "integrated"]
            .get(profile)
            .ok_or("invalid profile")?;
        let command=format!("\"{path}\" --pipe={pipe} --tag={} --gen={} --lease={} --parent={server} --birth={birth} --start={start} --profile={profile}",ns.tag(),lease.generation.0,lease.serial);
        let mut args: Vec<u16> = command.encode_utf16().chain(Some(0)).collect();
        unsafe {
            let job = Handle(CreateJobObjectW(None, None)?);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of_val(&limits) as u32,
            )?;
            let redirect = StderrList::capture();
            let (si, flags, inherit) = startup(redirect.as_ref().map(|r| (r.error.0, r.list)));
            let mut pi = PROCESS_INFORMATION::default();
            CreateProcessW(
                &HSTRING::from(path),
                PWSTR(args.as_mut_ptr()),
                None,
                None,
                inherit,
                flags,
                None,
                &HSTRING::from(dir.as_os_str()),
                &si.StartupInfo,
                &mut pi,
            )?;
            drop(redirect);
            let process = Handle(pi.hProcess);
            let thread = Handle(pi.hThread);
            if let Err(e) = AssignProcessToJobObject(job.0, process.0) {
                let _ = TerminateProcess(process.0, 1);
                let _ = WaitForSingleObject(process.0, 3000);
                return Err(e.into());
            }
            let id = (pi.dwProcessId, created(process.0)?);
            if ResumeThread(thread.0) == u32::MAX {
                return Err("cannot resume isolated UI".into());
            }
            Ok(Self { job, process, id })
        }
    }
}

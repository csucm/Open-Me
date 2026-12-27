//! Shared, local-only named pipe transport. No device or business dispatch.
#[cfg(not(feature = "candidate"))]
pub use openme_protocol::isolation::Namespace;
use openme_protocol::wire;
#[cfg(feature = "candidate")]
mod candidate;
#[cfg(feature = "candidate")]
pub use candidate::{installation, Namespace};
#[cfg(feature = "candidate")]
mod power_state;
#[cfg(feature = "candidate")]
pub use power_state::{discrete_awake, discrete_state, only_nvidia_display};
use windows::{
    core::{HSTRING, PWSTR},
    Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::{Pipes::*, Threading::*, IO::*},
    },
};
mod identity;
pub mod local;
pub use identity::*;
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub struct Handle(pub HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
fn event() -> Result<Handle> {
    Ok(Handle(unsafe { CreateEventW(None, true, false, None)? }))
}
#[cfg(not(feature = "candidate"))]
pub fn singleton(ns: &Namespace) -> Result<(Handle, bool)> {
    let acl = Private::new()?;
    let name = HSTRING::from(ns.names().0);
    unsafe {
        SetLastError(ERROR_SUCCESS);
        let mutex = Handle(CreateMutexW(Some(&acl.0), false, &name)?);
        Ok((mutex, GetLastError() != ERROR_ALREADY_EXISTS))
    }
}
pub fn wait(handles: &[HANDLE], ms: u32) -> Result<usize> {
    wait_until(handles, ms)?.ok_or_else(|| "wait timeout".into())
}
pub fn wait_until(handles: &[HANDLE], ms: u32) -> Result<Option<usize>> {
    let result = unsafe { WaitForMultipleObjects(handles, false, ms) };
    if result.0 < handles.len() as u32 {
        Ok(Some(result.0 as usize))
    } else if result == WAIT_TIMEOUT {
        Ok(None)
    } else {
        Err("wait failed".into())
    }
}

const DEADLINE: u32 = 4000;
// OVERLAPPED and its byte buffer stay allocated until completion, including cancellation.
struct Pending {
    op: Box<OVERLAPPED>,
    signal: Handle,
    byte: Box<[u8; 1]>,
    immediate: Option<u32>,
}
impl Pending {
    fn new() -> Result<Self> {
        let signal = event()?;
        let mut op = Box::new(OVERLAPPED::default());
        op.hEvent = signal.0;
        Ok(Self {
            op,
            signal,
            byte: Box::new([0]),
            immediate: None,
        })
    }
    fn ready(&mut self, n: u32) -> Result<()> {
        self.immediate = Some(n);
        unsafe { SetEvent(self.signal.0)? };
        Ok(())
    }
    fn cancel(&mut self, h: HANDLE) {
        if self.immediate.is_none() {
            unsafe {
                let _ = CancelIoEx(h, Some(&*self.op));
                let mut n = 0;
                let _ = GetOverlappedResult(h, &*self.op, &mut n, true);
            }
        }
    }
    fn finish(&mut self, h: HANDLE, ms: u32) -> Result<u32> {
        if let Some(n) = self.immediate {
            return Ok(n);
        }
        let mut n = 0;
        if let Err(e) = unsafe { GetOverlappedResultEx(h, &*self.op, &mut n, ms, false) } {
            self.cancel(h);
            return Err(e.into());
        }
        self.immediate = Some(n);
        Ok(n)
    }
}

pub struct Pipe {
    file: Handle,
    pending: Option<Pending>,
    server: bool,
    limit: usize,
}
impl Drop for Pipe {
    fn drop(&mut self) {
        if let Some(mut p) = self.pending.take() {
            p.cancel(self.file.0)
        }
    }
}
#[cfg(feature = "candidate")]
fn name(ns: &Namespace, control: bool) -> Result<HSTRING> {
    if control {
        return Ok(HSTRING::from(format!("{}.Stop", ns.names().1)));
    }
    Ok(HSTRING::from(ns.names().1))
}
#[cfg(not(feature = "candidate"))]
fn name(ns: &Namespace, control: bool) -> Result<HSTRING> {
    let (m, p, d) = ns.names();
    if !ns.allows(m, p, d) || d.file_name() != Some(ns.tag().as_ref()) {
        return Err("invalid isolated namespace".into());
    }
    Ok(HSTRING::from(if control {
        ns.control()
    } else {
        p.to_owned()
    }))
}
impl Pipe {
    pub fn listen(ns: &Namespace, control: bool) -> Result<Self> {
        let acl = Private::new()?;
        let path = name(ns, control)?;
        let raw = unsafe {
            CreateNamedPipeW(
                &path,
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                65536,
                65536,
                DEADLINE,
                Some(&acl.0),
            )
        };
        if raw.is_invalid() {
            return Err(windows::core::Error::from_win32().into());
        }
        let mut pipe = Self {
            file: Handle(raw),
            pending: None,
            server: true,
            limit: if control { 256 } else { wire::REQUEST_LIMIT },
        };
        pipe.begin_connect()?;
        Ok(pipe)
    }
    fn begin_connect(&mut self) -> Result<()> {
        let mut p = Pending::new()?;
        match unsafe { ConnectNamedPipe(self.file.0, Some(&mut *p.op)) } {
            Ok(()) => p.ready(0)?,
            Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => p.ready(0)?,
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => (),
            Err(e) => return Err(e.into()),
        }
        self.pending = Some(p);
        Ok(())
    }
    pub fn rearm(&mut self) -> Result<()> {
        if let Some(mut p) = self.pending.take() {
            p.cancel(self.file.0)
        }
        unsafe {
            let _ = DisconnectNamedPipe(self.file.0);
        }
        self.begin_connect()
    }
    pub fn connect(ns: &Namespace, control: bool) -> Result<Self> {
        Self::try_connect(ns, control, true)?.ok_or("missing pipe".into())
    }
    #[cfg(feature = "candidate")]
    pub fn existing_control(ns: &Namespace) -> Result<Option<Self>> {
        Self::try_connect(ns, true, false)
    }
    fn try_connect(ns: &Namespace, control: bool, wait_for_creation: bool) -> Result<Option<Self>> {
        let path = name(ns, control)?;
        let start = std::time::Instant::now();
        loop {
            let result = unsafe {
                CreateFileW(
                    &path,
                    GENERIC_READ.0 | GENERIC_WRITE.0,
                    FILE_SHARE_MODE(0),
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    None,
                )
            };
            match result {
                Ok(raw) => {
                    return Ok(Some(Self {
                        file: Handle(raw),
                        pending: None,
                        server: false,
                        limit: if control { 256 } else { wire::REPLY_LIMIT },
                    }))
                }
                Err(e) if !wait_for_creation && e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => {
                    return Ok(None)
                }
                Err(e)
                    if start.elapsed().as_millis() < 3000
                        && (e.code() == ERROR_PIPE_BUSY.to_hresult()
                            || e.code() == ERROR_FILE_NOT_FOUND.to_hresult()) =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(20))
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
    pub fn signal(&self) -> HANDLE {
        self.pending.as_ref().expect("pending I/O").signal.0
    }
    pub fn accept(&mut self) -> Result<()> {
        self.pending
            .take()
            .ok_or("no pending connection")?
            .finish(self.file.0, 10000)?;
        Ok(())
    }
    pub fn peer(&self) -> Result<u32> {
        let mut pid = 0;
        unsafe {
            if self.server {
                GetNamedPipeClientProcessId(self.file.0, &mut pid)?
            } else {
                GetNamedPipeServerProcessId(self.file.0, &mut pid)?
            }
        }
        if pid == 0 {
            return Err("invalid peer PID".into());
        }
        Ok(pid)
    }
    pub fn arm(&mut self) -> Result<HANDLE> {
        if self.pending.is_none() {
            let mut p = Pending::new()?;
            match unsafe {
                ReadFile(
                    self.file.0,
                    Some(p.byte.as_mut_slice()),
                    None,
                    Some(&mut *p.op),
                )
            } {
                Ok(()) => {
                    let n = p.finish(self.file.0, DEADLINE)?;
                    p.ready(n)?;
                }
                Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => (),
                Err(e) => return Err(e.into()),
            }
            self.pending = Some(p);
        }
        Ok(self.signal())
    }
    fn transfer(&self, mut buf: &mut [u8], write: bool) -> Result<()> {
        let start = std::time::Instant::now();
        while !buf.is_empty() {
            let mut p = Pending::new()?;
            let io = unsafe {
                if write {
                    WriteFile(self.file.0, Some(buf), None, Some(&mut *p.op))
                } else {
                    ReadFile(self.file.0, Some(buf), None, Some(&mut *p.op))
                }
            };
            if let Err(e) = io {
                if e.code() != ERROR_IO_PENDING.to_hresult() {
                    return Err(e.into());
                }
            }
            let n = p.finish(
                self.file.0,
                DEADLINE.saturating_sub(start.elapsed().as_millis() as u32),
            )?;
            if n == 0 || start.elapsed().as_millis() > DEADLINE as u128 {
                return Err("short or timed out pipe I/O".into());
            }
            buf = &mut buf[n as usize..];
        }
        Ok(())
    }
    pub fn read(&mut self) -> Result<Vec<u8>> {
        let first = if let Some(mut p) = self.pending.take() {
            if p.finish(self.file.0, DEADLINE)? != 1 {
                return Err("no prefix".into());
            }
            Some(p.byte[0])
        } else {
            None
        };
        read_frame(self.limit, first, |buf| self.transfer(buf, false))
    }
    pub fn write(&self, data: &[u8]) -> Result<()> {
        let limit = if self.limit == 256 {
            256
        } else if self.server {
            wire::REPLY_LIMIT
        } else {
            wire::REQUEST_LIMIT
        };
        self.transfer(&mut wire::packet(data, limit)?, true)
    }
}

fn read_frame(
    limit: usize,
    first: Option<u8>,
    mut fill: impl FnMut(&mut [u8]) -> Result<()>,
) -> Result<Vec<u8>> {
    let mut prefix = [0; 4];
    if let Some(b) = first {
        prefix[0] = b;
        fill(&mut prefix[1..])?;
    } else {
        fill(&mut prefix)?;
    }
    let mut bytes = vec![0; wire::length(prefix, limit)?];
    fill(&mut bytes)?;
    Ok(bytes)
}

#[test]
fn split_frame_limits_and_truncation() {
    use std::io::Read;
    let packet = wire::packet(&[7; 256], 256).unwrap();
    for split in [false, true] {
        let start = usize::from(split);
        for end in start..=packet.len() {
            let mut input = &packet[start..end];
            let result = read_frame(256, split.then_some(packet[0]), |buf| {
                for chunk in buf.chunks_mut(3) {
                    input.read_exact(chunk)?;
                }
                Ok(())
            });
            if end == packet.len() {
                assert_eq!(result.unwrap(), [7; 256]);
            } else {
                assert!(result.is_err());
            }
        }
    }
    for n in [0u32, 257, u32::MAX] {
        let mut calls = 0;
        assert!(read_frame(256, None, |b| {
            calls += 1;
            b.copy_from_slice(&n.to_le_bytes());
            Ok(())
        })
        .is_err());
        assert_eq!(calls, 1);
    }
}

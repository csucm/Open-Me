//! Only this worker owns the pipe, including authentication and attachment.
//! One write slot, one outstanding request, one ordered inbound stream.
use super::*;
use openme_ipc::wait_until;
use openme_ui::Inbox;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, INFINITE};

struct Signal(OwnedHandle);
impl Signal {
    fn new() -> Result<Self> {
        unsafe {
            Ok(Self(OwnedHandle::from_raw_handle(
                CreateEventW(None, false, false, None)?.0,
            )))
        }
    }
    fn raw(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }
    fn set(&self) -> Checked<()> {
        unsafe { SetEvent(self.raw()).map_err(|_| "signal failed") }
    }
}
struct Shared {
    ready: Signal,
    send: Signal,
    inbox: Mutex<Inbox>,
    outbox: Mutex<Option<Wire>>,
    stop: std::sync::atomic::AtomicBool,
}
pub(super) struct Channel(Arc<Shared>);
impl Drop for Channel {
    fn drop(&mut self) {
        self.0
            .stop
            .store(true, std::sync::atomic::Ordering::Release);
        let _ = self.0.send.set();
    }
}
impl Channel {
    pub fn start(ns: Namespace, expected: (u32, u64), lease: OperationLease) -> Result<Self> {
        let shared = Arc::new(Shared {
            ready: Signal::new()?,
            send: Signal::new()?,
            inbox: Default::default(),
            outbox: Default::default(),
            stop: Default::default(),
        });
        let worker = shared.clone();
        std::thread::Builder::new()
            .name("openme-link".into())
            .spawn(move || {
                let mut stage = "authenticate";
                if worker.run(ns, expected, lease, &mut stage).is_err() {
                    eprintln!("Panel link failed at {stage}");
                }
                worker.inbox.lock().unwrap().close();
                let _ = worker.ready.set();
            })?;
        Ok(Self(shared))
    }
    pub fn handle(&self) -> HANDLE {
        self.0.ready.raw()
    }
    pub fn submit(&self, msg: Wire) -> Checked<()> {
        let mut slot = self.0.outbox.lock().unwrap();
        if slot.is_some() {
            return Err("outbound busy");
        }
        *slot = Some(msg);
        self.0.send.set()
    }
    pub fn take(&self) -> Checked<Option<Wire>> {
        self.0.inbox.lock().unwrap().take()
    }
    pub async fn next(&self) -> Checked<Wire> {
        // The native executor waits on ready, with no timer or spin polling.
        std::future::poll_fn(|_| match self.take() {
            Ok(None) => std::task::Poll::Pending,
            Ok(Some(m)) => std::task::Poll::Ready(Ok(m)),
            Err(e) => std::task::Poll::Ready(Err(e)),
        })
        .await
    }
}
fn reply_budget(msg: &Wire) -> Duration {
    #[cfg(feature = "candidate")]
    if matches!(
        msg,
        Wire::StartupQuery
            | Wire::Request(Request {
                command: Command::Preference(Preference::Startup),
                ..
            })
    ) {
        return STARTUP_TASK_LIMIT + Duration::from_secs(2);
    }
    // A complete refresh can hash up to 128 packages of 16 MiB each.
    if matches!(msg, Wire::NativePlugins(_)) {
        return Duration::from_secs(60);
    }
    Duration::from_secs(4)
}

#[cfg(all(test, feature = "candidate"))]
#[test]
fn q58_only_task_requests_outwait_slow_helper() {
    let slow = Duration::from_millis(4900);
    let toggle = Wire::Request(Request {
        request_id: RequestId(1),
        revision: Revision(1),
        command: Command::Preference(Preference::Startup),
    });
    assert!(reply_budget(&Wire::Hello) < slow && slow < STARTUP_TASK_LIMIT);
    for op in [toggle, Wire::StartupQuery] {
        assert!(reply_budget(&op) > STARTUP_TASK_LIMIT);
        assert!(reply_budget(&op) < Duration::from_secs(10));
    }
    assert_eq!(reply_budget(&Wire::TrayDone(true)), Duration::from_secs(4));
}
impl Shared {
    fn run(
        &self,
        ns: Namespace,
        expected: (u32, u64),
        lease: OperationLease,
        stage: &mut &'static str,
    ) -> Result<()> {
        let image = Image::sibling(CORE)?;
        image.verify_manifest(&Image::sibling(openme_ipc::UI)?)?;
        let mut pipe = Pipe::connect(&ns, false)?;
        image.authenticate(pipe.peer()?, Some(expected))?;
        let mut reader = openme_ui::Reader::default();
        *stage = "hello";
        reader.submit(&Wire::Hello)?;
        pipe.write(&Wire::Hello.bytes(lease)?)?;
        let mut due = Some(Instant::now() + Duration::from_secs(4));
        loop {
            if self.stop.load(std::sync::atomic::Ordering::Acquire) {
                return Ok(());
            }
            *stage = "deadline";
            let timeout = if let Some(deadline) = due {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err("reply timeout".into());
                }
                left.as_nanos().div_ceil(1_000_000) as u32
            } else {
                INFINITE
            };
            *stage = "wait";
            match wait_until(&[self.send.raw(), pipe.arm()?], timeout)? {
                Some(0) => {
                    if self.stop.load(std::sync::atomic::Ordering::Acquire) {
                        return Ok(());
                    }
                    if due.is_some() {
                        return Err("overlapping requests".into());
                    }
                    let msg = self
                        .outbox
                        .lock()
                        .unwrap()
                        .take()
                        .ok_or("empty write slot")?;
                    *stage = "send";
                    reader.submit(&msg)?;
                    let budget = reply_budget(&msg);
                    pipe.write(&msg.bytes(lease)?)?;
                    due = Some(Instant::now() + budget);
                }
                Some(1) => {
                    *stage = "read";
                    let bytes = pipe.read()?;
                    *stage = "validate";
                    let incoming = Wire::parse(&bytes, lease, REPLY_LIMIT)?;
                    if due.is_some_and(|deadline| Instant::now() > deadline) {
                        *stage = "deadline";
                        return Err("late reply".into());
                    }
                    if reader.receive(lease, &incoming)? {
                        due = None;
                    }
                    let done = matches!(incoming, Wire::ExitAck(..));
                    self.inbox.lock().unwrap().push(incoming)?;
                    self.ready.set()?;
                    if done {
                        return Ok(());
                    }
                }
                _ => {
                    *stage = "deadline";
                    return Err("reply deadline".into());
                }
            }
        }
    }
}

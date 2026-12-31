use super::*;
use openme_ipc::Handle;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, Receiver, TryRecvError},
        Arc,
    },
    thread::{self, JoinHandle},
};
use windows::Win32::{
    Foundation::HANDLE,
    System::Threading::{CreateEventW, ResetEvent, SetEvent},
};
type Press = (u64, u64);
pub(super) struct Listener {
    pub signal: Handle,
    pub origin: Instant,
    stop: Arc<AtomicBool>,
    queue: Receiver<(usize, Press)>,
    fence: tray::SessionFence,
    worker: Option<JoinHandle<()>>,
}
impl Listener {
    pub fn start(generation: u64, origin: Instant, fence: tray::SessionFence) -> Result<Self> {
        let signal = Handle(unsafe { CreateEventW(None, true, false, None)? });
        // The owner joins this worker before closing the event.
        let raw = signal.0 .0 as usize;
        let (tx, queue) = sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let halt = stop.clone();
        let admission = fence.clone();
        let worker = thread::Builder::new()
            .name("mode-key".into())
            .spawn(move || {
                let notify = || unsafe {
                    let _ = SetEvent(HANDLE(raw as _));
                };
                let _ = std::panic::catch_unwind(|| {
                    mode_listener(generation, origin, |event| {
                        if halt.load(Ordering::Acquire) {
                            return false;
                        }
                        if let Some(e) = event {
                            let _ = tx.try_send((admission.stamp(), e));
                            notify();
                        }
                        true
                    })
                });
                drop(tx);
                notify();
            })?;
        Ok(Self {
            signal,
            origin,
            stop,
            queue,
            fence,
            worker: Some(worker),
        })
    }
    pub fn take(&self) -> Result<(Vec<Press>, bool)> {
        unsafe { ResetEvent(self.signal.0)? }
        let mut v = vec![];
        loop {
            match self.queue.try_recv() {
                Ok((stamp, e)) if self.fence.accepts(stamp) => v.push(e),
                Ok(_) => continue,
                Err(TryRecvError::Empty) => return Ok((v, false)),
                Err(TryRecvError::Disconnected) => return Ok((v, true)),
            }
        }
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

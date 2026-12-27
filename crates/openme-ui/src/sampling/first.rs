//! One reader per active session. The adapter travels with the single
//! outstanding request, so no UI lock is held while a driver is executing.
use super::*;
use openme_protocol::{Revision, Snapshot};
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, INFINITE};

// Reader ownership is independent of whether a sample may be published.
struct Returned {
    adapter: Adapter,
    sample: Option<Readings>,
}

struct Job {
    clock: Clock,
    snapshot: Arc<Snapshot>,
    adapter: Adapter,
    slot: Slot,
    stop: Arc<AtomicBool>,
}

impl Job {
    fn sample(mut self) -> Returned {
        let sample = self.read();
        Returned {
            adapter: self.adapter,
            sample,
        }
    }
    fn read(&mut self) -> Option<Readings> {
        let at = Instant::now();
        let c = self.clock;
        let s = &self.snapshot;
        if self.stop.load(Ordering::Acquire)
            || !self.adapter.continuity(s, c.lease, c.target, c.grant, at)
            || !self.adapter.valid_frame(s)
            || self.stop.load(Ordering::Acquire)
        {
            return None;
        }
        let reading = self.adapter.read_with_board(
            s,
            c.lease,
            c.target,
            c.grant,
            self.slot.tick,
            at,
            None,
            self.slot.fresh_board,
        )?;
        if self.stop.load(Ordering::Acquire) {
            return None;
        }
        Some(reading)
    }
}

// Only transfer ownership under the lock. The UI uses try_lock on both
// hot paths, and only shutdown waits for the reader to finish.
enum Mailbox {
    Idle,
    Request(Box<Job>),
    Reading,
    Complete(Returned),
    Stop,
}

struct Shared {
    slot: Mutex<Mailbox>,
    request: OwnedHandle,
    ready: OwnedHandle,
}

fn event() -> std::io::Result<OwnedHandle> {
    unsafe {
        Ok(OwnedHandle::from_raw_handle(
            CreateEventW(None, false, false, None)
                .map_err(std::io::Error::other)?
                .0,
        ))
    }
}

impl Shared {
    fn run(&self) {
        let request = HANDLE(self.request.as_raw_handle());
        while let Ok(Some(0)) = openme_ipc::wait_until(&[request], INFINITE) {
            let job = {
                let mut slot = self.slot.lock().unwrap();
                let Mailbox::Request(job) = std::mem::replace(&mut *slot, Mailbox::Reading) else {
                    break;
                };
                job
            };
            let result = job.sample();
            {
                let mut slot = self.slot.lock().unwrap();
                if matches!(*slot, Mailbox::Stop) {
                    break;
                }
                *slot = Mailbox::Complete(result);
            }
            if unsafe { SetEvent(HANDLE(self.ready.as_raw_handle())) }.is_err() {
                break;
            }
        }
    }
}

pub(super) struct Worker {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn start() -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            slot: Mutex::new(Mailbox::Idle),
            request: event()?,
            ready: event()?,
        });
        let reader = shared.clone();
        let thread = std::thread::Builder::new().spawn(move || reader.run())?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }
    pub fn handle(&self) -> HANDLE {
        HANDLE(self.shared.ready.as_raw_handle())
    }
    pub fn submit(
        &self,
        clock: Clock,
        snapshot: &Snapshot,
        adapter: Adapter,
        slot: Slot,
    ) -> std::io::Result<Flight> {
        let expires = adapter
            .expires_at()
            .ok_or(std::io::ErrorKind::InvalidData)?;
        let cancelled = Arc::new(AtomicBool::new(false));
        let snapshot = adapter.snapshot_for(snapshot);
        let job = Box::new(Job {
            clock,
            snapshot: snapshot.clone(),
            adapter,
            slot,
            stop: cancelled.clone(),
        });
        {
            let mut mailbox = self
                .shared
                .slot
                .try_lock()
                .map_err(|_| std::io::ErrorKind::WouldBlock)?;
            if !matches!(*mailbox, Mailbox::Idle) {
                return Err(std::io::ErrorKind::WouldBlock.into());
            }
            *mailbox = Mailbox::Request(job);
        }
        unsafe { SetEvent(HANDLE(self.shared.request.as_raw_handle())) }
            .map_err(std::io::Error::other)?;
        Ok(Flight {
            clock,
            snapshot,
            expires,
            slot,
            cancelled,
            shared: self.shared.clone(),
            ready: None,
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        *self.shared.slot.lock().unwrap() = Mailbox::Stop;
        let _ = unsafe { SetEvent(HANDLE(self.shared.request.as_raw_handle())) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(super) struct Flight {
    pub clock: Clock,
    snapshot: Arc<Snapshot>,
    pub expires: Instant,
    pub slot: Slot,
    cancelled: Arc<AtomicBool>,
    shared: Arc<Shared>,
    ready: Option<Returned>,
}
impl Flight {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
    pub fn matches(&self, clock: Option<Clock>, revision: Revision) -> bool {
        !self.cancelled.load(Ordering::Acquire)
            && clock == Some(self.clock)
            && revision == self.snapshot.revision
    }
    pub fn keep_history(&self, s: &Snapshot, now: Instant) -> bool {
        now < self.expires
            && self.snapshot.revision < s.revision
            && Adapter::compatible(&self.snapshot, s)
    }
    pub fn done(&mut self) -> bool {
        if self.ready.is_none() {
            let Ok(mut slot) = self.shared.slot.try_lock() else {
                return false;
            };
            if matches!(*slot, Mailbox::Complete(_)) {
                if let Mailbox::Complete(result) = std::mem::replace(&mut *slot, Mailbox::Idle) {
                    self.ready = Some(result);
                }
            }
        }
        self.ready.is_some()
    }
    pub fn accepts(&self, clock: Option<Clock>, s: &Snapshot, now: Instant) -> bool {
        let c = self.clock;
        self.matches(clock, s.revision)
            && now < self.expires
            && self.ready.as_ref().is_some_and(|v| {
                v.sample.is_some()
                    && v.adapter.valid_frame(s)
                    && v.adapter.continuity(s, c.lease, c.target, c.grant, now)
            })
    }
    pub fn collect(&mut self, adapter: &mut Adapter) -> Option<Readings> {
        let result = self.ready.take()?;
        *adapter = result.adapter;
        result.sample
    }
    // Reclaim only the reader. The old measurement and board grant cannot
    // become the new page's result; install must validate the next plan.
    pub fn recover(&mut self, adapter: &mut Adapter, s: &Snapshot, now: Instant) -> bool {
        let c = self.clock;
        if !self
            .ready
            .as_ref()
            .is_some_and(|r| r.adapter.continuity(s, c.lease, c.target, c.grant, now))
        {
            return false;
        }
        let _ = self.collect(adapter);
        true
    }
}
#[test]
fn first_read_is_exclusive_cancellable_and_bound_to_original_clock() {
    use openme_protocol::{BoardFrame, SessionGeneration};
    use std::sync::atomic::AtomicU8;
    static GATE_STATE: AtomicU8 = AtomicU8::new(0);
    fn delayed() -> Option<(u64, bool)> {
        GATE_STATE.store(1, Ordering::Release);
        let start = Instant::now();
        while GATE_STATE.load(Ordering::Acquire) == 1 && start.elapsed() < Duration::from_secs(3) {
            std::thread::yield_now();
        }
        Some((42, false))
    }
    let l = OperationLease {
        generation: SessionGeneration(1),
        serial: 1,
    };
    let core = openme_core_domain::SimHost::isolated(0, l).unwrap();
    let s = core.current();
    let grant = s.permission(Target::Full, Demand(Demand::GPU_METRICS), 1);
    let plan = SamplingPlan {
        id: 1,
        previous: None,
        target: Target::Full,
        fields: grant.fields,
        profile: s.profile,
        revision: s.revision,
    };
    let c = Clock {
        lease: l,
        target: Target::Full,
        profile: s.profile,
        running_gpu: s.prefs.running_gpu,
        gpu_epoch: s.switching.epoch,
        fans: s.fans,
        factory_mode: None,
        grant,
    };
    let mut sampler = MockSampler::default();
    sampler
        .adapter
        .install(
            s,
            l,
            plan,
            BoardFrame::project(s, grant, Default::default()),
            Instant::now(),
        )
        .unwrap();
    sampler.adapter.mock_gate(delayed);
    let slot = Slot {
        cadence: Cadence::next(None, Instant::now(), true).unwrap().0,
        advance: 0,
        tick: 0,
        first: true,
        fresh_board: true,
    };
    sampler.launch(c, s, slot).unwrap();
    assert_eq!(
        sampler.launch(c, s, slot).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    let mut f = sampler.flight.take().unwrap();
    let begin = Instant::now();
    while GATE_STATE.load(Ordering::Acquire) == 0 && begin.elapsed() < Duration::from_secs(2) {
        std::thread::yield_now();
    }
    assert_eq!(GATE_STATE.load(Ordering::Acquire), 1);
    assert!(!f.done() && f.matches(Some(c), s.revision));
    assert!(!f.matches(None, s.revision) && !f.matches(Some(c), Revision(s.revision.0 + 1)));
    for other in [
        Clock {
            target: Target::Mini,
            ..c
        },
        Clock {
            gpu_epoch: c.gpu_epoch + 1,
            ..c
        },
        Clock {
            lease: OperationLease { serial: 2, ..l },
            ..c
        },
        Clock {
            lease: OperationLease {
                generation: SessionGeneration(2),
                ..l
            },
            ..c
        },
        Clock {
            grant: PlanAck { id: 2, ..grant },
            ..c
        },
        Clock {
            grant: PlanAck {
                allow_gpu: false,
                ..grant
            },
            ..c
        },
    ] {
        assert!(!f.matches(Some(other), s.revision));
    }
    f.cancel();
    GATE_STATE.store(2, Ordering::Release);
    let wait = Instant::now();
    while !f.done() {
        assert!(wait.elapsed() < Duration::from_secs(3));
        std::thread::yield_now();
    }
    assert!(!f.matches(Some(c), s.revision) && f.collect(&mut sampler.adapter).is_none());
    assert_eq!(sampler.adapter.expires_at(), Some(f.expires));
    sampler.shutdown();
    assert!(sampler.worker.is_none() && sampler.flight.is_none());
    assert!(sampler.adapter.expired(Instant::now()));
}
impl Drop for Flight {
    fn drop(&mut self) {
        self.cancel();
    }
}

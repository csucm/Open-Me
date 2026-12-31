//! Candidate-only, best-effort journal. No free text, identifiers or request
//! payloads. The queue lock never spans filesystem or device I/O.
use hardware_adapter::board::clocks::{Reason, Trace};
use local_files::{dispose, invalid, open, optional, pin, rename};
use openme_core_domain::resident::PowerEvent;
use openme_protocol::{diagnostics::ExitTrace, Command, Outcome};
use serde::{Deserialize, Serialize};
use std::{cell::Cell, rc::Rc};
use std::{
    collections::VecDeque,
    fs::{self, File},
    io,
    os::windows::fs::FileExt,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

const FILE_LIMIT: u64 = 1_048_576;
const LINE_LIMIT: usize = 2048;
const WINDOW: Duration = Duration::from_secs(2);
const CAPACITY: usize = 32;
const NAMES: [&str; 4] = [
    "hardware-audit.jsonl",
    "hardware-audit.jsonl.1",
    "hardware-audit.jsonl.2",
    "hardware-audit.jsonl.3",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ModeGap {
    Incomplete,
    LegacyUnreadable,
    LegacyConflict,
    ConflictingFlags {
        latched: bool,
        custom: bool,
        ramp: bool,
        index: u8,
        clamp: u8,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Op {
    Boot,
    DeclarativePanel,
    KeyboardSingleZone,
    KeyboardWhite,
    KeyboardFnLock,
    KeyboardIteFourZone,
    KeyboardItePerKey,
    KeyboardBusUnknown,
    FactoryProfile,
    BootFailure(u8),
    ModeUnknown { standard: bool, cause: ModeGap },
    ModeRecovery { live: Option<usize> },
    ModeListener,
    FanDetection,
    GpuDetection,
    Exit(ExitTrace),
    Shutdown,
    Attach,
    Disconnect,
    Panel,
    Sleep,
    SleepOffice,
    Resume,
    ResumeMode,
    Plug,
    Unplug,
    Topology,
    ChargeSync,
    Battery,
    Mode,
    Gpu,
    ReadGpu,
    Brightness,
    BeginRefresh,
    ConfirmRefresh,
    RestoreRefresh,
    LowRefresh,
    Lighting,
    Toggle,
    TuningRead,
    GpuEditor,
    GpuPowerApply,
    ClockApply,
    ClockRestore,
    TuningManage,
    Tuning,
    TuneSeed,
    TuneMode,
    TuneFans,
    TuneCpu,
    TuneThermal,
    TuneRamp,
    TuneGpu,
    TuneTrigger,
    TuneVerify,
    CoolingRecovery,
    Power,
    PlanRepair,
    Color,
    IccRead,
    IccSelect,
    IccImport,
    IccRestore,
    Acm,
    Settings,
}

impl Op {
    pub(crate) fn command(command: &Command) -> Self {
        use Command::*;
        match command {
            Panel {
                action: openme_protocol::PanelAction::ReadMux,
                ..
            } => Self::ReadGpu,
            Panel {
                action: openme_protocol::PanelAction::SetMux(_),
                ..
            } => Self::Gpu,
            Panel {
                action:
                    openme_protocol::PanelAction::Cooling(_) | openme_protocol::PanelAction::FnLock(_),
                ..
            } => Self::Toggle,
            Panel { .. } => Self::Lighting,
            Battery(_) => Self::Battery,
            Mode(_) | PrepareCustomTurbo | TurboSubmode { .. } => Self::Mode,
            Gpu { .. } | SetIgpuUnlock(_) => Self::Gpu,
            ReadGpu => Self::ReadGpu,
            Brightness(_) => Self::Brightness,
            BeginRefresh { .. } => Self::BeginRefresh,
            ConfirmRefresh { .. } => Self::ConfirmRefresh,
            RestoreRefresh { .. } => Self::RestoreRefresh,
            LowRefresh(_) => Self::LowRefresh,
            Lighting(_) | White(_) | Zone(..) | RgbLevel(_) | Swatch(_) | CustomRgb(_) => {
                Self::Lighting
            }
            Toggle(_) => Self::Toggle,
            ReadTuning | ReadTuningAuto => Self::TuningRead,
            Manage { .. } => Self::TuningManage,
            ApplyTuning(_) | ApplyCpuFans { .. } => Self::Tuning,
            Power(_) => Self::Power,
            ReadIcc => Self::IccRead,
            SelectIcc(_) => Self::IccSelect,
            ImportIcc { .. } => Self::IccImport,
            RestoreIcc => Self::IccRestore,
            SetAcm(_) => Self::Acm,
            Color(_)
            | Filter(_)
            | SelectColor(_)
            | Calibrate { .. }
            | ImportColor { .. }
            | Preference(openme_protocol::Preference::RestoreFilter)
            | ResetColor(_) => Self::Color,
            _ => Self::Settings,
        }
    }

    pub(crate) fn power(event: Option<PowerEvent>) -> Self {
        match event {
            Some(PowerEvent::Sleep) => Self::Sleep,
            Some(PowerEvent::Resume) => Self::Resume,
            Some(PowerEvent::Plug) => Self::Plug,
            Some(PowerEvent::Unplug) => Self::Unplug,
            None => Self::Topology,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    Ok,
    PeerDisconnect,
    Fatal,
    Applied,
    Confirmed,
    Cached,
    ReadOnly,
    Skipped,
    Sent,
    Rejected,
    Busy,
    Unknown,
    Detached,
    TrialStarted,
    Saved,
    SaveFailed,
}
impl From<Outcome> for Status {
    fn from(value: Outcome) -> Self {
        match value {
            Outcome::Applied => Self::Applied,
            Outcome::ReadbackConfirmed => Self::Confirmed,
            Outcome::CommandSent => Self::Sent,
            Outcome::Rejected => Self::Rejected,
            Outcome::Busy => Self::Busy,
            Outcome::Unknown => Self::Unknown,
            Outcome::Detached => Self::Detached,
            Outcome::TrialStarted => Self::TrialStarted,
            Outcome::ConfigurationSaved => Self::Saved,
            Outcome::ConfigurationSaveFailed => Self::SaveFailed,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    seq: u64,
    rel_ms: u64,
    op: Op,
    outcome: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    clocks: Option<Trace>,
    // Zero denotes the original. A summary accounts for additional events only.
    suppressed: u64,
    dropped: u64,
}

impl Record {
    fn encode(&self) -> io::Result<Vec<u8>> {
        let mut bytes = serde_json::to_vec(self)?;
        if bytes.len() >= LINE_LIMIT || bytes.iter().any(|c| matches!(c, b'\n' | b'\r' | 0)) {
            return Err(invalid());
        }
        bytes.push(b'\n');
        Ok(bytes)
    }
}

struct Directory {
    path: PathBuf,
    _pins: Vec<File>,
}

impl Directory {
    fn create(root: &Path) -> io::Result<Self> {
        // Keep the ancestry pinned even if a final write outlives the owner.
        let mut pins = Vec::new();
        for ancestor in root.ancestors().collect::<Vec<_>>().into_iter().rev() {
            pins.push(pin(ancestor)?);
        }
        let path = root.join("audit");
        match fs::create_dir(&path) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        pins.push(pin(&path)?);
        Ok(Self { path, _pins: pins })
    }

    // Only the final checkpoint or its immediately consecutive Shutdown can
    // describe the last run. Never search past a later boot or a torn tail.
    fn previous_exit(&self) -> Option<ExitTrace> {
        let file = optional(&self.path.join(NAMES[0]), 0x8000_0000).ok()??;
        let len = file.metadata().ok()?.len();
        if !(1..=FILE_LIMIT).contains(&len) {
            return None;
        }
        let mut buf = [0; 2 * LINE_LIMIT + 1];
        let n = buf.len().min(len as usize);
        if file.seek_read(&mut buf[..n], len - n as u64).ok()? != n || buf[n - 1] != b'\n' {
            return None;
        }
        let mut lines = buf[..n - 1].rsplit(|&b| b == b'\n');
        let mut take = || {
            let line = lines.next()?;
            if line.len() >= LINE_LIMIT {
                return None;
            }
            serde_json::from_slice::<Record>(line).ok()
        };
        let last = take()?;
        let ended = last.op == Op::Shutdown;
        let row = if ended {
            let row = take()?;
            if row.seq.checked_add(1) != Some(last.seq)
                || row.rel_ms > last.rel_ms
                || last.dropped != 0
            {
                return None;
            }
            row
        } else {
            last
        };
        let Op::Exit(mut trace) = row.op else {
            return None;
        };
        if row.seq == 0 || row.suppressed != 0 || row.clocks.is_some() {
            return None;
        }
        trace.shutdown_recorded = ended;
        Some(trace)
    }
    fn check_tail(file: &File, len: u64) -> io::Result<()> {
        if len == 0 {
            return Ok(());
        }
        let mut buf = [0; LINE_LIMIT];
        let n = len.min(LINE_LIMIT as u64) as usize;
        if file.seek_read(&mut buf[..n], len - n as u64)? != n || buf[n - 1] != b'\n' {
            return Err(invalid());
        }
        let tail = buf[..n - 1]
            .rsplit(|&c| c == b'\n')
            .next()
            .ok_or_else(invalid)?;
        serde_json::from_slice::<Record>(tail).map_err(|_| invalid())?;
        Ok(())
    }

    fn append(&self, line: &[u8], limit: u64) -> io::Result<()> {
        self.append_with(line, limit, FileExt::seek_write)
    }

    fn append_with(
        &self,
        line: &[u8],
        limit: u64,
        write: impl FnOnce(&File, &[u8], u64) -> io::Result<usize>,
    ) -> io::Result<()> {
        const ACCESS: u32 = 0x8000_0000 | 0x4000_0000 | 0x0001_0000; // read/write/delete
        if line.len() as u64 > limit {
            return Err(invalid());
        }
        let paths = NAMES.map(|name| self.path.join(name));
        // Even when not rotating, reject a poisoned backup before any mutation.
        let mut files = [None, None, None, None];
        let mut offset = 0;
        for (i, path) in paths.iter().enumerate() {
            if let Some(file) = optional(path, ACCESS)? {
                let len = file.metadata()?.len();
                if len > limit {
                    return Err(invalid());
                }
                if i == 0 {
                    Self::check_tail(&file, len)?;
                    offset = len;
                }
                files[i] = Some(file);
            }
        }
        if offset + line.len() as u64 > limit {
            if let Some(old) = files[3].take() {
                dispose(&old)?;
            }
            for i in (0..3).rev() {
                if let Some(file) = files[i].take() {
                    rename(&file, &paths[i + 1], false)?;
                }
            }
            offset = 0;
        }
        let active = match files[0].take() {
            Some(file) => file,
            None => open(&paths[0], ACCESS, true)?,
        };
        // Roll back only our own partial append, on the same exclusive handle.
        // If even rollback fails, check_tail will reject a torn final line.
        let error = match write(&active, line, offset) {
            Ok(n) if n == line.len() => return Ok(()),
            Ok(_) => io::ErrorKind::WriteZero.into(),
            Err(e) => e,
        };
        let _ = active.set_len(offset);
        Err(error)
    }
}

struct Sink {
    root: PathBuf,
    dir: Option<Directory>,
    limit: u64,
    #[cfg(test)]
    fault: Option<i32>,
}
impl Sink {
    fn write(&mut self, record: &Record) -> io::Result<()> {
        #[cfg(test)]
        if let Some(code) = self.fault {
            return Err(io::Error::from_raw_os_error(code));
        }
        if self.dir.is_none() {
            self.dir = Some(Directory::create(&self.root)?);
        }
        self.dir
            .as_ref()
            .ok_or_else(invalid)?
            .append(&record.encode()?, self.limit)
    }
}

#[derive(Default)]
struct Queue {
    pending: VecDeque<Record>,
    recent: VecDeque<openme_protocol::diagnostics::Event>,
    total_dropped: u64,
    // Owned exclusively by the short-lived writer while a burst is in progress.
    idle: Option<Sink>,
    running: bool,
    dropped: u64,
    retry: Option<Instant>,
}
impl Queue {
    fn fail(&mut self, lost: u64) {
        let before = self.dropped;
        self.dropped = self.dropped.saturating_add(lost);
        for r in self.pending.drain(..) {
            self.dropped = self.dropped.saturating_add(r.suppressed.max(1));
        }
        self.retry = Some(Instant::now() + WINDOW);
        self.total_dropped = self.total_dropped.saturating_add(self.dropped - before);
        self.running = false;
    }
}
#[derive(Default)]
struct Writer {
    queue: Mutex<Queue>,
    finished: Condvar,
}
impl Writer {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn submit(self: &Arc<Self>, record: Record, now: Instant) {
        let mut q = self.lock();
        crate::diagnostics::remember(
            &mut q.recent,
            crate::diagnostics::event(record.rel_ms, record.op, record.outcome, record.suppressed),
        );
        if q.retry.is_some_and(|at| now < at) || q.pending.len() >= CAPACITY {
            q.dropped = q.dropped.saturating_add(record.suppressed.max(1));
            q.total_dropped = q.total_dropped.saturating_add(record.suppressed.max(1));
            return;
        }
        q.pending.push_back(record);
        if q.running {
            return;
        }
        q.running = true;
        drop(q);
        let writer = self.clone();
        if std::thread::Builder::new()
            .spawn(move || writer.drain())
            .is_err()
        {
            self.lock().fail(0);
            self.finished.notify_all();
        }
    }
    fn drain(&self) {
        let mut guard = self.lock();
        let Some(mut sink) = guard.idle.take() else {
            guard.fail(0);
            self.finished.notify_all();
            return;
        };
        drop(guard);
        loop {
            let mut q = self.lock();
            let Some(mut record) = q.pending.pop_front() else {
                q.idle = Some(sink);
                q.running = false;
                break;
            };
            record.dropped = std::mem::take(&mut q.dropped);
            drop(q);
            if sink.write(&record).is_err() {
                let mut q = self.lock();
                q.idle = Some(sink);
                // Previously accounted losses still need to reach the next disk record.
                q.dropped = q.dropped.saturating_add(record.dropped);
                q.fail(record.suppressed.max(1));
                break;
            }
        }
        self.finished.notify_all();
    }
    fn finish(&self, timeout: Duration) {
        let _wait = self
            .finished
            .wait_timeout_while(self.lock(), timeout, |q| q.running);
    }
}

struct Window {
    key: (Op, Status),
    until: Instant,
    count: u64,
}
pub(crate) struct Audit {
    pub(crate) previous_exit: Option<ExitTrace>,
    pub(crate) native: Rc<std::cell::RefCell<openme_protocol::diagnostics::NativeReport>>,
    pub(crate) turbo: Rc<std::cell::RefCell<Option<openme_protocol::diagnostics::TurboReport>>>,
    pub(crate) machine: openme_protocol::diagnostics::Machine,
    pub(crate) unrecognized:
        Rc<std::cell::RefCell<Option<openme_protocol::diagnostics::UnrecognizedMode>>>,
    pub(crate) factory: Rc<std::cell::RefCell<Option<openme_protocol::diagnostics::FactoryReport>>>,
    writer: Arc<Writer>,
    start: Instant,
    seq: Rc<Cell<u64>>,
    last: Option<Window>,
}
impl Audit {
    pub(crate) fn new(root: &Path) -> Self {
        let writer = Arc::new(Writer::default());
        let dir = Directory::create(root).ok();
        let previous_exit = dir.as_ref().and_then(Directory::previous_exit);
        writer.lock().idle = Some(Sink {
            root: root.to_owned(),
            dir,
            limit: FILE_LIMIT,
            #[cfg(test)]
            fault: None,
        });
        Self {
            writer,
            previous_exit,
            machine: Default::default(),
            native: Default::default(),
            factory: Default::default(),
            turbo: Default::default(),
            unrecognized: Default::default(),
            start: Instant::now(),
            seq: Default::default(),
            last: None,
        }
    }
    pub(crate) fn recent(&self) -> (Vec<openme_protocol::diagnostics::Event>, u64) {
        let q = self.writer.lock();
        (q.recent.iter().copied().collect(), q.total_dropped)
    }
    fn send(&mut self, now: Instant, (op, outcome): (Op, Status), suppressed: u64) {
        Self::submit(
            &self.writer,
            &self.seq,
            self.start,
            now,
            (op, outcome),
            suppressed,
            None,
        );
    }
    // The board emits one bounded record per phase, including compensations
    // and preflight failures. Never coalesce different numeric readings.
    pub(crate) fn clock_recorder(&self) -> Box<dyn Fn(Trace)> {
        let (writer, seq, start) = (self.writer.clone(), self.seq.clone(), self.start);
        Box::new(move |trace| {
            let op = if trace.restoring {
                Op::ClockRestore
            } else {
                Op::ClockApply
            };
            let outcome = match trace.reason {
                Reason::Confirmed | Reason::AlreadyOriginal => Status::Confirmed,
                _ if !trace.restoring && !trace.attempted.contains(&true) => Status::Rejected,
                _ => Status::Unknown,
            };
            Self::submit(
                &writer,
                &seq,
                start,
                Instant::now(),
                (op, outcome),
                0,
                Some(trace),
            );
        })
    }
    fn submit(
        writer: &Arc<Writer>,
        seq: &Cell<u64>,
        start: Instant,
        now: Instant,
        (op, outcome): (Op, Status),
        suppressed: u64,
        clocks: Option<Trace>,
    ) {
        seq.set(seq.get().saturating_add(1));
        writer.submit(
            Record {
                seq: seq.get(),
                clocks,
                rel_ms: now
                    .saturating_duration_since(start)
                    .as_millis()
                    .min(u64::MAX as u128) as u64,
                op,
                outcome,
                suppressed,
                dropped: 0,
            },
            now,
        );
    }
    pub(crate) fn record(&mut self, op: Op, outcome: Status) {
        self.at(Instant::now(), (op, outcome));
    }
    fn at(&mut self, now: Instant, key: (Op, Status)) {
        if let Some(w) = self.last.as_mut() {
            if now < w.until && w.key == key {
                w.count = w.count.saturating_add(1);
                return;
            }
        }
        self.flush(now);
        self.send(now, key, 0);
        self.last = Some(Window {
            key,
            until: now + WINDOW,
            count: 0,
        });
    }
    fn flush(&mut self, now: Instant) {
        if let Some(w) = self.last.take().filter(|w| w.count > 0) {
            self.send(now, w.key, w.count);
        }
    }
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.last.as_ref().filter(|w| w.count > 0).map(|w| w.until)
    }
    pub(crate) fn expire(&mut self, now: Instant) {
        if self.deadline().is_some_and(|at| at <= now) {
            self.flush(now);
        }
    }
}
impl Drop for Audit {
    fn drop(&mut self) {
        self.flush(Instant::now());
        // Only on teardown, after revocation. A stalled disk cannot hold exit.
        self.writer.finish(Duration::from_millis(200));
    }
}

#[cfg(test)]
pub(crate) mod tests;

//! Installed helper only. Paths, URLs and handoff capabilities never cross the UI boundary.
#[path = "../../../../installer/updater/src/wire.rs"]
mod wire;
use openme_protocol::{
    Community, CommunityOp as Op, CommunityPhase as Phase, UpdateError as Error,
};
use std::{
    io::{self, BufReader},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};
use wire::{Control, Event, Failure};

struct Job {
    child: Child,
    events: Receiver<Event>,
    deadline: Instant,
    previous: Community,
}
#[derive(Default, Debug, PartialEq)]
enum Gate {
    #[default]
    Closed,
    Verified(u64, Instant),
    Preparing,
    Ready(u64),
    Stopping(u64),
}
#[derive(Default)]
pub(super) struct Manager {
    state: Community,
    job: Option<Job>,
    gate: Gate,
    prompted: String,
}
fn helper() -> openme_ipc::Result<(Command, std::fs::File)> {
    let root = openme_ipc::installation()?;
    let path = root.join("OpenMe.Update.exe");
    let pin = local_files::pin_read(&path)?;
    let mut cmd = Command::new(path);
    cmd.current_dir(root)
        .creation_flags(0x08000000)
        .stderr(Stdio::null());
    Ok((cmd, pin))
}
fn valid(key: &str, notes: &str, size: u64) -> bool {
    let Some((v, h)) = key.split_once('-') else {
        return false;
    };
    wire::version(v).is_some()
        && h.len() == 64
        && h.bytes().all(|b| b.is_ascii_hexdigit())
        && (1..=wire::MAX_SIZE).contains(&size)
        && notes.len() <= wire::NOTES
        && !notes.chars().any(|c| c.is_control() && c != '\n')
}
fn error(f: Failure) -> Error {
    match f {
        Failure::Network => Error::Network,
        Failure::Catalog => Error::Catalog,
        Failure::Changed => Error::Changed,
        Failure::Integrity => Error::Integrity,
        Failure::Storage => Error::Storage,
        Failure::Identity => Error::Identity,
        Failure::Timeout => Error::Timeout,
        Failure::Exit => Error::Exit,
        Failure::Launch => Error::Launch,
        Failure::Protocol | Failure::Cancelled => Error::Protocol,
    }
}
impl Manager {
    pub(super) fn phase(&self) -> Phase {
        self.state.phase
    }
    pub(super) fn yield_to_resume(&mut self) {
        if self.phase() == Phase::Preparing {
            self.fail(Error::Busy);
        }
    }
    pub(super) fn active_job(&self) -> bool {
        self.job.is_some()
    }
    pub(super) fn wait_ms(&self) -> u32 {
        if self.job.is_some() {
            200
        } else {
            u32::MAX
        }
    }
    fn begin(&mut self, arg: &str, phase: Phase) -> openme_ipc::Result<()> {
        let (mut cmd, _pin) = helper()?;
        cmd.arg(arg);
        match phase {
            Phase::Downloading => {
                cmd.arg(&self.state.key)
                    .arg(self.state.size.to_string())
                    .arg(std::process::id().to_string());
            }
            Phase::Saving => {
                cmd.arg(self.state.version());
            }
            _ => (),
        }
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let mut pipe = BufReader::new(child.stdout.take().ok_or("missing updater output")?);
        let (tx, events) = mpsc::sync_channel(32);
        std::thread::Builder::new().spawn(move || {
            while let Ok(Some(event)) = wire::receive(&mut pipe) {
                if tx.send(event).is_err() {
                    break;
                }
            }
        })?;
        self.job = Some(Job {
            child,
            events,
            previous: self.state.clone(),
            deadline: Instant::now()
                + Duration::from_secs(if phase == Phase::Downloading {
                    1300
                } else {
                    50
                }),
        });
        if phase == Phase::Checking {
            self.state = Community {
                manual: arg == "--check",
                sequence: self.state.sequence.wrapping_add(1),
                ..Default::default()
            };
        }
        self.gate = Gate::Closed;
        self.state.error = None;
        self.state.percent = 0;
        self.state.downloaded = 0;
        self.state.phase = phase;
        Ok(())
    }
    fn fail(&mut self, e: Error) {
        self.gate = Gate::Closed;
        self.job.take(); // EOF revokes consent; no process termination or blocking wait.
        if self.state.phase == Phase::Cancelling {
            self.state.phase = Phase::Cancelled;
            self.state.error = None;
            return;
        }
        if e == Error::Changed {
            self.state.key.clear();
            self.state.notes.clear()
        }
        self.state.phase = if self.state.key.is_empty() {
            Phase::Failed
        } else {
            Phase::Retry
        };
        self.state.error = Some(e)
    }
    pub(super) fn request(&mut self, op: Op) -> Community {
        match op {
            Op::Repository | Op::Releases => {
                if let Ok((mut cmd, _pin)) = helper() {
                    let _ = cmd
                        .arg(if op == Op::Repository {
                            "--repository"
                        } else {
                            "--releases"
                        })
                        .spawn();
                }
            }
            Op::Cancel if matches!(self.state.phase, Phase::Downloading | Phase::Preparing) => {
                self.gate = Gate::Closed;
                if let Some(job) = &mut self.job {
                    drop(job.child.stdin.take());
                    job.deadline = Instant::now() + Duration::from_secs(15);
                    self.state.phase = Phase::Cancelling;
                    self.state.error = None;
                }
            }
            Op::Poll | Op::Cancel => (),
            Op::Check if self.state.phase == Phase::Checking => self.state.manual = true,
            _ if self.job.is_some() => (),
            Op::Check | Op::Wake => {
                let manual = op == Op::Check;
                if self
                    .begin(if manual { "--check" } else { "--auto" }, Phase::Checking)
                    .is_err()
                {
                    self.state = Community {
                        manual,
                        sequence: self.state.sequence.wrapping_add(1),
                        ..Default::default()
                    };
                    self.fail(Error::Identity)
                }
            }
            Op::Download(key) | Op::Skip(key)
                if key != self.state.key
                    || key.is_empty()
                    || !matches!(
                        self.state.phase,
                        Phase::Available | Phase::Retry | Phase::Cancelled
                    ) =>
            {
                ()
            }
            Op::Skip(_) => {
                if self.begin("--skip", Phase::Saving).is_err() {
                    self.fail(Error::Storage)
                }
            }
            Op::Download(_) => {
                if self.begin("--download", Phase::Downloading).is_err() {
                    self.fail(Error::Protocol)
                }
            }
        }
        self.state.clone()
    }
    fn accept(&mut self, event: Event, now: Instant) {
        match (self.state.phase, event) {
            (Phase::Cancelling, _) => (),
            (_, Event::Failed(e)) => self.fail(error(e)),
            (Phase::Checking, Event::Skipped) => {
                let manual = self.state.manual;
                if let Some(j) = self.job.take() {
                    self.state = j.previous
                }
                if manual {
                    // An automatic stamp hit must not consume a concurrent manual request.
                    self.request(Op::Check);
                } else {
                    self.state.manual = false;
                    self.state.silent = true;
                }
            }
            (Phase::Checking, Event::Latest) => {
                self.state.phase = Phase::Latest;
                self.job.take();
            }
            (
                Phase::Checking,
                Event::Available {
                    key,
                    size,
                    notes,
                    truncated,
                    skipped,
                },
            ) if valid(&key, &notes, size) => {
                let auto = !self.state.manual;
                self.state.silent = auto && (skipped || self.prompted == key);
                if !self.state.silent {
                    self.prompted = key.clone()
                }
                {
                    self.state.phase = Phase::Available;
                    self.state.notes = notes;
                    self.state.notes_truncated = truncated;
                    self.state.key = key;
                    self.state.size = size;
                    self.state.skipped = skipped;
                }
                self.job.take();
            }
            (Phase::Saving, Event::Saved) => {
                self.state.silent = true;
                self.state.skipped = true;
                self.state.phase = Phase::Available;
                self.job.take();
            }
            (Phase::Downloading, Event::Progress(n))
                if n <= self.state.size && self.state.size > 0 =>
            {
                self.state.downloaded = n;
                self.state.percent = (n * 100 / self.state.size).min(99) as u8;
            }
            (Phase::Downloading, Event::Verified(n)) if n != 0 => {
                self.state.phase = Phase::Preparing;
                self.state.downloaded = self.state.size;
                self.state.percent = 100;
                self.gate = Gate::Verified(n, now + Duration::from_millis(900));
                if let Some(j) = &mut self.job {
                    j.deadline = now + Duration::from_secs(105)
                }
            }
            (Phase::Preparing, Event::Ready(n)) if self.gate == Gate::Preparing && n != 0 => {
                self.gate = Gate::Ready(n)
            }
            _ => self.fail(Error::Protocol),
        }
    }
    // Only the resident's serialized event loop can cross this gate. Recheck
    // outstanding writes after the reply, then return Stop without dispatching new work.
    pub(super) fn poll(&mut self, blocked: bool) -> bool {
        while let Some(job) = &mut self.job {
            let now = Instant::now();
            if now >= job.deadline {
                self.fail(Error::Timeout);
                return false;
            }
            match job.events.try_recv() {
                Ok(event) => self.accept(event, now),
                Err(TryRecvError::Disconnected) => {
                    self.fail(Error::Protocol);
                    return false;
                }
                Err(TryRecvError::Empty) => {
                    if self.state.phase != Phase::Preparing {
                        return false;
                    }
                    // Reserve time for the normal drain before granting an irreversible stop.
                    if job.deadline.saturating_duration_since(now) < Duration::from_secs(25) {
                        self.fail(Error::Timeout);
                        return false;
                    }
                    if !matches!(job.child.try_wait(), Ok(None)) {
                        self.fail(Error::Protocol);
                        return false;
                    }
                    self.state.error = blocked.then_some(Error::Busy);
                    if blocked {
                        return false;
                    }
                    match self.gate {
                        Gate::Verified(n, earliest) if now >= earliest => {
                            if !job
                                .child
                                .stdin
                                .as_mut()
                                .is_some_and(|w| wire::send(w, &Control::Prepare(n)).is_ok())
                            {
                                self.fail(Error::Protocol);
                                return false;
                            }
                            self.gate = Gate::Preparing;
                        }
                        Gate::Ready(n) => {
                            self.gate = Gate::Stopping(n);
                            self.state.phase = Phase::Verified;
                            return true;
                        }
                        _ => (),
                    }
                    break;
                }
            }
        }
        false
    }
    pub(super) fn commit(&mut self) -> io::Result<()> {
        if let Gate::Stopping(n) = std::mem::take(&mut self.gate) {
            let mut job = self.job.take().ok_or(io::ErrorKind::BrokenPipe)?;
            if Instant::now() >= job.deadline || job.child.try_wait()?.is_some() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let mut stdin = job.child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
            wire::send(&mut stdin, &Control::Commit(n))?;
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn available() -> Event {
        Event::Available {
            key: format!("0.7.7-{}", "A".repeat(64)),
            size: 100,
            notes: "说明\n详情".into(),
            truncated: false,
            skipped: false,
        }
    }
    #[test]
    fn update_limits_progress_and_cancel() {
        let mut m = Manager::default();
        let now = Instant::now();
        m.state.phase = Phase::Checking;
        m.accept(available(), now);
        assert_eq!(
            m.request(Op::Download("stale".into())).phase,
            Phase::Available
        );
        m.state.phase = Phase::Downloading;
        m.accept(Event::Progress(100), now);
        assert_eq!(m.state.percent, 99);
        m.state.phase = Phase::Cancelling;
        m.accept(Event::Verified(1), now);
        assert_eq!(m.gate, Gate::Closed);
        m.state.phase = Phase::Downloading;
        m.accept(Event::Verified(1), now);
        assert_eq!(m.state.phase, Phase::Preparing);
        m.accept(Event::Ready(2), now);
        assert_eq!(m.state.phase, Phase::Retry);
        assert!(!m.poll(false));
        assert!(m.commit().is_ok());
    }
    #[test]
    fn auto_once_manual_always() {
        let mut m = Manager::default();
        let mut last = String::new();
        for (manual, phase) in [
            (false, Phase::Available),
            (false, Phase::Available),
            (true, Phase::Available),
        ] {
            m.state.phase = Phase::Checking;
            m.state.manual = manual;
            m.accept(available(), Instant::now());
            assert_eq!(m.phase(), phase);
            assert_eq!(m.state.silent, !manual && m.state.key == last);
            last = m.state.key.clone();
        }
        assert!(!valid("0.7.7-abc", "", 1));
    }

    // The stand-in is a hidden, harmless stdin reader. It has no installation or device access.
    fn waiting_job() -> (Manager, mpsc::SyncSender<Event>) {
        let cmd = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32")
            .join("cmd.exe");
        let child = Command::new(cmd)
            .args([
                "/d",
                "/q",
                "/c",
                "set /p ready= & set /p next= & set /p final= & exit /b 0",
            ])
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let (tx, events) = mpsc::sync_channel(8);
        let now = Instant::now();
        let mut m = Manager::default();
        m.state.phase = Phase::Checking;
        m.accept(available(), now);
        m.state.phase = Phase::Downloading;
        m.job = Some(Job {
            child,
            events,
            deadline: now + Duration::from_secs(90),
            previous: Community::default(),
        });
        m.accept(Event::Verified(1), now - Duration::from_secs(2));
        (m, tx)
    }
    #[test]
    fn queued_resume_revokes_ready_before_stop() {
        let (mut m, tx) = waiting_job();
        assert!(!m.poll(false));
        tx.send(Event::Ready(13)).unwrap();
        assert!(!m.poll(true));
        m.yield_to_resume();
        assert!(!m.poll(false));
        assert_eq!(m.phase(), Phase::Retry);
        assert_eq!(m.state.error, Some(Error::Busy));
        assert!(!m.active_job());
        assert_eq!(m.gate, Gate::Closed);
        assert!(!m.state.key.is_empty());
        assert!(m.commit().is_ok());
    }
    #[test]
    fn stop_needs_ready_live_unblocked_job_and_single_commit() {
        let (mut m, tx) = waiting_job();
        assert!(!m.poll(true));
        assert_eq!(m.state.error, Some(Error::Busy));
        assert!(!m.poll(false));
        assert_eq!(m.gate, Gate::Preparing);
        tx.send(Event::Ready(13)).unwrap();
        assert!(!m.poll(true));
        assert_eq!(m.gate, Gate::Ready(13));
        assert!(m.poll(false));
        assert_eq!(m.gate, Gate::Stopping(13));
        m.commit().unwrap();
        assert!(m.job.is_none());
        assert_eq!(m.gate, Gate::Closed);
        m.commit().unwrap();
    }
    #[test]
    fn no_stop_on_cancel_disconnect_timeout_duplicate_death_or_ordinary_close() {
        for case in 0..6 {
            let (mut m, tx) = waiting_job();
            assert!(!m.poll(false));
            tx.send(Event::Ready(13)).unwrap();
            match case {
                0 => {
                    m.request(Op::Cancel);
                    drop(tx);
                }
                1 => drop(tx),
                2 => m.job.as_mut().unwrap().deadline = Instant::now() + Duration::from_secs(3),
                3 => tx.send(Event::Ready(13)).unwrap(),
                4 => {
                    let j = m.job.as_mut().unwrap();
                    drop(j.child.stdin.take());
                    j.child.wait().unwrap();
                }
                _ => {
                    m.commit().unwrap();
                    assert_eq!(m.gate, Gate::Closed);
                    drop(tx);
                }
            }
            assert!(!m.poll(false));
            assert_eq!(m.gate, Gate::Closed);
            assert!(m.job.is_none());
            assert_eq!(
                m.phase(),
                if case == 0 {
                    Phase::Cancelled
                } else {
                    Phase::Retry
                }
            );
            if case == 2 {
                assert_eq!(m.state.error, Some(Error::Timeout));
            }
        }
    }
}

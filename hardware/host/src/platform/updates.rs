//! Fixed installed helper only. No shell, path or URL crosses the panel boundary.
use openme_protocol::{Community, CommunityOp as Op, CommunityPhase as Phase};
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

struct Job {
    child: Child,
    lines: Receiver<String>,
    deadline: Instant,
    previous: Community,
}
#[derive(Default)]
pub(super) struct Manager {
    state: Community,
    job: Option<Job>,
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
fn release(value: &str) -> Option<Community> {
    let (key, notes) = value.split_once(' ')?;
    let (v, h) = key.split_once('-')?;
    if !(3..=4).contains(&v.split('.').count())
        || !v.split('.').all(|p| p.parse::<u32>().is_ok())
        || h.len() != 64
        || !h.bytes().all(|b| b.is_ascii_hexdigit())
        || notes.len() > 16384
    {
        return None;
    }
    Some(Community {
        phase: Phase::Available,
        key: key.to_owned(),
        notes: notes.replace('\t', "\n"),
        percent: 0,
    })
}
impl Manager {
    pub(super) fn phase(&self) -> Phase {
        self.state.phase
    }
    fn begin(&mut self, arg: &str, download: bool) -> openme_ipc::Result<()> {
        let (mut cmd, _pin) = helper()?;
        cmd.arg(arg);
        if download {
            cmd.arg(&self.state.key).arg(std::process::id().to_string());
        }
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let pipe = child.stdout.take().ok_or("missing updater output")?;
        let (tx, lines) = mpsc::sync_channel(32);
        std::thread::Builder::new().spawn(move || {
            for line in BufReader::new(pipe.take(65536))
                .lines()
                .map_while(Result::ok)
            {
                if tx.send(line).is_err() {
                    break;
                }
            }
        })?;
        self.job = Some(Job {
            child,
            lines,
            previous: self.state.clone(),
            deadline: Instant::now() + Duration::from_secs(if download { 1300 } else { 50 }),
        });
        if !download {
            self.state = Community::default();
        } else {
            self.state.percent = 0;
        }
        self.state.phase = if download {
            Phase::Downloading
        } else {
            Phase::Checking
        };
        Ok(())
    }
    pub(super) fn active_job(&self) -> bool {
        self.job.is_some()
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
            Op::Cancel if self.state.phase == Phase::Downloading => {
                if let Some(job) = &mut self.job {
                    drop(job.child.stdin.take());
                    job.deadline = Instant::now() + Duration::from_secs(8);
                    self.state.phase = Phase::Cancelling;
                }
            }
            Op::Poll | Op::Cancel => (),
            _ if self.job.is_some() => (),
            Op::Wake | Op::Check => {
                if self
                    .begin(if op == Op::Wake { "--auto" } else { "--check" }, false)
                    .is_err()
                {
                    self.state = Community {
                        phase: Phase::Failed,
                        ..Default::default()
                    };
                }
            }
            Op::Download(key) => {
                if !key.is_empty()
                    && self.state.key == key
                    && matches!(
                        self.state.phase,
                        Phase::Available | Phase::Retry | Phase::Cancelled
                    )
                    && self.begin("--download", true).is_err()
                {
                    self.state.phase = Phase::Retry;
                }
            }
        }
        self.state.clone()
    }
    fn accept(&mut self, line: &str) {
        match self.state.phase {
            Phase::Checking => {
                if line == "latest" {
                    self.state.phase = Phase::Latest
                } else if line == "skipped" {
                    self.state = self.job.as_ref().unwrap().previous.clone()
                } else if let Some(view) = line.strip_prefix("available ").and_then(release) {
                    self.state = view
                }
            }
            Phase::Downloading => {
                if line == "verified" {
                    self.state.phase = Phase::Verified
                } else if line == "changed" {
                    self.state = Community {
                        phase: Phase::Failed,
                        ..Default::default()
                    }
                } else if let Some(n) = line
                    .strip_prefix("progress ")
                    .and_then(|v| v.parse::<u8>().ok())
                    .filter(|&n| n <= 100)
                {
                    self.state.percent = n;
                }
            }
            _ => (),
        }
    }
    pub(super) fn wait_ms(&self) -> u32 {
        if self.job.is_some() {
            200
        } else {
            u32::MAX
        }
    }
    pub(super) fn poll(&mut self) -> bool {
        while let Some(job) = &self.job {
            if self.state.phase == Phase::Verified {
                return true;
            }
            match job.lines.try_recv() {
                Ok(line) => self.accept(&line),
                Err(TryRecvError::Empty) if Instant::now() < job.deadline => break,
                Err(_) => {
                    let mut job = self.job.take().unwrap();
                    if !matches!(job.child.try_wait(), Ok(Some(_))) {
                        let _ = job.child.kill();
                        let _ = job.child.wait();
                    }
                    self.state.phase = match self.state.phase {
                        Phase::Checking => Phase::Failed,
                        Phase::Downloading => Phase::Retry,
                        Phase::Cancelling => Phase::Cancelled,
                        v => v,
                    };
                }
            }
        }
        false
    }
    pub(super) fn commit(&mut self) -> std::io::Result<()> {
        if self.state.phase == Phase::Verified {
            if let Some(mut job) = self.job.take() {
                job.child
                    .stdin
                    .take()
                    .ok_or(std::io::ErrorKind::BrokenPipe)?
                    .write_all(b"commit\n")?;
            }
        }
        Ok(())
    }
}
#[test]
fn q45_release_and_commit_gate() {
    let mut m = Manager::default();
    m.state.phase = Phase::Checking;
    m.accept("verified");
    assert_eq!(m.state.phase, Phase::Checking);
    assert!(release("0.7.6-abc note").is_none());
    m.accept(&format!("available 0.7.6-{} 说明\t第二行", "A".repeat(64)));
    assert_eq!(m.state.notes, "说明\n第二行");
    assert_eq!(
        m.request(Op::Download("stale".into())).phase,
        Phase::Available
    );
    m.state.phase = Phase::Downloading;
    m.accept("progress 56");
    m.accept("progress 120");
    assert_eq!(m.state.percent, 56);
    m.state.phase = Phase::Cancelling;
    m.accept("verified");
    assert_eq!(m.state.phase, Phase::Cancelling);
    m.state.phase = Phase::Downloading;
    m.accept("verified");
    assert_eq!(m.state.phase, Phase::Verified);
}

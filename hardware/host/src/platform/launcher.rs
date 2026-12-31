//! A single, bounded Windows launcher. No executable paths or caller text.
use openme_protocol::{OpenResult, OpenTarget, ISSUE_FORM};
use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::{
    core::{Interface, RuntimeType, HSTRING},
    Foundation::{AsyncStatus, IAsyncOperation, Uri},
    Storage::{IStorageFolder, StorageFolder},
    System::Launcher,
    Win32::{
        System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_SINGLETHREADED},
        UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, MSG, PM_REMOVE, WM_QUIT},
    },
};

const LIMIT: Duration = Duration::from_secs(5);
const TEMPLATE: &str = "### 问题描述\n请描述发生的问题，并填写机型。\n\n### 复现步骤\n1. \n2. \n\n### 预期结果与实际结果\n\n### 环境\n- Open-Me 版本：v0.7.7\n- 机型：\n- 是否连接电源 / 原装适配器：\n\n### 日志与截图\n在设置 → 诊断与日志中导出 .json、.txt 或 .md 报告。旧版 .jsonl 可改名为 .txt。请先移除个人信息，再拖入报告或截图。提交的内容将公开。";

fn issue_url() -> String {
    use std::fmt::Write;
    let mut url = format!("{ISSUE_FORM}?title=%5BBug%5D%20&body=");
    for b in TEMPLATE.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            url.push(b as char);
        } else {
            write!(url, "%{b:02X}").expect("String write");
        }
    }
    url
}

struct Folder {
    path: PathBuf,
    _pins: Vec<File>,
}

impl Folder {
    // Same root as the live Store. Independently hold the full chain while
    // WinRT resolves its path, including the optional backup leaf.
    fn acquire(root: &Path, target: OpenTarget) -> Result<Self, OpenResult> {
        let path = match target {
            OpenTarget::DataRoot => root.to_owned(),
            OpenTarget::ConfigDir => root.join("data"),
            OpenTarget::BackupDir => root.join("maintenance").join("config-backups"),
            OpenTarget::PluginsDir => root.join("plugins"),
            OpenTarget::GitHubIssues => return Err(OpenResult::Failed),
        };
        let mut pins = Vec::new();
        if target == OpenTarget::PluginsDir {
            // Pin every existing ancestor through the data root before creating
            // the leaf. This avoids following a reparse point in the path and
            // lets a missing leaf be created only under the pinned root.
            let mut root_chain: Vec<_> = root.ancestors().collect();
            root_chain.reverse();
            for dir in root_chain {
                pins.push(local_files::pin_list(dir).map_err(|_| OpenResult::Failed)?);
            }
            match std::fs::create_dir(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(OpenResult::Failed),
            }
            pins.push(local_files::pin_list(&path).map_err(|_| OpenResult::Failed)?);
        } else {
            let mut chain: Vec<_> = path.ancestors().collect();
            chain.reverse();
            for dir in chain {
                let handle = local_files::pin(dir).map_err(|e| {
                    if target == OpenTarget::BackupDir
                        && dir == path
                        && e.kind() == std::io::ErrorKind::NotFound
                    {
                        OpenResult::Missing
                    } else {
                        OpenResult::Failed
                    }
                })?;
                pins.push(handle);
            }
        }
        Ok(Self { path, _pins: pins })
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // Only constructed after successful initialization on this worker.
        unsafe { RoUninitialize() }
    }
}

#[derive(Clone)]
struct Deadline {
    end: Instant,
    cancelled: Arc<AtomicBool>,
}
impl Deadline {
    fn expired(&self) -> bool {
        self.cancelled.load(Ordering::Acquire) || Instant::now() >= self.end
    }
    fn check(&self) -> Result<(), OpenResult> {
        if self.expired() {
            Err(OpenResult::Unconfirmed)
        } else {
            Ok(())
        }
    }
    fn wait<T: RuntimeType + 'static>(
        &self,
        task: windows::core::Result<IAsyncOperation<T>>,
    ) -> Result<T, OpenResult> {
        let task = task.map_err(|_| OpenResult::Failed)?;
        loop {
            if self.expired() {
                let _ = task.Cancel();
                return Err(OpenResult::Unconfirmed);
            }
            match task.Status() {
                Ok(AsyncStatus::Completed) => {
                    return task.GetResults().map_err(|_| OpenResult::Failed)
                }
                Ok(AsyncStatus::Started) => (),
                _ => return Err(OpenResult::Failed),
            }
            // Deliver COM callbacks on the same STA. Bound each batch so a
            // continuous message stream cannot starve cancellation.
            let mut message = MSG::default();
            for _ in 0..32 {
                // SAFETY: only messages removed from this thread's own queue.
                if !unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                    break;
                }
                if message.message == WM_QUIT {
                    let _ = task.Cancel();
                    return Err(OpenResult::Unconfirmed);
                }
                unsafe {
                    DispatchMessageW(&message);
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn launch(&self, root: &Path, target: OpenTarget) -> Result<bool, OpenResult> {
        self.check()?;
        // SAFETY: a fresh, private thread with a balanced apartment guard.
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }.map_err(|_| OpenResult::Failed)?;
        let _apartment = Apartment;
        if target == OpenTarget::GitHubIssues {
            let uri =
                Uri::CreateUri(&HSTRING::from(issue_url())).map_err(|_| OpenResult::Failed)?;
            self.check()?;
            self.wait(Launcher::LaunchUriAsync(&uri))
        } else {
            let held = Folder::acquire(root, target)?;
            let name = HSTRING::from(held.path.as_os_str());
            let folder = self.wait(StorageFolder::GetFolderFromPathAsync(&name))?;
            self.check()?;
            let folder: IStorageFolder = folder.cast().map_err(|_| OpenResult::Failed)?;
            self.wait(Launcher::LaunchFolderAsync(&folder))
        }
    }
}

struct Job {
    deadline: Deadline,
    thread: JoinHandle<OpenResult>,
    awaiting: bool,
}
pub(super) struct Manager {
    root: PathBuf,
    job: Option<Job>,
}

impl Manager {
    pub(super) fn new(root: PathBuf) -> Self {
        Self { root, job: None }
    }
    pub(super) fn pending(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.awaiting)
    }
    pub(super) fn start(&mut self, target: OpenTarget) -> bool {
        let root = self.root.clone();
        self.spawn(move |deadline| match deadline.launch(&root, target) {
            Ok(true) => OpenResult::Accepted,
            Ok(false) => OpenResult::Failed,
            Err(status) => status,
        })
    }
    fn spawn(&mut self, run: impl FnOnce(Deadline) -> OpenResult + Send + 'static) -> bool {
        if self.pending() {
            return false;
        }
        self.reap();
        if self.job.is_some() {
            return false;
        }
        let deadline = Deadline {
            end: Instant::now() + LIMIT,
            cancelled: Arc::new(AtomicBool::new(false)),
        };
        let worker = deadline.clone();
        let Ok(thread) = thread::Builder::new()
            .name("open-target".into())
            .spawn(move || run(worker))
        else {
            return false;
        };
        self.job = Some(Job {
            deadline,
            thread,
            awaiting: true,
        });
        true
    }
    fn reap(&mut self) -> Option<OpenResult> {
        if self.job.as_ref()?.thread.is_finished() {
            return Some(self.job.take()?.thread.join().unwrap_or(OpenResult::Failed));
        }
        None
    }
    pub(super) fn poll(&mut self) -> Option<OpenResult> {
        let job = self.job.as_ref()?;
        if !job.awaiting || job.deadline.expired() {
            self.cancel();
            return Some(OpenResult::Unconfirmed);
        }
        self.reap()
    }
    pub(super) fn cancel(&mut self) {
        if let Some(job) = &mut self.job {
            job.deadline.cancelled.store(true, Ordering::Release);
            job.awaiting = false;
        }
        // Never join an outstanding OS call on the resident thread. An
        // abandoned worker owns no Core state and cannot deliver a late reply.
        self.reap();
    }
}
impl Drop for Manager {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn q67_only_static_template() {
        let url = issue_url();
        let body = url
            .strip_prefix("https://github.com/csucm/Open-Me/issues/new?title=%5BBug%5D%20&body=")
            .unwrap();
        assert!(body.is_ascii() && body.contains("v0.7.7"));
        assert!(TEMPLATE.contains(".json、.txt 或 .md") && TEMPLATE.contains(".jsonl 可改名为 .txt"));
        assert!(body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.~%".contains(&b)));
        assert!(url.len() < 2048);
    }
    #[test]
    fn q67_pinned_directories_no_creation() {
        let root = std::env::temp_dir().join(format!("q67-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        for dir in ["data", "maintenance"] {
            std::fs::create_dir(root.join(dir)).unwrap();
        }
        assert!(matches!(
            Folder::acquire(&root, OpenTarget::BackupDir),
            Err(OpenResult::Missing)
        ));
        let plugins = root.join("plugins");
        for _ in 0..2 {
            let pinned = Folder::acquire(&root, OpenTarget::PluginsDir).unwrap();
            assert_eq!(pinned.path, plugins);
            assert!(std::fs::rename(&plugins, root.join("other")).is_err());
        }
        std::fs::remove_dir(&plugins).unwrap();
        std::os::windows::fs::symlink_dir(root.join("data"), &plugins).unwrap();
        assert!(matches!(
            Folder::acquire(&root, OpenTarget::PluginsDir),
            Err(OpenResult::Failed)
        ));
        std::fs::remove_dir(&plugins).unwrap();
        std::fs::create_dir(root.join("maintenance/config-backups")).unwrap();
        for (t, p) in [
            (OpenTarget::DataRoot, root.clone()),
            (OpenTarget::ConfigDir, root.join("data")),
            (
                OpenTarget::BackupDir,
                root.join("maintenance/config-backups"),
            ),
        ] {
            assert_eq!(Folder::acquire(&root, t).unwrap().path, p);
        }
        assert!(Folder::acquire(&root, OpenTarget::GitHubIssues).is_err());
        let backup = root.join("maintenance/config-backups");
        std::fs::remove_dir(&backup).unwrap();
        std::os::windows::fs::symlink_dir(root.join("data"), &backup).unwrap();
        assert!(matches!(
            Folder::acquire(&root, OpenTarget::BackupDir),
            Err(OpenResult::Failed)
        ));
        std::fs::remove_dir(backup).unwrap();
        for dir in ["data", "maintenance"] {
            std::fs::remove_dir(root.join(dir)).unwrap();
        }
        std::fs::remove_dir(root).unwrap();
    }
    #[test]
    fn q67_no_late_reply_or_parallel_job() {
        let mut manager = Manager::new(PathBuf::new());
        assert!(manager.spawn(|d| {
            while !d.expired() {
                thread::yield_now();
            }
            OpenResult::Accepted
        }));
        assert!(!manager.spawn(|_| panic!()));
        manager.job.as_mut().unwrap().deadline.end = Instant::now();
        assert_eq!(manager.poll(), Some(OpenResult::Unconfirmed));
        assert!(!manager.pending());
        let end = Instant::now() + Duration::from_secs(2);
        while !manager.spawn(|_| OpenResult::Failed) {
            assert!(Instant::now() < end);
            thread::yield_now();
        }
        loop {
            if let Some(r) = manager.poll() {
                assert_eq!(r, OpenResult::Failed);
                break;
            }
            assert!(Instant::now() < end);
            thread::yield_now();
        }
    }
}

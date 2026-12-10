//! On-demand updates reuse the existing verifier/downloader in the brief Tools process.
//! Updates owns worker state and verified payload intent; the actor coordinates
//! admission shutdown and resource settlement before finish may install. A UI
//! progress projection is not proof of verified payload or completed installation.
use super::{
    hardware::{HardwareSession, Outcome, Receipt},
    tools,
};
use crate::transport_contract::PanelApplicationRequest;
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

// Per-value budgets for the published display text, including JSON quotes.
const RELEASE_NOTES_JSON_BYTES: usize = 8 * 1024;
const UPDATE_MESSAGE_JSON_BYTES: usize = 2 * 1024;
const CHECK_CURRENT_MESSAGE: &str = "当前已是最新版本。";
const CHECK_FAILURE_MESSAGE: &str = "暂时无法读取更新源，请检查网络后重试。";

fn bound_update_text(value: &mut Value, json_budget: usize) {
    let Some(text) = value.as_str() else { return; };
    const ELLIPSIS: char = '…';
    let mut remaining = json_budget - 2;
    let mut prefix_end = 0;
    for (offset, ch) in text.char_indices() {
        let escaped_len = match ch {
            '"' | '\\' | '\u{0008}' | '\u{000c}' | '\n' | '\r' | '\t' => 2,
            '\u{0000}'..='\u{001f}' => 6,
            _ => ch.len_utf8(),
        };
        if escaped_len > remaining {
            let mut bounded = text[..prefix_end].to_owned();
            bounded.push(ELLIPSIS);
            *value = Value::String(bounded);
            return;
        }
        remaining -= escaped_len;
        if remaining >= ELLIPSIS.len_utf8() {
            prefix_end = offset + ch.len_utf8();
        }
    }
}

// The actor receives only named application actions; Tools JSON is built at its boundary.
pub(crate) enum ApplicationCommand {
    CheckUpdate,
    DownloadUpdate,
    CancelUpdate,
    OpenUpdateDirectory,
    ReadStartup,
    SetStartup { enabled: bool },
    ShowTrayMenu,
    ReadUpdatePreferences,
    SetUpdateAutoCheck { enabled: bool },
    MarkUpdateShown { release_tag: String },
}
impl ApplicationCommand {
    pub(super) fn code(&self) -> i32 {
        match self {
            Self::CheckUpdate => 1,
            Self::DownloadUpdate => 2,
            Self::CancelUpdate => 3,
            Self::OpenUpdateDirectory => 4,
            Self::ReadStartup => 5,
            Self::SetStartup { .. } => 6,
            Self::ShowTrayMenu => 7,
            Self::ReadUpdatePreferences => 8,
            Self::SetUpdateAutoCheck { .. } => 9,
            Self::MarkUpdateShown { .. } => 10,
        }
    }
    fn tools_request(&self) -> Option<(&'static str, Value)> {
        let (operation, enabled, release_tag) = match self {
            Self::OpenUpdateDirectory => ("update-directory", None, None),
            Self::ReadStartup => ("startup", None, None),
            Self::SetStartup { enabled } => ("startup", Some(*enabled), None),
            Self::ReadUpdatePreferences => ("update-preferences", None, None),
            Self::SetUpdateAutoCheck { enabled } => ("update-preferences", Some(*enabled), None),
            Self::MarkUpdateShown { release_tag } =>
                ("update-preferences", None, Some(release_tag.as_str())),
            Self::CheckUpdate | Self::DownloadUpdate | Self::CancelUpdate | Self::ShowTrayMenu =>
                return None,
        };
        Some((operation, json!({
            "Action": self.code(), "Enabled": enabled, "ReleaseTag": release_tag,
        })))
    }
}
pub(super) fn application_command(request: &PanelApplicationRequest) -> Option<ApplicationCommand> {
    if !request.valid() { return None; }
    Some(match request.action.0 {
        1 => ApplicationCommand::CheckUpdate,
        2 => ApplicationCommand::DownloadUpdate,
        3 => ApplicationCommand::CancelUpdate,
        4 => ApplicationCommand::OpenUpdateDirectory,
        5 => ApplicationCommand::ReadStartup,
        6 => ApplicationCommand::SetStartup { enabled: request.enabled? },
        7 => ApplicationCommand::ShowTrayMenu,
        8 => ApplicationCommand::ReadUpdatePreferences,
        9 => ApplicationCommand::SetUpdateAutoCheck { enabled: request.enabled? },
        10 => ApplicationCommand::MarkUpdateShown { release_tag: request.release_tag.as_ref()?.clone() },
        _ => return None,
    })
}
pub struct Shared {
    pub state: Mutex<Value>,
    pub(super) graceful_exit: AtomicBool,
    pub revision: AtomicU64,
    changed: Arc<dyn Fn() + Send + Sync>,
}
impl Shared {
    pub fn new(installed: bool, changed: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            state: Mutex::new(
                json!({"CurrentVersion":env!("OPENREVO_PUBLIC_VERSION"),"CanInstall":installed,"Phase":0,"AvailableVersion":null,"Size":null,"Percent":null,"Message":null}),
            ),
            graceful_exit: AtomicBool::new(false),
            revision: AtomicU64::new(0),
            changed,
        }
    }
    fn signal(&self) {
        self.revision.fetch_add(1, Ordering::AcqRel);
        (self.changed)();
    }
    fn publish(&self, v: Value) {
        self.publish_unless_cancelled(v, None);
    }
    fn publish_unless_cancelled(&self, mut v: Value, cancel: Option<&AtomicBool>) {
        if let Some(notes) = v.get_mut("ReleaseNotes") {
            bound_update_text(notes, RELEASE_NOTES_JSON_BYTES);
        }
        if let Some(message) = v.get_mut("Message") {
            bound_update_text(message, UPDATE_MESSAGE_JSON_BYTES);
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
            return;
        }
        *state = v;
        drop(state);
        self.signal();
    }
    pub fn snapshot(&self) -> Value {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

pub(super) struct InstallerHandoff(Value);

impl InstallerHandoff {
    pub(super) fn finish(self, may_start: bool) -> Result<(), String> {
        let result = if may_start {
            tools::call("update-install", self.0, Some(Duration::from_secs(30)), None, |_| {})
                .map(|_| ())
        } else {
            Ok(())
        };
        if !may_start || result.is_err() {
            let cleanup = tools::call("update-cleanup", Value::Null, Some(Duration::from_secs(15)), None, |_| {});
            return match (result, cleanup) {
                (Err(error), Err(cleanup)) => Err(format!("{error}；清理更新缓存失败：{cleanup}")),
                (result, cleanup) => result.and(cleanup.map(|_| ())),
            };
        }
        result
    }
}

pub struct Updates {
    pub shared: Arc<Shared>,
    release: Value,
    download: Option<InstallerHandoff>,
    cancel: Option<Arc<AtomicBool>>,
    worker: Option<(bool, JoinHandle<Result<Value, String>>)>,
    installed: bool,
    cache_dirty: bool,
    finished: bool,
}
impl Updates {
    pub fn new(shared: Arc<Shared>, installed: bool) -> Self {
        Self {
            shared,
            release: Value::Null,
            download: None,
            cancel: None,
            worker: None,
            installed,
            cache_dirty: false,
            finished: false,
        }
    }
    pub fn has_worker(&self) -> bool {
        self.worker.is_some()
    }
    pub fn verified(&self) -> bool {
        self.download.is_some()
    }
    pub fn reap(&mut self, directory: &Path) {
        if !self.worker.as_ref().is_some_and(|(_, worker)| worker.is_finished()) {
            return;
        }
        let (checking, worker) = self.worker.take().unwrap();
        let cancelled = self.cancel.take().is_some_and(|c| c.load(Ordering::Acquire));
        let result = worker.join().unwrap_or_else(|_| Err("更新后台线程异常终止".into()));
        if cancelled {
            if let Err(error) = self.clean_cache() {
                let mut state = self.shared.snapshot();
                state["Message"] = json!(error);
                self.shared.publish(state);
            }
        } else if let Err(error) = result.and_then(|result| self.complete(checking, result)) {
            if checking {
                self.report_check_failure(directory, &error);
            } else {
                self.report_failure(&error);
            }
        }
    }
    fn report_check_failure(&self, directory: &Path, error: &str) {
        let _ = HardwareSession::audit_at(directory, "update.check.failed", json!({"error": error}));
        self.report_failure(CHECK_FAILURE_MESSAGE);
    }
    fn report_failure(&self, message: &str) {
        let mut state = self.shared.snapshot();
        state["Phase"] = json!(7);
        state["Message"] = json!(message);
        self.shared.publish(state);
    }
    pub(super) fn reject_handoff(&mut self, error: String) {
        self.cancel();
        let error = match self.clean_cache() {
            Ok(()) => error,
            Err(cleanup) => format!("{error}；清理更新缓存失败：{cleanup}"),
        };
        self.report_failure(&error);
    }
    fn complete(&mut self, checking: bool, mut result: Value) -> Result<(), String> {
        if !result.is_object() {
            return Err("更新辅助结果格式无效".into());
        }
        let mut state = result["Update"].take();
        if checking {
            let release = result["Release"].take();
            if !((state["Phase"] == 2 && release.is_null()) || (state["Phase"] == 3 && release.is_object())) {
                return Err("更新检查未返回完整结果".into());
            }
            self.release = release;
            if state["Phase"] == 2 {
                state["Message"] = json!(CHECK_CURRENT_MESSAGE);
            }
        } else {
            let download = result["Download"].take();
            if state["Phase"] != 5 || !download.is_object() || !self.release.is_object() || download["Release"] != self.release
                || !download["Path"].as_str().is_some_and(|path| std::path::Path::new(path).is_absolute())
            {
                return Err("下载未返回配对的已校验安装包".into());
            }
            self.download = Some(InstallerHandoff(download));
        }
        self.shared.publish(state);
        Ok(())
    }
    fn clean_cache(&mut self) -> Result<(), String> {
        if self.installed && self.cache_dirty {
            tools::call("update-cleanup", Value::Null, Some(Duration::from_secs(15)), None, |_| {})?;
            self.cache_dirty = false;
        }
        Ok(())
    }
    fn cancel(&mut self) {
        if let Some(c) = &self.cancel {
            c.store(true, Ordering::Release);
        }
        self.download.take();
    }
    pub fn execute(&mut self, command: ApplicationCommand, directory: &Path) -> Receipt {
        if matches!(command, ApplicationCommand::CancelUpdate) {
            self.cancel();
            if self.worker.is_none() {
                if let Err(error) = self.clean_cache() {
                    return Receipt::error(Outcome::Unknown, error);
                }
            }
            let mut state = self.shared.snapshot();
            state["Phase"] = json!(6);
            self.shared.publish(state);
            return Receipt::new(Outcome::Applied);
        }
        self.reap(directory);
        if !self.installed {
            return Receipt::error(Outcome::Rejected, "当前没有有效安装登记");
        }
        if let Some((operation, request)) = command.tools_request() {
            return match tools::call(
                operation,
                request,
                Some(Duration::from_secs(30)),
                None,
                |_| {},
            ) {
                Ok(v) => {
                    let mut r = Receipt::new(if matches!(command, ApplicationCommand::SetStartup { .. }) {
                        Outcome::ReadbackConfirmed
                    } else {
                        Outcome::Applied
                    });
                    r.payload = Some(json!({"Application":v["Application"]}));
                    r
                }
                Err(e) => Receipt::error(Outcome::Rejected, e),
            };
        }
        let checking = match command {
            ApplicationCommand::CheckUpdate => true,
            ApplicationCommand::DownloadUpdate => false,
            ApplicationCommand::CancelUpdate | ApplicationCommand::OpenUpdateDirectory
            | ApplicationCommand::ReadStartup | ApplicationCommand::SetStartup { .. }
            | ApplicationCommand::ShowTrayMenu | ApplicationCommand::ReadUpdatePreferences
            | ApplicationCommand::SetUpdateAutoCheck { .. } | ApplicationCommand::MarkUpdateShown { .. } =>
                return Receipt::new(Outcome::Rejected),
        };
        if self.worker.is_some() || self.verified() {
            return Receipt::new(Outcome::Busy);
        }
        let payload = if !checking {
            if !self.release.is_object() {
                return Receipt::new(Outcome::Rejected);
            }
            self.cache_dirty = true;
            self.release.clone()
        } else {
            self.release = Value::Null;
            Value::Null
        };
        let shared = self.shared.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let child_cancel = cancel.clone();
        let mut state = self.shared.snapshot();
        state["Phase"] = json!(if checking { 1 } else { 4 });
        state["Percent"] = if !checking { json!(0) } else { Value::Null };
        state["Message"] = Value::Null;
        if checking {
            for field in ["AvailableVersion", "Size", "ReleaseTag", "ReleaseNotes"] {
                state[field] = Value::Null;
            }
        }
        self.shared.publish(state);
        let spawn = thread::Builder::new()
            .name("OpenRevo.Update.Tool".into())
            .spawn(move || {
                tools::call(
                    if checking {
                        "update-check"
                    } else {
                        "update-download"
                    },
                    payload,
                    Some(Duration::from_secs(if checking { 30 } else { 1250 })),
                    Some(&child_cancel),
                    |v| {
                        if !checking && v["Done"] != true && v["Update"]["Phase"] == 4 {
                            shared.publish_unless_cancelled(v["Update"].clone(), Some(&child_cancel));
                        }
                    },
                )
            });
        match spawn {
            Ok(w) => {
                self.worker = Some((checking, w));
                self.cancel = Some(cancel);
                Receipt::new(Outcome::CommandSent)
            }
            Err(error) => {
                let error = error.to_string();
                let message = if checking {
                    self.report_check_failure(directory, &error);
                    CHECK_FAILURE_MESSAGE
                } else {
                    self.report_failure(&error);
                    &error
                };
                Receipt::error(Outcome::Unknown, message)
            }
        }
    }
    pub(super) fn finish(&mut self, install: bool) -> Result<Option<InstallerHandoff>, String> {
        if self.finished { return Ok(None); }
        self.finished = true;
        if !install {
            self.cancel();
        }
        if let Some((_, w)) = self.worker.take() {
            let _ = w.join();
        }
        if install {
            if let Some(download) = self.download.take() {
                return Ok(Some(download));
            }
        }
        self.clean_cache()?;
        Ok(None)
    }
}
impl Drop for Updates {
    fn drop(&mut self) {
        let _ = self.finish(false);
    }
}

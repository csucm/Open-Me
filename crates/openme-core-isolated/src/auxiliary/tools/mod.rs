//! Offline Tools boundary. Evidence is supplied by the host, never by the JSON caller.
use serde::Deserialize;
use serde_json::{json, Value};
mod request;
#[cfg(test)]
mod tests;
const MIB: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Operation {
    Context,
    Maintenance(u8),
    Candidate(u8),
    Startup,
    Preferences,
    Directory,
    Check,
    Download,
    Install,
    Cleanup,
}
use Operation::*;
impl Operation {
    pub fn timeout_seconds(self) -> Option<u32> {
        match self {
            Context | Maintenance(6) => None,
            Download => Some(1250),
            Cleanup => Some(15),
            _ => Some(30),
        }
    }
    pub fn kill_on_job_close(self) -> bool {
        self != Install
    }
}
#[derive(PartialEq, Debug)]
pub enum Token {
    Ready,
    NotReady,
    InvalidArg,
    Failed,
}
impl Token {
    pub fn observe(hr: u32, valid: bool) -> Self {
        match hr {
            0 if valid => Self::Ready,
            0x80070015 => Self::NotReady,
            0x80070057 => Self::InvalidArg,
            _ => Self::Failed,
        }
    }
}
pub struct Evidence<'a> {
    pub actual_parent: u32,
    pub session: u32,
    pub parent_session: u32,
    pub administrator: bool,
    pub stdin_pipe: bool,
    pub stdout_pipe: bool,
    pub base: &'a str,
    pub parent_image: &'a str,
    pub installed: bool,
    pub candidate_tree_checked: bool,
    pub current_version: [u32; 3],
    // Read-only host observation from a verified cache, never an arbitrary path.
    pub cached: Option<(&'a str, &'a [u8])>,
    pub handoff: Option<&'a Handoff>,
}
#[derive(Debug, PartialEq)]
pub enum Decision {
    RetryAfterMs(u32),
    Admitted(Operation),
}
#[derive(Debug, PartialEq)]
pub struct Failure {
    pub exit: u8,
    pub reply: Option<Vec<u8>>,
}
fn failure() -> Failure {
    // Only fixed text crosses this boundary. Never forward exception data.
    Failure {
        exit: 1,
        reply: encode(
            &json!({"Done":true,"Outcome":4,"Error":"辅助请求未获准或执行失败"}),
            true,
        ),
    }
}
pub fn encode(v: &Value, response: bool) -> Option<Vec<u8>> {
    let body = serde_json::to_vec(v).ok()?;
    if !(2..=if response { 7 * MIB } else { MIB }).contains(&body.len()) {
        return None;
    }
    let mut frame = (body.len() as u32).to_le_bytes().to_vec();
    frame.extend(body);
    Some(frame)
}
fn decode<T: serde::de::DeserializeOwned>(frame: &[u8], max: usize) -> Option<T> {
    let (head, bytes) = frame.split_at_checked(4)?;
    let n = u32::from_le_bytes(head.try_into().ok()?) as usize;
    if n != bytes.len() || !(2..=max).contains(&n) {
        return None;
    }
    super::json::parse(bytes, max, 32).ok()
}
pub fn admit(
    args: &[&str],
    e: &Evidence<'_>,
    frame: &[u8],
    token: Token,
    elapsed_ms: u64,
) -> Result<Decision, Failure> {
    let pid = match args {
        ["--native-tools", id] => id.parse::<i32>().ok(),
        _ => None,
    }
    .ok_or(Failure {
        exit: 2,
        reply: None,
    })?;
    if pid <= 0
        || pid as u32 != e.actual_parent
        || !e.stdin_pipe
        || !e.stdout_pipe
        || !e.administrator
        || e.session == 0
        || e.session != e.parent_session
        || !super::absolute(e.base)
        || !e
            .parent_image
            .eq_ignore_ascii_case(&format!(r"{}\RevoCore.exe", e.base.trim_end_matches('\\')))
    {
        return Err(failure());
    }
    let op = request::parse(frame, e).ok_or_else(failure)?;
    if op == Install && e.handoff != Some(&Handoff::AwaitingInstaller) {
        return Err(failure());
    }
    if !e.installed && !matches!(op, Candidate(_)) {
        return Err(failure());
    }
    match token {
        Token::Ready => Ok(Decision::Admitted(op)),
        Token::NotReady if op == Context && elapsed_ms < 10000 => Ok(Decision::RetryAfterMs(100)),
        _ => Err(failure()),
    }
}

// A parsed install request remains inert. Only the Core settlement can
// release a handoff, and neither UI dismissal nor a progress frame settles it.
#[derive(Debug, PartialEq, Default)]
pub enum Handoff {
    #[default]
    Background,
    Draining,
    AwaitingInstaller,
    CleanupRequired,
    Complete,
}
impl Handoff {
    // The UI only owns a subscription. Closing it cannot cancel Core work.
    pub fn on_exit(&mut self, owner: Exit) {
        if owner == Exit::Core {
            self.stop_accepting()
        }
    }
    pub fn stop_accepting(&mut self) {
        if *self == Self::Background {
            *self = Self::Draining
        }
    }
    pub fn settle(&mut self, drained: bool, may_start: bool) -> Option<Operation> {
        if *self != Self::Draining {
            return None;
        }
        if drained && may_start {
            *self = Self::AwaitingInstaller;
            Some(Install)
        } else {
            *self = Self::CleanupRequired;
            Some(Cleanup)
        }
    }
    pub fn finish(&mut self, success: bool) -> Option<Operation> {
        if *self != Self::AwaitingInstaller {
            return None;
        }
        if success {
            *self = Self::Complete;
            None
        } else {
            *self = Self::CleanupRequired;
            Some(Cleanup)
        }
    }
}
#[derive(PartialEq)]
pub enum Exit {
    Panel,
    Core,
}

pub struct Replies {
    op: Operation,
    expected_release: Option<Value>,
    done: bool,
    failed: bool,
}
impl Replies {
    pub fn new(op: Operation) -> Self {
        Self {
            op,
            expected_release: None,
            done: false,
            failed: false,
        }
    }
    pub fn download(expected_release: Value) -> Self {
        Self {
            expected_release: Some(expected_release),
            ..Self::new(Download)
        }
    }
    // Report sanitization must be attested by the collector outside the wire DTO.
    pub fn push(&mut self, frame: &[u8], sanitized: bool) -> Result<(), Failure> {
        if self.done || self.failed {
            self.failed = true;
            return Err(failure());
        }
        self.failed = true;
        let v: Value = decode(frame, 7 * MIB).ok_or_else(failure)?;
        let map = v.as_object().ok_or_else(failure)?;
        if map.contains_key("Error") || v["Outcome"] == 4 {
            return Err(failure());
        }
        if v["Done"] == true {
            let shape = match self.op {
                Context => v["Context"].is_object(),
                Maintenance(_) | Candidate(_) => v["Maintenance"].is_object(),
                Startup | Preferences | Directory => v["Application"].is_object(),
                Check => {
                    matches!(v["Update"]["Phase"].as_u64(), Some(2 | 3))
                        && map.contains_key("Release")
                        && if v["Update"]["Phase"] == 2 {
                            v["Release"].is_null()
                        } else {
                            v["Release"].is_object()
                        }
                }
                Download => {
                    v["Update"]["Phase"] == 5
                        && self
                            .expected_release
                            .as_ref()
                            .is_some_and(|r| r.is_object() && r == &v["Download"]["Release"])
                        && v["Download"]["Path"].as_str().is_some_and(super::absolute)
                }
                Install => v["Outcome"] == 3,
                Cleanup => v["Outcome"] == 1,
            };
            if !shape {
                return Err(failure());
            }
            if matches!(self.op, Maintenance(7) | Candidate(7)) {
                let report = v["Maintenance"]["Report"].as_str().ok_or_else(failure)?;
                if !sanitized || report.is_empty() || report.len() > 6 * MIB {
                    return Err(failure());
                }
            }
            self.done = true;
        } else if self.op != Download
            || v["Update"]["Phase"] != 4
            || (map.contains_key("Done") && v["Done"] != false)
        {
            return Err(failure());
        }
        self.failed = false;
        Ok(())
    }
    pub fn finish(self, exit: Option<i32>) -> bool {
        self.done && !self.failed && (!matches!(self.op, Check | Download) || exit == Some(0))
    }
}

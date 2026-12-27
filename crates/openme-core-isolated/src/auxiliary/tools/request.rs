use super::*;
use crate::auxiliary::{absolute, hash};
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
struct Envelope {
    operation: String,
    payload: Value,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
struct Application {
    action: u8,
    enabled: Option<bool>,
    release_tag: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
struct MaintenanceBody {
    request: Edit,
    snapshot: Value,
    candidate_data_directory: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
struct Edit {
    action: u8,
    destination: Option<String>,
    #[serde(default)]
    confirmed: bool,
    compact: Option<bool>,
    log_level: Option<u8>,
    log_filter: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
struct Release {
    version: String,
    tag: String,
    installer: String,
    size: u64,
    sha256: String,
    #[serde(rename = "Notes")]
    _notes: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
struct Downloaded {
    release: Release,
    path: String,
}
impl Release {
    fn valid(&self, current: [u32; 3]) -> bool {
        let Ok(parts) = self
            .version
            .split('.')
            .map(str::parse::<u32>)
            .collect::<Result<Vec<_>, _>>()
        else {
            return false;
        };
        parts.len() == 3
            && parts.as_slice() > current.as_slice()
            && !self.tag.is_empty()
            && self.installer.starts_with("https://")
            && (1..=512 << 20).contains(&self.size)
            && self.sha256.len() == 64
            && self.sha256.bytes().all(|b| b.is_ascii_hexdigit())
    }
}
fn maintenance(candidate: bool, payload: Value, e: &Evidence<'_>) -> Option<Operation> {
    let body: MaintenanceBody = serde_json::from_value(payload).ok()?;
    let r = body.request;
    if r.compact.is_some() || r.destination.is_some() || r.confirmed != (r.action == 6) {
        return None;
    }
    match r.action {
        1 | 2 | 3 | 6 | 7 if r.log_level.is_none() && r.log_filter.is_none() => {}
        8 if matches!(r.log_level, Some(0..=2))
            && matches!(
                r.log_filter.as_deref(),
                Some("" | "cooler" | "custom" | "light" | "power" | "ec" | "device" | "ui")
            ) => {}
        _ => return None,
    }
    if r.action == 7 && !body.snapshot.is_object() {
        return None;
    }
    if !candidate {
        return body
            .candidate_data_directory
            .is_none()
            .then_some(Maintenance(r.action));
    }
    let directory = body.candidate_data_directory?;
    if !matches!(r.action, 1 | 3 | 7 | 8) || !e.candidate_tree_checked || !absolute(&directory) {
        return None;
    }
    let path = directory.to_ascii_lowercase();
    let base = e.base.trim_end_matches('\\').to_ascii_lowercase();
    let suffix = path.strip_prefix(&base)?;
    (suffix == r"\resident-data"
        || suffix
            .strip_prefix(r"\resident-storage\")
            .is_some_and(|s| !s.trim_matches('\\').is_empty()))
    .then_some(Candidate(r.action))
}
pub(super) fn parse(frame: &[u8], e: &Evidence<'_>) -> Option<Operation> {
    let Envelope { operation, payload } = decode(frame, MIB)?;
    match operation.as_str() {
        "context" if payload.as_object()?.is_empty() => Some(Context),
        "maintenance" | "candidate-maintenance" => {
            maintenance(operation == "candidate-maintenance", payload, e)
        }
        "startup" | "update-preferences" | "update-directory" => {
            let r: Application = serde_json::from_value(payload).ok()?;
            if r.enabled.is_some() != matches!(r.action, 6 | 9)
                || r.release_tag.is_some() != (r.action == 10)
                || r.release_tag.is_some_and(|s| {
                    s.is_empty()
                        || s.encode_utf16().count() > 128
                        || s.chars().any(char::is_control)
                })
            {
                return None;
            }
            match (operation.as_str(), r.action) {
                ("startup", 5 | 6) => Some(Startup),
                ("update-preferences", 8..=10) => Some(Preferences),
                ("update-directory", 4) => Some(Directory),
                _ => None,
            }
        }
        "update-check" if payload.is_null() => Some(Check),
        "update-cleanup" if payload.is_null() => Some(Cleanup),
        "update-download" => serde_json::from_value::<Release>(payload)
            .ok()?
            .valid(e.current_version)
            .then_some(Download),
        "update-install" => {
            let d: Downloaded = serde_json::from_value(payload).ok()?;
            let (path, data) = e.cached?;
            (absolute(path)
                && path.eq_ignore_ascii_case(&d.path)
                && d.release.valid(e.current_version)
                && d.release.size == data.len() as u64
                && hash(data).ok()?.eq_ignore_ascii_case(&d.release.sha256))
            .then_some(Install)
        }
        _ => None,
    }
}

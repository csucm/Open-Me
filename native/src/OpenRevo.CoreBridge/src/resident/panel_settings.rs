use super::hardware::{Outcome, Receipt};
use crate::transport_contract::{PanelLayoutEdit, PanelPreferenceRequest};
use openrevo_core::system::{
    app_preferences::{AppPreferenceEdit, AppPreferences},
    config_io,
    system_preferences::{SystemPreferenceEdit, SystemPreferences},
};
use serde_json::{json, Value};
use std::{
    fs,
    io::Read,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
const OVERVIEW: [&str; 7] = [
    "cpu",
    "gpu",
    "vram",
    "fan",
    "performance",
    "battery",
    "display",
];
const TOP: [&str; 6] = [
    "performance",
    "gpu",
    "refresh",
    "brightness",
    "keyboard",
    "battery",
];
const QUICK: [&str; 9] = [
    "touchpad", "win", "fn", "camera", "mic", "osd", "boost", "awake", "screen",
];
fn default_mini() -> Value {
    json!({"Top":TOP,"Quick":["boost","camera","mic","win","awake","screen"]})
}
fn read_layout(path: &Path) -> Result<Option<(Vec<u8>, Value)>, String> {
    let mut file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(0x00200000)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 {
        return Err("布局路径不是普通文件".into());
    }
    if metadata.len() > 8192 {
        return Err("布局文件超过8192字节".into());
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take(8193)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 8192 {
        return Err("布局文件超过8192字节".into());
    }
    let value = if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        if bytes.len() % 2 != 0 {
            return Err("布局文本编码无效".into());
        }
        let little = bytes[0] == 0xff;
        let words: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| {
                if little {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect();
        let text = String::from_utf16(&words).map_err(|e| e.to_string())?;
        serde_json::from_str(&text)
    } else {
        serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
    }
    .map_err(|_| "布局格式无法识别")?;
    Ok(Some((bytes, value)))
}
fn normalize_overview(value: &Value) -> Vec<String> {
    let mut next = Vec::new();
    if let Some(items) = value.as_array() {
        for id in items.iter().filter_map(Value::as_str) {
            if OVERVIEW.contains(&id) && !next.iter().any(|s| s == id) {
                next.push(id.to_owned());
            }
        }
    } else {
        next = OVERVIEW.iter().map(|s| (*s).into()).collect();
    }
    next
}
fn valid_mini(value: &Value) -> bool {
    let Some(top) = value["Top"].as_array().filter(|a| a.len() <= 6) else {
        return false;
    };
    let Some(quick) = value["Quick"].as_array().filter(|a| a.len() == 6) else {
        return false;
    };
    let mut seen = std::collections::HashSet::new();
    if !top.iter().all(|v| {
        v.as_str()
            .is_some_and(|s| TOP.contains(&s) && seen.insert(s))
    }) {
        return false;
    }
    seen.clear();
    quick.iter().all(|v| {
        v.is_null()
            || v.as_str()
                .is_some_and(|s| QUICK.contains(&s) && seen.insert(s))
    })
}
pub fn layouts(directory: &Path) -> Value {
    let overview = read_layout(&directory.join("overview-layout.json"))
        .ok()
        .flatten()
        .map(|(_, v)| normalize_overview(&v))
        .unwrap_or_else(|| OVERVIEW.iter().map(|s| (*s).into()).collect());
    let (mini, issue) = match read_layout(&directory.join("mini-layout.json")) {
        Ok(Some((_, value))) if value["Version"] == 1 && valid_mini(&value) => {
            (json!({"Top":value["Top"],"Quick":value["Quick"]}), None)
        }
        Ok(None) => (default_mini(), None),
        Ok(Some(_)) => (
            default_mini(),
            Some("小面板布局无法识别，原文件已保留".to_owned()),
        ),
        Err(error) => (default_mini(), Some(error)),
    };
    json!({"Overview":overview,"Mini":mini,"MiniIssue":issue})
}
// Only layout input is typed; legacy on-disk validation above remains independent.
pub enum LayoutEdit {
    Overview(Vec<String>),
    Mini {
        top: Vec<String>,
        quick: Vec<Option<String>>,
        replace_unrecognized: bool,
    },
}

pub(super) fn layout_edit(request: &PanelLayoutEdit) -> Option<LayoutEdit> {
    match (&request.overview, &request.mini) {
        (Some(items), None) if !request.replace_unrecognized => {
            Some(LayoutEdit::Overview(items.clone()))
        }
        (None, Some(mini)) => Some(LayoutEdit::Mini {
            top: mini.top.clone(), quick: mini.quick.clone(),
            replace_unrecognized: request.replace_unrecognized,
        }),
        _ => None,
    }
}

fn valid_overview_items(items: &[String]) -> bool {
    let mut seen = std::collections::HashSet::new();
    items.iter().all(|id| OVERVIEW.contains(&id.as_str()) && seen.insert(id))
}

fn valid_mini_fields(top: &[String], quick: &[Option<String>]) -> bool {
    if top.len() > 6 || quick.len() != 6 { return false; }
    let mut seen = std::collections::HashSet::new();
    if !top.iter().all(|id| TOP.contains(&id.as_str()) && seen.insert(id.as_str())) {
        return false;
    }
    seen.clear();
    quick.iter().all(|id| id.as_deref().is_none_or(|id| QUICK.contains(&id) && seen.insert(id)))
}

// Preserve the current Value map serializer's lexical key order as well as data.
#[derive(serde::Serialize)]
struct StoredMiniLayout<'a> {
    #[serde(rename = "Quick")]
    quick: &'a [Option<String>],
    #[serde(rename = "Top")]
    top: &'a [String],
    #[serde(rename = "Version")]
    version: u8,
}

pub fn commit_layout_edit(directory: &Path, edit: &LayoutEdit) -> Result<Value, String> {
    super::platform::validate_directory(directory)?;
    match edit {
        LayoutEdit::Overview(items) => {
            if !valid_overview_items(items) {
                return Err("概览布局无效".into());
            }
            let path = directory.join("overview-layout.json");
            config_io::atomic_write_with_retry(
                &path,
                &serde_json::to_vec(items).map_err(|e| e.to_string())?,
            )?;
        }
        LayoutEdit::Mini { top, quick, replace_unrecognized } => {
            if !valid_mini_fields(top, quick) {
                return Err("小面板布局无效".into());
            }
            let path = directory.join("mini-layout.json");
            let prior = read_layout(&path);
            let unreadable = match &prior {
                Ok(Some((_, v))) => v["Version"] != 1 || !valid_mini(v),
                Ok(None) => false,
                Err(_) => true,
            };
            if unreadable {
                if !replace_unrecognized {
                    return Err("原布局无法识别，请先明确恢复默认".into());
                }
                // Keep original bytes without following a reparse point.
                let metadata = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
                if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 {
                    return Err("原布局不是普通文件".into());
                }
                let id = unsafe { windows::Win32::System::Com::CoCreateGuid() }
                    .map_err(|e| e.to_string())?;
                let backup = directory.join(format!("mini-layout.json.preserved-{id:?}"));
                fs::copy(&path, backup).map_err(|e| e.to_string())?;
            }
            config_io::atomic_write_with_retry(
                &path,
                &serde_json::to_vec(&StoredMiniLayout { version: 1, top, quick })
                    .map_err(|e| e.to_string())?,
            )?;
        }
    }
    Ok(layouts(directory))
}

// Original offline export callers keep their single-payload compatibility seam.
// Production never enters this Value adapter or retries a rejected frontend.
#[cfg(test)]
fn commit_layout(directory: &Path, edit: &Value) -> Result<Value, String> {
    let error = if edit["Overview"].is_array() { "概览布局无效" } else { "小面板布局无效" };
    let request: PanelLayoutEdit = serde_json::from_value(edit.clone()).map_err(|_| error.to_owned())?;
    let typed = layout_edit(&request).ok_or_else(|| error.to_owned())?;
    commit_layout_edit(directory, &typed)
}
// Each edit retains its existing store owner and goes through one Actor slot.
pub enum PreferenceEdit {
    Application(AppPreferenceEdit),
    System(SystemPreferenceEdit),
}

// Both callers have passed their strict frontend or explicit Base gate. Keep
// the original preference field/range/confirmation guards while constructing
// the owner's edit; this conversion neither opens storage nor repeats decoding.
pub(super) fn preference_edit(request: &PanelPreferenceRequest) -> Option<PreferenceEdit> {
    let application = match (request.kind.0, request.number) {
        (1, Some(value @ 0..=2)) => Some(AppPreferenceEdit::Theme { value }),
        (2, Some(value @ (2 | 5 | 10))) => Some(AppPreferenceEdit::SampleSeconds { value }),
        _ => None,
    };
    if let Some(edit) = application {
        return Some(PreferenceEdit::Application(edit));
    }
    let system = match (request.kind.0, request.enabled) {
        (3, None) => request.text.as_deref()
            .filter(|s| matches!(*s, "remember" | "mini" | "full"))
            .map(|value| SystemPreferenceEdit::WakeMode { value: value.into() }),
        (4, Some(value)) => Some(SystemPreferenceEdit::MiniAutoHide { value }),
        (5, Some(value)) if request.confirmed == value => {
            Some(SystemPreferenceEdit::UnlockBatteryLimit { value })
        }
        (7, None) => request.text.as_deref()
            .filter(|text| openrevo_core::system::system_preferences::valid_tray_contents(text))
            .map(|value| SystemPreferenceEdit::TrayContents { value: value.into() }),
        (6, Some(value)) => Some(SystemPreferenceEdit::TrayTelemetry { value }),
        _ => None,
    };
    system.map(PreferenceEdit::System)
}

pub fn commit_preference(
    directory: &Path,
    app: &mut Value,
    system: &mut SystemPreferences,
    edit: PreferenceEdit,
) -> Receipt {
    match edit {
        PreferenceEdit::Application(edit) => match AppPreferences::apply_edit(directory, edit) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(saved) => {
                    *app = saved;
                    Receipt::new(Outcome::ConfigurationSaved)
                }
                Err(error) => Receipt::error(Outcome::ConfigurationSaveFailed, error.to_string()),
            },
            Err(_) => Receipt::error(Outcome::ConfigurationSaveFailed, "应用偏好保存失败"),
        },
        PreferenceEdit::System(edit) => commit_system(directory, system, edit),
    }
}
pub fn commit_system(
    directory: &Path,
    system: &mut SystemPreferences,
    edit: SystemPreferenceEdit,
) -> Receipt {
    match SystemPreferences::apply_edit(directory, edit) {
        Ok((saved, _)) => {
            *system = saved;
            Receipt::new(Outcome::ConfigurationSaved)
        }
        Err(_) => Receipt::error(Outcome::ConfigurationSaveFailed, "系统偏好保存失败"),
    }
}
#[cfg(test)]
#[path = "lifecycle_contract_checks.rs"]
mod lifecycle_contract_checks;

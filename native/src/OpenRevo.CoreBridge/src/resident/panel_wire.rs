//! Projection and dispatch at the authenticated panel boundary. Only named
//! application commands can reach the owner; frame contents never write EC directly.
use super::{
    hardware::{DeviceExecution, GpuReadback, Outcome, PersistenceFact, PersistenceTarget,
        Receipt, RequestSettlement, SettlementFacts},
    protocol,
    runtime::{Client, Command},
};
use openrevo_core::system::resident_request::RequestAdmission;
use serde::Deserialize;
use serde_json::{json, Value};
use crate::transport_contract::{self as contract, PanelDeviceExecution, PanelGpuReadbackStage,
    PanelPersistenceFact, PanelPersistenceState, PanelPersistenceTarget, PanelRequestSettlement,
    PanelResultFacts};
pub struct Request {
    pub admission: RequestAdmission,
    pub(super) typed: Option<protocol::TypedAction>,
    pub(super) frontend: Option<contract::PanelRequest>,
    // Frozen Base fixtures alone retain their historical request root.
    #[cfg(test)]
    pub(super) document: Value,
    pub upload: usize,
}
impl Request {
    // Only the candidate reader passes the owned Business member produced by
    // the immutable C1 strict union codec. No second JSON parse or validator.
    #[cfg(feature = "visual-boundary1")]
    pub(super) fn from_visual_business(frontend: contract::PanelRequest, previous: i64) -> Option<Self> {
        use openrevo_core::system::resident_request::RequestRoute;
        if frontend.id <= previous { return None; }
        let admission = RequestAdmission {
            id: frontend.id, operation: frontend.operation.0,
            route: match frontend.operation.0 {
                7 => RequestRoute::Detach, 31 => RequestRoute::Exit,
                1..=37 => RequestRoute::Dispatch, _ => return None,
            },
        };
        Self::from_frontend(protocol::ValidatedRequest { admission, typed: None, frontend: Some(frontend) })
    }
    pub fn decode(bytes: &[u8], previous: i64) -> Option<Self> {
        Self::from_frontend(protocol::decode_frontend_for_dispatch(bytes, previous)?)
    }
    // Explicit frozen Base profile for the original offline contract checks.
    // Never selected by a production caller or by retrying a rejected frame.
    #[cfg(test)]
    pub(crate) fn decode_base(bytes: &[u8], previous: i64) -> Option<Self> {
        Self::from_validated(bytes, protocol::decode_for_dispatch(bytes, previous)?)
    }
    fn from_frontend(validated: protocol::ValidatedRequest) -> Option<Self> {
        let frontend = validated.frontend?;
        let upload = match (frontend.operation.0, frontend.desktop.as_ref(), frontend.tuning.as_ref()) {
            (27, Some(contract::PanelDesktopRequest::PanelImportIcc(value)), _) => value.bytes,
            (34, _, Some(value)) if value.action.0 == 9 => value.bytes?,
            _ => 0,
        };
        Some(Self {
            admission: validated.admission, typed: validated.typed,
            frontend: Some(frontend),
            #[cfg(test)]
            document: Value::Null,
            upload: usize::try_from(upload).ok()?,
        })
    }
    // Only explicit Base offline checks retain the original interpretation.
    // A rejected Contract2 frame never retries this path.
    #[cfg(test)]
    fn from_validated(bytes: &[u8], validated: protocol::ValidatedRequest) -> Option<Self> {
        let admission = validated.admission;
        let document: Value = serde_json::from_slice(bytes).ok()?;
        let upload = match (
            admission.operation,
            document["Desktop"]["Command"].as_str(),
            document["Tuning"]["Action"].as_i64(),
        ) {
            (27, Some("icc-import"), _) => document["Desktop"]["Bytes"].as_u64()?,
            (34, _, Some(9)) => document["Tuning"]["Bytes"].as_u64()?,
            _ => 0,
        };
        Some(Self {
            admission,
            typed: validated.typed,
            frontend: None,
            document,
            upload: usize::try_from(upload).ok()?,
        })
    }
}
// Candidate read boundary: one full upload finishes before the framing reader
// can consume the next root. The authenticated caller supplies the unchanged
// original 10-second pipe read, while fixtures supply a bounded byte stream.
#[cfg(feature = "visual-boundary1")]
pub(super) fn receive_upload(
    request: &Request,
    read: impl FnOnce(&mut [u8]) -> Result<(), String>,
) -> Result<Option<Vec<u8>>, String> {
    if request.upload == 0 { return Ok(None); }
    let mut data = vec![0; request.upload];
    read(&mut data)?;
    Ok(Some(data))
}
pub fn wake_compact(client: &Client, remembered: Option<bool>) -> bool {
    let state = client.raw_read();
    match state.preferences.wake_mode.as_str() {
        Some("mini") => true,
        Some("full") => false,
        _ => remembered
            .or_else(|| state.last_mini)
            .unwrap_or(false),
    }
}
pub fn snapshot(client: &Client) -> Value {
    let state = client.raw_read();
    let plugins = client.plugins.projection();
    let revision = client.update_revision();
    let update = client.update_snapshot();
    super::projection::project_wire_snapshot(&state, plugins, revision, update)
}
pub fn result(id: i64, outcome: i32) -> Value {
    json!({"Version":15,"Kind":4,"RequestId":id,"Outcome":outcome})
}

// Only actual frontend admission chooses the migrated domain. In particular,
// op27 alone cannot distinguish white lighting from an unmigrated Desktop action.
pub(super) enum FrontendDenial { StaleLease, NotReady }
pub(super) fn denied(request: &Request, denial: FrontendDenial) -> Result<Value, String> {
    let (settlement, code, message) = match denial {
        FrontendDenial::StaleLease => (8, 4, "UI已交接，操作未受理。"),
        FrontendDenial::NotReady => (9, 5, "原生后台尚未就绪"),
    };
    let mut frame = result(request.admission.id, code);
    frame["Message"] = json!(message);
    if representative_action(request).is_some() {
        frame["ResultFacts"] = json!(PanelResultFacts {
            settlement: PanelRequestSettlement(settlement), device: PanelDeviceExecution(1),
            persistence: PanelPersistenceFact { state: PanelPersistenceState(2),
                target: None, write_attempted: None },
            readback_observed: None, gpu_readback: None,
            error: Some(message.into()), warning: None,
        });
    }
    validate_result(request, &frame)?;
    Ok(frame)
}

fn bounded_text(text: Option<&str>, empty: &str) -> Option<String> {
    text.map(|text| {
        let mut units = 0;
        let mut bounded = String::new();
        for ch in text.chars().map(|ch| if ch == '\0' { '\u{fffd}' } else { ch }) {
            if units + ch.len_utf16() > 1024 { break; }
            bounded.push(ch);
            units += ch.len_utf16();
        }
        if bounded.trim().is_empty() { empty.into() } else { bounded }
    })
}

fn project_facts(facts: &SettlementFacts, error: Option<String>, warning: Option<String>) -> PanelResultFacts {
    let settlement = match facts.settlement {
        RequestSettlement::Completed => 1,
        RequestSettlement::DeniedBusy => 2,
        RequestSettlement::DeniedClosing => 3,
        RequestSettlement::DeniedCancelled => 4,
        RequestSettlement::WaitCancelledOrTimedOut => 5,
        RequestSettlement::WaitChannelClosing => 6,
        RequestSettlement::WaitChannelDisconnected => 7,
    };
    let (device, readback_observed) = match facts.device {
        DeviceExecution::NotRun => (1, None),
        DeviceExecution::Skipped => (2, None),
        DeviceExecution::CommandSent { readback_observed } => (3, readback_observed.map(i32::from)),
        DeviceExecution::ReadbackConfirmed => (4, None),
        DeviceExecution::Rejected => (5, None),
        DeviceExecution::Unknown => (6, None),
    };
    let target = |target| PanelPersistenceTarget(match target {
        PersistenceTarget::BatteryTargetFile => 1,
        PersistenceTarget::GpuBootCheckpoint => 2,
        PersistenceTarget::GpuBootAndPreferences => 3,
    });
    let (state, target, write_attempted) = match facts.persistence {
        PersistenceFact::NotApplicable => (1, None, None),
        PersistenceFact::NotAttempted => (2, None, None),
        // Saved has no physical-write boolean in the actual receipt.
        PersistenceFact::Saved(value) => (3, Some(target(value)), None),
        PersistenceFact::Failed { target: value, write_attempted } =>
            (4, Some(target(value)), Some(write_attempted)),
        PersistenceFact::Unknown => (5, None, None),
    };
    PanelResultFacts {
        settlement: PanelRequestSettlement(settlement), device: PanelDeviceExecution(device),
        persistence: PanelPersistenceFact { state: PanelPersistenceState(state), target, write_attempted },
        readback_observed,
        gpu_readback: facts.gpu_readback.map(|stage| PanelGpuReadbackStage(match stage {
            GpuReadback::Firmware => 1, GpuReadback::Runtime => 2,
        })), error, warning,
    }
}

fn validate_result(request: &Request, frame: &Value) -> Result<(), String> {
    let original = request.frontend.as_ref().ok_or("缺少已验证的原面板请求")?;
    let result = contract::PanelFrame::deserialize(frame)
        .map_err(|e| format!("面板回执结构无效：{e}"))?;
    if !contract::valid_result_for_request(original, &result) {
        return Err("面板回执与原请求契约不符，结果未知".into());
    }
    Ok(())
}

// The historical offline exports still use project_receipt's compatibility
// projection. Only this actual request path adds facts; it never infers them
// from the lossy legacy Outcome, nor changes the receipt or its audit shape.
pub(super) fn project_request_receipt(request: &Request, receipt: Receipt) -> Result<(i32, Value), String> {
    let projected = if representative_action(request).is_some() {
        let facts = receipt.facts().ok_or("代表域回执缺少实际事实，结果未知")?;
        Some(project_facts(facts,
            bounded_text(receipt.message.as_deref(), "操作失败，详细信息不可用。"),
            bounded_text(receipt.warning.as_deref(), "操作存在提示，详细信息不可用。")))
    } else { None };
    let (code, mut frame) = project_receipt(request.admission.id, request.admission.operation, receipt);
    if let Some(facts) = projected {
        frame.as_object_mut().unwrap().remove("Message");
        if let Some(message) = facts.error.as_ref().or(facts.warning.as_ref()) {
            frame["Message"] = json!(message);
        }
        frame["ResultFacts"] = json!(facts);
    }
    validate_result(request, &frame)?;
    Ok((code, frame))
}
fn outcome(receipt: &Receipt) -> i32 {
    // Wire v15 intentionally merges Skipped into Applied and Closing/Cancelled
    // into Busy. Keep the original actor outcome in audit; these codes alone
    // cannot prove that a write ran or that cancelling a wait cancelled a write.
    match receipt.effective_outcome() {
        Outcome::Applied | Outcome::Skipped => 1,
        Outcome::ReadbackConfirmed => 2,
        Outcome::CommandSent => 3,
        Outcome::Rejected => 4,
        Outcome::Busy | Outcome::Closing | Outcome::Cancelled => 5,
        Outcome::Unknown => 6,
        Outcome::ConfigurationSaved => 9,
        Outcome::ConfigurationSaveFailed => 10,
    }
}
fn execute(client: &Client, command: Command) -> Receipt {
    match client.submit(command, true) {
        Ok(pending) => pending.wait(),
        Err(receipt) => receipt,
    }
}
// One pure representative-domain selection controls both command execution
// and ResultFacts projection, including the candidate's already decoded root.
fn representative_action(request: &Request) -> Option<Command> {
    if let Some(action) = request.typed {
        return Some(match action {
            protocol::TypedAction::Battery(value) => Command::Battery(value.percent()),
            protocol::TypedAction::ReadGpu => Command::ReadGpu,
            protocol::TypedAction::SelectGpu(value) => Command::SelectGpu {
                target: value.target, expected: value.expected,
            },
            protocol::TypedAction::KeyboardWhite(level) => Command::KeyboardWhite(level),
        });
    }
    #[cfg(feature = "visual-boundary1")]
    let value = request.frontend.as_ref()?;
    // The candidate strict root is already validated. Derive exactly the same
    // four private typed commands as protocol::decode_frontend_for_dispatch;
    // execution still uses the original single actor and dispatch below.
    #[cfg(feature = "visual-boundary1")]
    match value.operation.0 {
        4 => return Some(Command::Battery(value.value? as u8)),
        8 => return Some(Command::ReadGpu),
        9 => return Some(Command::SelectGpu { target: value.value?, expected: value.expected? }),
        27 => if let Some(contract::PanelDesktopRequest::PanelSetMonochrome(v)) = value.desktop.as_ref() {
            return Some(Command::KeyboardWhite(v.level as u8));
        },
        _ => {}
    }
    None
}
pub(super) fn action(request: &Request) -> Option<Command> {
    let Some(value) = request.frontend.as_ref() else {
        #[cfg(test)]
        return base_action(request);
        #[cfg(not(test))]
        return None;
    };
    if let Some(command) = representative_action(request) { return Some(command); }
    Some(match value.operation.0 {
        1 => Command::Takeover,
        2 => Command::Release,
        3 => Command::Factory { mode: u8::try_from(value.value?).ok()?, dc_confirmed: true },
        5 => Command::ToggleBoost,
        6 => Command::ToggleAwake,
        10 => Command::ReadSwitches,
        11 => Command::ToggleCamera,
        12 => Command::ToggleMicrophone,
        13 => Command::ToggleWinLock,
        14..=17 => Command::ToggleOverviewSwitch((value.operation.0 - 13) as u32),
        18 => Command::ReadDisplay,
        19 => Command::Brightness(u8::try_from(value.value?).ok()?),
        20 => Command::BeginRefresh {
            target: u32::try_from(value.value?).ok()?,
            expected: u32::try_from(value.expected?).ok()?,
        },
        21 | 22 => Command::FinishRefresh {
            id: String::from(value.trial_id.as_ref()?.clone()), keep: value.operation.0 == 21,
        },
        23 => Command::LoadBackgroundPlugins,
        24 => Command::StopBackgroundPlugins,
        25 => Command::SetOsdEnabled(value.value? == 1),
        26 => {
            let appearance = value.osd_appearance.as_ref()?;
            Command::SetOsdAppearance {
                theme: appearance.theme.clone(), scale: appearance.scale,
                position: appearance.position.clone(), motion: appearance.motion.clone(),
            }
        },
        27 => Command::Desktop { request: value.desktop.as_ref()?.clone(), upload: None },
        28 => Command::Plugins(
            super::plugins::plugin_command(value.plugin.as_ref()?)?,
        ),
        29 => Command::CommitPanelPreference(
            super::panel_settings::preference_edit(value.preference.as_ref()?)?,
        ),
        30 => Command::CommitPanelLayout(
            super::panel_settings::layout_edit(value.layout.as_ref()?)?,
        ),
        32 => Command::DeclaredFnLock(value.value? == 1),
        33 => Command::PresentationDemand(u8::try_from(value.demand?.0).ok()?),
        34 => Command::TuningEditor {
            request: super::hardware::tuning_command(value.tuning.as_ref()?)?, upload: None,
        },
        35 => Command::Maintenance(
            super::runtime::maintenance_command(value.maintenance.as_ref()?)?,
        ),
        36 => Command::Application(
            super::updates::application_command(value.application.as_ref()?)?,
        ),
        _ => return None,
    })
}

// Explicit frozen Base offline mapping only, never a production fallback.
#[cfg(test)]
fn base_action(request: &Request) -> Option<Command> {
    if let Some(action) = request.typed {
        return Some(match action {
            protocol::TypedAction::Battery(value) => Command::Battery(value.percent()),
            protocol::TypedAction::ReadGpu => Command::ReadGpu,
            protocol::TypedAction::SelectGpu(value) => Command::SelectGpu {
                target: value.target, expected: value.expected,
            },
            protocol::TypedAction::KeyboardWhite(level) => Command::KeyboardWhite(level),
        });
    }
    let value = &request.document;
    let number = || value["Value"].as_u64();
    let text = |v: &Value, key: &str| v[key].as_str().map(str::to_owned);
    Some(match request.admission.operation {
        1 => Command::Takeover,
        2 => Command::Release,
        3 => Command::Factory {
            mode: u8::try_from(number()?).ok()?,
            dc_confirmed: true,
        },
        5 => Command::ToggleBoost,
        6 => Command::ToggleAwake,
        10 => Command::ReadSwitches,
        11 => Command::ToggleCamera,
        12 => Command::ToggleMicrophone,
        13 => Command::ToggleWinLock,
        14..=17 => Command::ToggleOverviewSwitch((request.admission.operation - 13) as u32),
        18 => Command::ReadDisplay,
        19 => Command::Brightness(u8::try_from(number()?).ok()?),
        20 => Command::BeginRefresh {
            target: u32::try_from(number()?).ok()?,
            expected: u32::try_from(value["Expected"].as_u64()?).ok()?,
        },
        21 | 22 => Command::FinishRefresh {
            id: text(value, "TrialId")?,
            keep: request.admission.operation == 21,
        },
        23 => Command::LoadBackgroundPlugins,
        24 => Command::StopBackgroundPlugins,
        28 => {
            let plugin: contract::PanelPluginRequest =
                serde_json::from_value(value.get("Plugin")?.clone()).ok()?;
            Command::Plugins(super::plugins::plugin_command(&plugin)?)
        },
        25 => Command::SetOsdEnabled(number()? == 1),
        26 => {
            let v = &value["OsdAppearance"];
            Command::SetOsdAppearance {
                theme: text(v, "Theme")?,
                scale: i32::try_from(v["Scale"].as_i64()?).ok()?,
                position: text(v, "Position")?,
                motion: text(v, "Motion")?,
            }
        }
        27 => Command::Desktop {
            request: serde_json::from_value(value["Desktop"].clone()).ok()?,
            upload: None,
        },
        29 => {
            // The explicit Base test profile bridges only its validated payload.
            let preference: contract::PanelPreferenceRequest =
                serde_json::from_value(value["Preference"].clone()).ok()?;
            Command::CommitPanelPreference(super::panel_settings::preference_edit(&preference)?)
        },
        30 => {
            let layout: contract::PanelLayoutEdit =
                serde_json::from_value(value["Layout"].clone()).ok()?;
            Command::CommitPanelLayout(super::panel_settings::layout_edit(&layout)?)
        },
        32 => Command::DeclaredFnLock(number()? == 1),
        33 => Command::PresentationDemand(u8::try_from(value["Demand"].as_u64()?).ok()?),
        35 => {
            let maintenance: contract::PanelMaintenanceRequest =
                serde_json::from_value(value["Maintenance"].clone()).ok()?;
            Command::Maintenance(super::runtime::maintenance_command(&maintenance)?)
        },
        36 => {
            let application: contract::PanelApplicationRequest =
                serde_json::from_value(value["Application"].clone()).ok()?;
            Command::Application(super::updates::application_command(&application)?)
        },
        34 => {
            let tuning: contract::PanelTuningRequest =
                serde_json::from_value(value["Tuning"].clone()).ok()?;
            Command::TuningEditor {
                request: super::hardware::tuning_command(&tuning)?, upload: None,
            }
        },
        _ => return None,
    })
}
pub fn dispatch(client: &Client, request: &Request, upload: Option<&[u8]>) -> Result<Value, String> {
    dispatch_using(client,request,upload,|command|execute(client,command))
}
#[cfg(feature = "visual-boundary1")]
pub(super) fn dispatch_candidate(
    client:&Client,request:&Request,upload:Option<&[u8]>,
    closed:&std::sync::atomic::AtomicBool,
    cancellation:&std::sync::Mutex<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>>,
)->Result<Value,String>{
    use std::sync::atomic::Ordering;
    dispatch_using(client,request,upload,|command|{
        if closed.load(Ordering::Acquire){
            return Receipt::from_facts(SettlementFacts::denied(RequestSettlement::DeniedCancelled));
        }
        match client.submit(command,true){
            Ok(pending)=>{
                let flag=pending.cancellation_handle();
                {
                    let mut current=cancellation.lock().unwrap_or_else(|e|e.into_inner());
                    *current=Some(flag);
                    if closed.load(Ordering::Acquire){pending.cancel_before_admission();}
                }
                let receipt=pending.wait();
                *cancellation.lock().unwrap_or_else(|e|e.into_inner())=None;
                receipt
            }
            Err(receipt)=>receipt,
        }
    })
}
fn dispatch_using(
    client:&Client,request:&Request,upload:Option<&[u8]>,
    mut execute:impl FnMut(Command)->Receipt,
)->Result<Value,String>{
    // Device operations enter only after Contract2 admission and the paired
    // controller's lease check; op37 is settled by that ownership coordinator.
    if !client.raw_read().initialized {
        return denied(request, FrontendDenial::NotReady);
    }
    let command = action(request);
    // Revoke before waiting for the actor. Queued plugin commands cannot outrun consent withdrawal.
    if let Some(Command::Plugins(p)) = &command {
        match p {
            super::plugins::PluginCommand::Disable(target)
            | super::plugins::PluginCommand::Revoke(target) =>
                client.plugins.revoke(&target.id, &target.digest),
            super::plugins::PluginCommand::CloseViews => client.plugins.close_views(),
            _ => {}
        }
    } else if matches!(&command, Some(Command::StopBackgroundPlugins)) {
        client.plugins.stop();
    }
    let receipt = match command {
        Some(Command::Desktop { request, .. }) => execute(
            Command::Desktop {
                request,
                upload: upload.map(|v| v.to_vec()),
            },
        ),
        Some(Command::TuningEditor { request, .. }) => execute(
            Command::TuningEditor {
                request,
                upload: upload.map(|v| v.to_vec()),
            },
        ),
        Some(command) => execute(command),
        None => Receipt::error(Outcome::Rejected, "原生开发目标尚未接通此操作"),
    };
    let (code, mut frame) = project_request_receipt(request, receipt)?;
    if request.admission.operation == 20 && code == 2 {
        let state = client.raw_read();
        let trial = state.display.trial.as_ref();
        if let Some(deadline) = trial.and_then(|t|u64::try_from(t.deadline_unix_ms).ok()).and_then(utc_iso) {
            frame["Outcome"] = json!(8);
            let trial = trial.unwrap();
            frame["Trial"] = json!({"Id":trial.id,"Target":trial.target,"Deadline":deadline});
        } else {
            frame["Outcome"] = json!(6);
            frame["Message"] = json!("刷新率确认票据未读取");
        }
    }
    // The projected frame is already validated. Only op20 may change it above;
    // preserve its initial and final gates, including the original error order.
    if request.admission.operation == 20 {
        validate_result(request, &frame)?;
    }
    Ok(frame)
}

/// The existing wire projection, shared by dispatch and offline contract output.
/// No session, transport, file or hardware access occurs here.
pub(super) fn project_receipt(id: i64, operation: i32, receipt: Receipt) -> (i32, Value) {
    let code = outcome(&receipt);
    // OSD saves (25/26) project ConfigurationSaved as Applied. Refresh trials
    // below project readback as TrialStarted only with a valid deadline; otherwise
    // Unknown. Detached is synthesized by panel transport, not hardware Outcome.
    let code = if code == 9 && matches!(operation, 25 | 26) {
        1
    } else {
        code
    };
    let mut frame = result(id, code);
    if let Some(Value::Object(mut payload)) = receipt.payload {
        for key in ["Desktop", "Tuning", "Plugins", "Maintenance", "Application"] {
            if let Some(value) = payload.remove(key) {
                frame[key] = value;
            }
        }
    }
    // The single bounded Message prefers an error over a warning; detailed
    // business evidence (including device-applied/save-failed) remains in audit.
    if let Some(message) = receipt.message.or(receipt.warning) {
        frame["Message"] = json!(message.chars().take(1024).collect::<String>());
    }
    (code, frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_plugin_body_reaches_the_actor() {
        for body in [
            json!({"Operation":8}),
            json!({"Operation":4,"Target":{"Id":"sample","Digest":"a".repeat(64)}}),
        ] {
            let bytes = serde_json::to_vec(
                &json!({"Version":15,"Id":1,"Operation":28,"Plugin":body,"FrontendLease":1}),
            )
            .unwrap();
            let without_lease = serde_json::to_vec(
                &json!({"Version":15,"Id":1,"Operation":28,"Plugin":body}),
            ).unwrap();
            assert!(Request::decode(&without_lease, 0).is_none());
            let request = Request::decode(&bytes, 0).unwrap();
            match action(&request) {
                Some(Command::Plugins(crate::resident::plugins::PluginCommand::OpenViews)) =>
                    assert_eq!(body["Operation"], 8),
                Some(Command::Plugins(crate::resident::plugins::PluginCommand::Revoke(target))) => {
                    assert_eq!(body["Operation"], 4);
                    assert_eq!(body["Target"], json!({"Id":target.id,"Digest":target.digest}));
                },
                _ => panic!("validated plugin request did not reach the plugin command"),
            }
        }
    }
}
pub(super) use openrevo_readonly::time::utc_iso;

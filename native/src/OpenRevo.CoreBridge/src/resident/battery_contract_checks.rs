//! One offline exporter for the shared battery cases. Device observations are
//! substituted; only decoding, settlement, isolated files and projection run.
use super::*;
use crate::resident::{crypto, panel_wire, protocol, runtime};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

fn session(directory: PathBuf, classic: bool, percent: Option<u8>) -> HardwareSession {
    let mut owner = HardwareSession::new(directory, false);
    owner.admission = json!({"ready":true,"classic_ec":classic,"capabilities":{"battery":true}});
    owner.mode = Some(1);
    if classic {
        owner.state = Some(ControlState {
            project:16, platform:0, support1:161, support2:148, fan_clamp:0, power_status:0,
        });
        owner.battery_state = percent.map(|percent| BatteryState {
            upper:0, lower:0, battery_mode:9, battery_limit_reached:false,
        }.desired(percent));
    } else {
        owner.delegated_active = true;
    }
    owner
}

fn snapshot(owner: &HardwareSession, revision: i64) -> Value {
    let client = runtime::fixture_client(owner.root.clone(), json!({
        "Revision":revision,"Initialized":true,"Active":owner.active(),"Mode":owner.mode,
        "Admission":owner.admission,"BatteryWritable":owner.supports("battery"),
        "BatteryLimit":owner.battery_limit(),
        "PanelPreferences":{"TrayContents":"performance,gpu,battery,panel"}
    }));
    panel_wire::snapshot(&client)
}

#[test]
fn battery_contract_export() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap();
    let source_path = project.join("native/contracts/battery-limit/v1/cases.json");
    let bytes = fs::read(&source_path).unwrap();
    let source: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(source["SchemaVersion"], 1);
    assert_eq!(source["Action"]["Operation"], protocol::SET_BATTERY_LIMIT);
    let source_hash = crypto::reader(&mut bytes.as_slice(), bytes.len() as u64).unwrap().0;
    let scratch = project.join(".build/battery-contract-checks");
    fs::create_dir_all(&scratch).unwrap();
    let scratch = fs::canonicalize(scratch).unwrap();
    let mut produced = Vec::new();

    for case in source["Cases"].as_array().unwrap() {
        let id = case["Id"].as_str().unwrap();
        let request_bytes = case["RawRequest"].as_str().map(|s| s.as_bytes().to_vec())
            .unwrap_or_else(|| serde_json::to_vec(&case["Request"]).unwrap());
        let previous = case["PreviousRequestId"].as_i64().unwrap_or(0);
        let decoded = panel_wire::Request::decode_base(&request_bytes, previous);
        assert_eq!(decoded.is_some(), case["Expected"]["Decoded"].as_bool().unwrap(), "{id}");
        // The retained ABI validator accepts the same bytes without changing its output type.
        assert_eq!(protocol::decode_after(&request_bytes, previous).is_some(), decoded.is_some());
        let Some(request) = decoded else {
            produced.push(json!({"Id":id,"Scenario":case["Scenario"],"Decoded":false,
                "RawRequest":String::from_utf8(request_bytes).unwrap(),"WireFrames":[],
                "StructuralEffect":"request rejected before dispatch; no Result frame"}));
            continue;
        };
        let percent = match panel_wire::action(&request).unwrap() {
            runtime::Command::Battery(percent) => percent,
            _ => panic!("{id}: not the battery command"),
        };
        let directory = scratch.join(id);
        fs::create_dir_all(&directory).unwrap();
        let classic = case["Backend"] == "classic";
        let mut owner = session(directory.clone(), classic, classic.then_some(60));
        let mut saved_percent = None;
        let mut save_succeeded = None;
        let phase = case["Phase"].as_str().unwrap();
        let receipt = match phase {
            "save-ok" | "save-failed" => {
                // This is the explicit substitute for a successful EC transaction.
                owner.battery_state = Some(BatteryState {
                    upper:0, lower:0, battery_mode:9, battery_limit_reached:false,
                }.desired(percent));
                let mut receipt = owner.finish_battery(Ok(Outcome::ReadbackConfirmed), true, None);
                let target: Target = serde_json::from_value(json!({
                    "schema":1,"device":{"board":"offline-fixture","product":"offline-fixture",
                    "bios":"offline-fixture","project":16,"platform":0},
                    "support1":161,"support2":148,"percent":percent
                })).unwrap();
                if phase == "save-failed" {
                    let invalid_root = scratch.join(format!("{id}.not-a-directory"));
                    fs::write(&invalid_root, b"offline filesystem failure").unwrap();
                    owner.root = invalid_root;
                }
                let saved = target.save(&owner.root);
                save_succeeded = Some(saved.is_ok());
                if saved.is_ok() {
                    saved_percent = Target::read(&owner.root).unwrap().map(|record| record.percent);
                }
                owner.finish_target_save(&mut receipt, saved);
                receipt
            }
            "command-sent" => {
                // HAL success is substituted; declared_control has no readback/Target save.
                owner.finish_battery(Ok(Outcome::CommandSent), true, None)
            }
            "prewrite-rejected" => owner.finish_battery(Err("offline prewrite refusal".into()), false, None),
            "faulted-rejected" => {
                let _ = owner.finish_battery(Err("offline prior transaction failure".into()), true, None);
                // Guaranteed early fault guard: this call cannot reach a hardware executor.
                owner.battery(percent)
            }
            "write-unknown" => owner.finish_battery(Err("offline transaction failure".into()), true, None),
            _ => panic!("unknown fixture phase {phase}"),
        };
        let internal = json!({"RequestedPercent":percent,"DeviceReadbackPercent":owner.battery_limit(),
            "SavedTargetPercent":saved_percent,"SaveSucceeded":save_succeeded,
            "BatteryFaulted":owner.battery_faulted,"HardwareAndIdentitySubstituted":true,
            "ActorOrHardwareExecutorStarted":false,"Receipt":receipt});
        let (_, mut frame) = panel_wire::project_receipt(request.admission.id,
            request.admission.operation, receipt);
        frame["Snapshot"] = snapshot(&owner, 12);
        let expected = &case["Expected"];
        assert_eq!(frame["Outcome"], expected["WireOutcome"], "{id}");
        assert_eq!(frame["Snapshot"]["BatteryLimit"], expected["BatteryLimit"], "{id}");
        assert_eq!(frame["Snapshot"]["CanSetBatteryLimit"], expected["CanSetBatteryLimit"], "{id}");
        assert_eq!(frame["Message"], expected["Message"], "{id}");
        assert_eq!(internal["SavedTargetPercent"], expected["SavedTargetPercent"], "{id}");
        produced.push(json!({"Id":id,"Scenario":case["Scenario"],"Backend":case["Backend"],
            "Decoded":true,"RawRequest":String::from_utf8(request_bytes).unwrap(),
            "CorePrivateEvidence":internal,"WireFrames":[frame],"Expected":expected}));
    }

    let warning = produced.iter().find(|c| c["Id"] == "BAT-02-save-failed").unwrap()
        ["WireFrames"][0]["Message"].as_str().unwrap().to_owned();
    let sequence = &source["StateSequence"];
    let mut pushes = Vec::new();
    let mut results = Vec::new();
    let mut compact = Vec::new();
    for (index, state) in sequence["States"].as_array().unwrap().iter().enumerate() {
        let owner = session(scratch.clone(), true, Some(state["BatteryLimit"].as_u64().unwrap() as u8));
        let state = snapshot(&owner, state["Revision"].as_i64().unwrap());
        let push = json!({"Version":15,"Kind":2,"Snapshot":state});
        let mut receipt = Receipt::new(Outcome::ReadbackConfirmed);
        if index == 1 { receipt.warning = Some(warning.clone()); }
        let (_, mut result) = panel_wire::project_receipt(501 + index as i64, 4, receipt.clone());
        result["Snapshot"] = state;
        let (_, short) = panel_wire::project_receipt(601 + index as i64, 4, receipt);
        let expectation = json!({"CurrentRevision":sequence["ExpectedCurrentRevision"][index],
            "CurrentBatteryLimit":sequence["ExpectedCurrentBatteryLimit"][index]});
        pushes.push(json!({"Frame":push,"Expected":expectation}));
        results.push(json!({"PendingRequestId":501 + index as i64,"Frame":result,
            "Expected":expectation,"RetainSaveWarning":index == 1}));
        compact.push(json!({"Frame":push,"Expected":expectation}));
        compact.push(json!({"PendingRequestId":601 + index as i64,"Frame":short,
            "Expected":expectation,"RetainSaveWarning":index == 1,"SnapshotSource":"PanelClient reader cache"}));
    }
    assert_eq!(pushes[0]["Frame"], pushes[2]["Frame"], "duplicate revision has identical content");
    let wrong = &sequence["WrongResultRequestId"];
    let (_, wrong_result) = panel_wire::project_receipt(wrong["Received"].as_i64().unwrap(), 4,
        Receipt::new(Outcome::ReadbackConfirmed));

    // The shared extraction also preserves the existing result table and OSD exception.
    for (outcome, code) in [(Outcome::Applied,1),(Outcome::Skipped,1),
        (Outcome::ReadbackConfirmed,2),(Outcome::CommandSent,3),(Outcome::Rejected,4),
        (Outcome::Busy,5),(Outcome::Closing,5),(Outcome::Cancelled,5),(Outcome::Unknown,6),
        (Outcome::ConfigurationSaved,9),(Outcome::ConfigurationSaveFailed,10)] {
        assert_eq!(panel_wire::project_receipt(1,4,Receipt::new(outcome)).0, code);
    }
    for operation in [25,26] {
        assert_eq!(panel_wire::project_receipt(1,operation,Receipt::new(Outcome::ConfigurationSaved)).0,1);
    }
    let mut long = Receipt::new(Outcome::ReadbackConfirmed);
    long.message = Some("错".repeat(1100));
    long.warning = Some("warning must not replace message".into());
    long.payload = Some(json!({"Desktop":{},"Tuning":{},"Plugins":{},"Maintenance":{},"Application":{},"Ignored":{}}));
    let (_, frame) = panel_wire::project_receipt(7,4,long);
    assert_eq!(frame["RequestId"],7);
    assert_eq!(frame["Message"].as_str().unwrap().chars().count(),1024);
    for field in ["Desktop","Tuning","Plugins","Maintenance","Application"] { assert!(frame.get(field).is_some()); }
    assert!(frame.get("Ignored").is_none());

    let output = json!({"SchemaVersion":1,"Action":source["Action"],"SourcePath":source_path,
        "SourceSha256":source_hash,"EvidenceLimits":source["EvidenceLimits"],
        "ProductionBoundariesExecuted":["protocol::decode_after/decode_for_dispatch",
            "panel_wire::Request::decode_base/action/project_receipt/snapshot",
            "HardwareSession::finish_battery/finish_target_save","Target::save/read (isolated files)"],
        "NotExecuted":["Actor/queue execution","hardware transaction","device identity probe",
            "pipe transport","WinUI/Full/Mini consumers","tray window","PluginWorker"],
        "Cases":produced,"Sequences":[
            {"Id":"BAT-05-push","Scope":sequence["Scope"],"Events":pushes},
            {"Id":"BAT-05-result-snapshot","Scope":sequence["Scope"],"Events":results},
            {"Id":"BAT-05-compact-result","Scope":sequence["Scope"],"Events":compact}],
        "ProtocolCases":[{"Id":"BAT-05-wrong-request-id","PendingRequestId":wrong["Pending"],
            "Frame":wrong_result,"ExpectedProtocolError":wrong["ExpectProtocolError"]}],
        "SharedProjectionChecks":"outcomes, 25/26, RequestId, five payloads, message priority and 1024 characters passed"});
    let output_path = project.join("evidence/rc-111-battery-contract/core-output.v1.json");
    fs::write(&output_path, serde_json::to_vec_pretty(&output).unwrap()).unwrap();
    println!("{}", output_path.display());
}

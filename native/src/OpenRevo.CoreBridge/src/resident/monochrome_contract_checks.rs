//! Shared white-light output. Hardware results/timestamps are explicit inputs;
//! decoding, admission, settlement, observation transfer and projection are real.
use super::*;
use crate::resident::{crypto, panel_wire, protocol, runtime};
use openrevo_core::hal::declarative::model_manifest::KeyboardCapability;
use std::{fs, path::Path};

fn optional_level(value: &Value) -> Option<u8> {
    value.as_u64().map(|v| u8::try_from(v).unwrap())
}
fn switches_frame(owner: &HardwareSession, switches: &Value, revision: i64) -> Value {
    let client = runtime::fixture_client(owner.root.clone(), json!({
        "Revision":revision,"Initialized":true,"Active":owner.active(),"Mode":owner.mode,
        "Admission":owner.admission,"Switches":switches,
        "PanelPreferences":{"TrayContents":"performance,gpu,battery,panel"}
    }));
    panel_wire::snapshot(&client)
}

#[test]
fn monochrome_contract_export() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap();
    let source_path = project.join("native/contracts/monochrome-backlight/v1/cases.json");
    let source_bytes = fs::read(&source_path).unwrap();
    let source: Value = serde_json::from_slice(&source_bytes).unwrap();
    let source_hash = crypto::bytes(&source_bytes).unwrap();
    let scratch = project.join(".build/monochrome-contract-checks");
    fs::create_dir_all(&scratch).unwrap();
    let scratch = fs::canonicalize(scratch).unwrap();
    let capability: KeyboardCapability = serde_json::from_value(source["WriteKeyboardCapability"].clone()).unwrap();
    let levels = capability.monochrome_levels();
    assert_eq!(levels, vec![0,1,2]);
    let mut capabilities = Vec::new();
    for case in source["CapabilityCases"].as_array().unwrap() {
        let capability: KeyboardCapability = serde_json::from_value(case["Capability"].clone()).unwrap();
        let actual = capability.monochrome_levels();
        assert_eq!(json!(actual), case["ExpectedLevels"], "{}", case["Id"]);
        capabilities.push(json!({"Id":case["Id"],"Levels":actual,
            "ProductionBoundary":"KeyboardCapability::monochrome_levels"}));
    }

    let mut produced = Vec::new();
    for case in source["Cases"].as_array().unwrap() {
        let raw = serde_json::to_vec(&case["Request"]).unwrap();
        let decoded = panel_wire::Request::decode_base(&raw, 0).unwrap();
        assert!(protocol::decode_after(&raw, 0).is_some());
        let command = panel_wire::action(&decoded).unwrap();
        let mode = case["Mode"].as_str().unwrap();
        if mode == "poll" { assert!(matches!(command, runtime::Command::ReadSwitches)); }
        else if mode == "write" { assert!(matches!(command, runtime::Command::KeyboardWhite(_))); }
        else { assert!(matches!(command, runtime::Command::Desktop { .. })); }
        let active = case["ActiveBefore"].as_bool().unwrap();
        let classic = case["Classic"].as_bool().unwrap();
        let writable = case["Writable"].as_bool().unwrap();
        let write_levels: &[u8] = if writable { &levels } else { &[] };
        let requested = case["Target"].as_u64().unwrap();
        let observed = &case["Observation"];
        let actual = optional_level(&observed["Level"]);
        let mut owner = HardwareSession::new(scratch.clone(), false);
        owner.delegated_active = active;
        owner.mode = Some(1);
        owner.admission = json!({"ready":true,"classic_ec":classic,
            "monochrome_control":writable,"capabilities":{}});
        let mut switches = case["BeforeSwitches"].clone();
        let before = switches_frame(&owner, &switches, 10);
        let mut attempted = false;
        let result = if mode == "write" {
            monochrome_target(active, classic, requested, write_levels).and_then(|target| {
                attempted = true;
                if case["WriteFailure"] == true { Err("offline white send failure".into()) }
                else { Ok(monochrome_write_outcome(target, actual)) }
            })
        } else {
            Ok(if mode == "read" { Outcome::Applied } else { Outcome::ReadbackConfirmed })
        };
        let mut receipt = owner.finish(result, attempted);
        let mut desktop = DesktopState::default();
        // Begin the command with no carried observation, exactly like the actor.
        desktop.clear_monochrome_observation();
        if observed["Taken"] == true {
            desktop.monochrome_observation = Some(MonochromeObservation {
                level: actual, at: observed["CompletedAt"].as_str().map(str::to_owned),
            });
        }
        let keyboard = if mode == "poll" || classic { Value::Null } else {
            monochrome_keyboard_value(owner.active(), write_levels, actual)
        };
        if mode != "poll" && !classic {
            receipt.payload = Some(json!({"Desktop":{"Lighting":{"Keyboard":keyboard,"Zones":[]}}}));
        }
        desktop.apply_monochrome_observation(&mut switches,
            mode == "write" && matches!(receipt.outcome, Outcome::Unknown));
        assert_eq!(switches["MonochromeLevel"], case["Expected"]["SwitchLevel"], "{}", case["Id"]);
        assert_eq!(switches["MonochromeAt"], case["Expected"]["SwitchAt"], "{}", case["Id"]);
        assert_eq!(json!(owner.faulted), case["Expected"]["Faulted"], "{}", case["Id"]);
        if mode != "poll" {
            assert_eq!(keyboard["MonochromeReadback"], case["Expected"]["KeyboardReadback"], "{}", case["Id"]);
        }
        let evidence = json!({"ObservationTaken":observed["Taken"],"ObservationOrigin":observed["Origin"],
            "HardwareFaulted":owner.faulted,"ActiveAfter":owner.active(),"AttemptedWriteInput":attempted,
            "ObservationIsHardwareSubstitute":true,"OperationBodyExecuted":false,
            "ReadOutcomeInput":if mode == "poll" || mode == "read" { "source-reviewed operation outcome supplied to real settlement" } else { "real target guard and write-outcome comparison" }});
        let (code, mut frame) = panel_wire::project_receipt(decoded.admission.id,
            decoded.admission.operation, receipt);
        assert_eq!(json!(code), case["Expected"]["Outcome"], "{}", case["Id"]);
        frame["Snapshot"] = switches_frame(&owner, &switches, 11);
        produced.push(json!({"Id":case["Id"],"Request":case["Request"],"Scope":case["Scope"],
            "BeforeFrame":{"Version":15,"Kind":2,"Snapshot":before},"WireFrames":[frame],
            "Expected":case["Expected"],"CorePrivateEvidence":evidence}));
    }

    let mut negatives = Vec::new();
    for case in source["NegativeRequests"].as_array().unwrap() {
        let raw = case["RawRequest"].as_str().map(|v| v.as_bytes().to_vec())
            .unwrap_or_else(|| serde_json::to_vec(&case["Request"]).unwrap());
        let previous = case["PreviousRequestId"].as_i64().unwrap_or(0);
        let decoded = panel_wire::Request::decode_base(&raw, previous).is_some();
        assert_eq!(decoded, case["ExpectedDecoded"].as_bool().unwrap(), "{}", case["Id"]);
        assert_eq!(protocol::decode_after(&raw, previous).is_some(), decoded);
        negatives.push(json!({"Id":case["Id"],"Decoded":decoded,"WireFrames":[],
            "RawRequest":String::from_utf8(raw).unwrap(),"PreviousRequestId":previous,
            "Evidence":"Real strict decoder; no synthetic business Result"}));
    }

    // No driver or model discovery: the current B state and older A command are
    // substituted observations, passed through real production projectors.
    let timing = &source["Timing"];
    let mut owner = HardwareSession::new(scratch, false);
    owner.delegated_active = true;
    owner.mode = Some(1);
    owner.admission = json!({"ready":true,"classic_ec":false,"monochrome_control":true,"capabilities":{}});
    let b = &timing["CurrentB"];
    let current = json!({"MonochromeLevel":b["Level"],"MonochromeAt":b["ObservedAt"]});
    let b_snapshot = switches_frame(&owner, &current, b["Revision"].as_i64().unwrap());
    let a = optional_level(&timing["EarlierA"]["Level"]).unwrap();
    let mut receipt = Receipt::new(monochrome_write_outcome(a, Some(a)));
    receipt.payload = Some(json!({"Desktop":{"Lighting":{
        "Keyboard":monochrome_keyboard_value(true,&levels,Some(a)),"Zones":[]}}}));
    let (_, compact) = panel_wire::project_receipt(timing["PendingRequestId"].as_i64().unwrap(),27,receipt);
    let mut attached = compact.clone();
    attached["Snapshot"] = b_snapshot.clone();
    let push = json!({"Version":15,"Kind":2,"Snapshot":b_snapshot});
    let sequences = json!([
        {"Id":"WHITE-06-NORMAL-3-current-snapshot","Scope":timing["Scope"],
            "Events":[{"Frame":push,"ReceiveAt":"2026-11-25T00:00:03.100Z"},
                {"Frame":attached,"ReceiveAt":timing["ReceiveEarlierResultAt"]}],
            "Checks":timing["Checks"],"EarlierKeyboardObservation":timing["EarlierA"],
            "ActualUiExecutedByCore":false},
        {"Id":"WHITE-06-NORMAL-3-reader-cache","Scope":timing["Scope"],
            "Events":[{"Frame":push,"ReceiveAt":"2026-11-25T00:00:03.100Z"},
                {"Frame":compact,"ReceiveAt":timing["ReceiveEarlierResultAt"]}],
            "Checks":timing["Checks"],"EarlierKeyboardObservation":timing["EarlierA"],
            "ExpectedSnapshotSource":"real PanelClient reader cache, to be executed by UI", "ActualUiExecutedByCore":false}
    ]);
    let defense = &source["DefensiveSequence"];
    let mut defensive = Vec::new();
    for index in 0..defense["Revisions"].as_array().unwrap().len() {
        let switches = json!({"MonochromeLevel":defense["Levels"][index],"MonochromeAt":b["ObservedAt"]});
        let snapshot = switches_frame(&owner,&switches,defense["Revisions"][index].as_i64().unwrap());
        defensive.push(json!({"Frame":{"Version":15,"Kind":2,"Snapshot":snapshot},
            "ExpectedCurrentRevision":defense["ExpectedCurrentRevisions"][index]}));
    }
    assert_eq!(defensive[0], defensive[2], "same revision duplicate must be identical");
    let output = json!({"SchemaVersion":1,"Action":source["Action"],"Aliases":source["Aliases"],
        "SourcePath":source_path,"SourceSha256":source_hash,"EvidenceLimits":source["EvidenceLimits"],
        "ProductionBoundariesExecuted":["KeyboardCapability::monochrome_levels",
            "protocol::decode_after/decode_for_dispatch","panel_wire::Request::decode_base/action/project_receipt/snapshot",
            "monochrome_target/monochrome_keyboard_value/monochrome_write_outcome",
            "HardwareSession::finish","DesktopState::clear/apply_monochrome_observation"],
        "NotExecuted":["observe_monochrome hardware read/clock","execute_desktop full operation body",
            "Actor scheduling","HAL/device/identity","pipe transport","Full/Mini UI consumers"],
        "CapabilityCases":capabilities,"Cases":produced,"NegativeRequests":negatives,
        "Timing":timing,"Sequences":sequences,
        "DefensiveSequence":{"Id":defense["Id"],"Scope":defense["Scope"],"Events":defensive},
        "UiOwnedInput":source["UiOwnedInput"],
        "SourceReviewedOnly":["HAL read-manifest validation including read-only models",
            "Kind White hint fallback with empty levels/CommandOnly false",
            "original post-fault follow-up read, no added/deleted read",
            "Transport NORMAL-1/2/3 schedule and PanelClient compact cache"]});
    let output_path = project.join("evidence/business-contracts-20261125/white-v1/core-output.v1.json");
    fs::create_dir_all(output_path.parent().unwrap()).unwrap();
    fs::write(&output_path, serde_json::to_vec_pretty(&output).unwrap()).unwrap();
    println!("{}", output_path.display());
}

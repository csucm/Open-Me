//! RC-112 SUPP-01..07 local offline producer-supplement contract checks.
//! Exercises only agreed pure production projections, strict decoders, and
//! explicit substitutes. Never executes hardware, EC, WMI, OS, Tools, Worker,
//! pipe, network, or visible window paths.
use super::{
    crypto,
    hardware::{self, HardwareSession, Outcome, Receipt, TuningEditor},
    panel, panel_wire,
    plugins::{self, Action, FixtureView},
    runtime, updates,
};
use serde_json::{json, Value};
use std::{fs, path::Path, sync::Arc};

fn base_raw_state() -> Value {
    json!({
        "Revision": 12,
        "Initialized": true,
        "Active": true,
        "Mode": 2,
        "Admission": { "capabilities": { "performance": true, "fan_boost": true } },
        "PanelPreferences": { "TrayContents": "performance,gpu,battery,panel" }
    })
}

#[test]
fn producer_supplement_contract_export() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .unwrap();
    let source_path = project.join("native/contracts/producer-supplement/v1/cases.json");
    let source_bytes = fs::read(&source_path).unwrap();
    let source: Value = serde_json::from_slice(&source_bytes).unwrap();
    let root = project.join(".build/producer-supplement-contract-checks");
    let at_utc = &source["AtUtc"];

    // -------------------------------------------------------------------------
    // SU01: PanelSnapshot.Device + 9 PanelDeviceInfo fields (10 keys)
    // -------------------------------------------------------------------------
    let mut su01_cases = Vec::new();
    for c in source["Supp01Device"]["Cases"].as_array().unwrap() {
        let ready = c["Ready"] == true;
        let device = if ready {
            let id = &c["Identity"];
            runtime::project_device_info(
                &c["Admission"],
                (
                    id["Board"].as_str().unwrap(),
                    id["Product"].as_str().unwrap(),
                    id["Processor"].as_str().unwrap(),
                ),
                c["Declared"] == true,
                c["SupportsFn"] == true,
                c["SupportsCustomTuning"] == true,
            )
        } else {
            Value::Null
        };
        assert_eq!(device, c["ExpectedDevice"], "{}", c["Id"]);
        let mut raw = base_raw_state();
        raw["Admission"] = c["Admission"].clone();
        raw["Active"] = json!(ready);
        raw["Device"] = device;
        let client = runtime::fixture_client(root.clone(), raw);
        let snap = panel_wire::snapshot(&client);
        assert_eq!(snap["Device"], c["ExpectedDevice"], "{}", c["Id"]);
        su01_cases.push(json!({
            "Id": c["Id"],
            "ReadySubstitute": ready,
            "WireFrames": [json!({ "Version": 15, "Kind": 2, "Snapshot": snap })],
            "ProductionProjectDeviceInfoExecuted": ready,
            "ActorPublishExecuted": false,
            "ActorReadyGateSourceReviewedOnly": true,
            "PanelWireSnapshotExecuted": true,
            "IdentityAndCapabilitiesSubstituted": true,
            "HardwareOrBiosProbeExecuted": false
        }));
    }

    // -------------------------------------------------------------------------
    // SU02: 21 Overview unreachable + 3 TGP always-null + 9 Power substitute (33 keys)
    // -------------------------------------------------------------------------
    let mut su02_cases = Vec::new();
    for c in source["Supp02TelemetryOverviewPower"]["PowerCases"]
        .as_array()
        .unwrap()
    {
        let demand = c["Demand"].as_i64().unwrap();
        let power = c["PowerSubstitute"].clone();
        if power.is_object() {
            assert!(power["TgpWatts"].is_null());
            assert!(power["BaseTgpWatts"].is_null());
            assert!(power["MaximumBoostWatts"].is_null());
        }
        let details = json!({
            "Ec": {
                "CpuFan": 1800,
                "GpuFan": 2100,
                "BatteryLimit": 80,
                "FanBoost": false,
                "Status": "explicit offline substitute"
            },
            "Temperature": {
                "Cpu": 62,
                "Gpu": Value::Null,
                "CpuSource": "explicit offline Core reading"
            },
            "Overview": Value::Null,
            "Power": if demand == 2 { power } else { Value::Null },
            "Sampling": {
                "At": at_utc,
                "Demand": demand,
                "Generation": 4,
                "AllowGpu": demand == 2,
                "SampleGpu": demand == 2,
                "Discrete": true,
                "CoreCpu": 62,
                "ProbeCaps": false
            }
        });
        let mut raw = base_raw_state();
        raw["Details"] = details;
        let client = runtime::fixture_client(root.clone(), raw);
        let snap = panel_wire::snapshot(&client);
        assert!(snap["Details"]["Overview"].is_null());
        if demand == 2 {
            assert_eq!(snap["Details"]["Power"], c["PowerSubstitute"]);
            assert!(snap["Details"]["Power"]["TgpWatts"].is_null());
            assert!(snap["Details"]["Power"]["BaseTgpWatts"].is_null());
            assert!(snap["Details"]["Power"]["MaximumBoostWatts"].is_null());
        } else {
            assert!(snap["Details"]["Power"].is_null());
        }
        su02_cases.push(json!({
            "Id": c["Id"],
            "DemandSubstitute": demand,
            "WireFrames": [json!({ "Version": 15, "Kind": 2, "Snapshot": snap })],
            "OverviewRemainsNullUnreachableInRustPublisher": true,
            "TgpDerivedFieldsRemainNullInRustPublisher": true,
            "PowerPayloadSubstituted": true,
            "OverviewPowerHardwareOrFormulaExecuted": false,
            "PanelWireSnapshotExecuted": true,
            "SensorsOrEcExecuted": false
        }));
    }

    // -------------------------------------------------------------------------
    // SU03: PanelTuningSnapshot.Unverified + PanelTuningFactory + PanelFactoryPower (8 keys)
    // -------------------------------------------------------------------------
    let read_req_raw = serde_json::to_vec(&source["Supp03UnverifiedTuning"]["ReadRequest"]).unwrap();
    let read_req = panel_wire::Request::decode_base(&read_req_raw, 0).unwrap();
    assert!(matches!(
        panel_wire::action(&read_req),
        Some(runtime::Command::TuningEditor { .. })
    ));
    let mut su03_cases = Vec::new();
    for (idx, c) in source["Supp03UnverifiedTuning"]["Cases"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let regs_vec: Vec<u8> = c["Registers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| u8::try_from(v.as_u64().unwrap()).unwrap())
            .collect();
        let regs: [u8; 9] = regs_vec.try_into().unwrap();
        let presets: Vec<String> = c["Presets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        let projected = hardware::project_unverified_tuning(regs, presets.clone());
        assert_eq!(
            projected["Baseline"],
            source["Supp03UnverifiedTuning"]["ZeroBaseline"]
        );
        assert!(projected.get("Classic").is_none());
        assert!(projected.get("Declared").is_none());
        assert_eq!(projected["Unverified"]["Office"]["Pl1"], json!(regs[0]));
        assert_eq!(projected["Unverified"]["Balance"]["Pl2"], json!(regs[4]));
        assert_eq!(projected["Unverified"]["Turbo"]["Pl4"], json!(regs[8]));
        assert_eq!(projected["Unverified"]["Presets"], json!(presets));

        let mut receipt = Receipt::new(Outcome::Applied);
        receipt.payload = Some(json!({ "Tuning": projected }));
        let req_id = read_req.admission.id + idx as i64;
        let (code, mut frame) = panel_wire::project_receipt(req_id, 34, receipt);
        assert_eq!(code, 1);
        let client = runtime::fixture_client(root.clone(), base_raw_state());
        frame["Snapshot"] = panel_wire::snapshot(&client);
        su03_cases.push(json!({
            "Id": c["Id"],
            "Request": source["Supp03UnverifiedTuning"]["ReadRequest"],
            "WireFrames": [frame],
            "ProductionProjectUnverifiedTuningExecuted": true,
            "ProductionProjectReceiptExecuted": true,
            "ProbeTuningOrEcReadsOrQuery18Executed": false,
            "RegistersAndPresetsSubstituted": true
        }));
    }
    let mut su03_wire_rejects = Vec::new();
    for c in source["Supp03UnverifiedTuning"]["ZeroBaselineWireRejectRequests"]
        .as_array()
        .unwrap()
    {
        let wire_req = &c["WireRequest"];
        assert!(
            panel_wire::Request::decode_base(&serde_json::to_vec(wire_req).unwrap(), 0).is_none(),
            "{}",
            c["Id"]
        );
        su03_wire_rejects.push(json!({
            "Id": c["Id"],
            "Request": wire_req,
            "WireDecoded": false,
            "ProductionWireZeroBaselineGateExecuted": true
        }));
    }
    let mut su03_rejects = Vec::new();
    for c in source["Supp03UnverifiedTuning"]["NonReadEmptyBaselineRequests"]
        .as_array()
        .unwrap()
    {
        let wire_req = &c["WireRequest"];
        let decoded = panel_wire::Request::decode_base(&serde_json::to_vec(wire_req).unwrap(), 0).unwrap();
        let runtime::Command::TuningEditor { request: typed_req, .. } =
            panel_wire::action(&decoded).unwrap()
        else {
            panic!("expected TuningEditor command");
        };
        let mut session = HardwareSession::new(root.clone(), false);
        let mut editor = TuningEditor::new(root.clone());
        let mut prefs = json!({ "Untouched": true });
        let receipt = session.tuning_editor_command(&mut editor, &typed_req, None, &mut prefs);
        assert!(matches!(receipt.outcome, Outcome::Rejected));
        assert_eq!(
            receipt.message.as_deref(),
            c["ExpectedMessage"].as_str()
        );
        assert!(!session.faulted);
        assert!(receipt.payload.is_none());
        assert_eq!(prefs, json!({ "Untouched": true }));
        let (code, frame) = panel_wire::project_receipt(decoded.admission.id, 34, receipt);
        assert_eq!(code, 4);
        su03_rejects.push(json!({
            "Id": c["Id"],
            "Request": wire_req,
            "WireFrames": [frame],
            "ProductionEarlyBaselineRejectExecuted": true,
            "HardwareOrFileIoExecuted": false,
            "Faulted": session.faulted,
            "PrefsUnchanged": true
        }));
    }

    // -------------------------------------------------------------------------
    // SU04: PanelFrame.Destination on Kind=5 PluginNavigate (1 key) + Kind 6/7 boundary
    // -------------------------------------------------------------------------
    let mut su04_cases = Vec::new();
    for c in source["Supp04PluginNavigate"]["LegalDestinations"]
        .as_array()
        .unwrap()
    {
        let page = c["Page"].as_str().unwrap();
        let expected_dest = c["Destination"].as_u64().unwrap() as u32;
        let raw_action = serde_json::to_vec(&json!({
            "action": "ui.navigate",
            "arguments": { "page": page }
        }))
        .unwrap();
        let parsed: Action = plugins::parse_fixture_model(&raw_action, 2048).unwrap();
        assert_eq!(parsed.permission(true), Some("ui.navigate"));
        assert_eq!(parsed.permission(false), None);
        let mapped = plugins::navigation_destination(page).unwrap();
        assert_eq!(mapped, expected_dest);
        let frame = panel::plugin_navigate_frame(mapped);
        assert_eq!(frame["Version"], json!(15));
        assert_eq!(frame["Kind"], json!(5));
        assert_eq!(frame["Destination"], json!(expected_dest));
        for forbidden in [
            "RequestId",
            "Snapshot",
            "Draft",
            "Outcome",
            "Wake",
            "WakeTarget",
            "Message",
            "Presentation",
        ] {
            assert!(frame.get(forbidden).is_none());
        }
        su04_cases.push(json!({
            "Page": page,
            "Destination": mapped,
            "WireFrames": [frame],
            "ProductionActionPermissionExecuted": true,
            "ProductionNavigationDestinationExecuted": true,
            "ProductionPluginNavigateFrameExecuted": true,
            "SharedNavigationLeaseAndPipeTransportSourceReviewedOnly": true,
            "WorkerOrPipeExecuted": false
        }));
    }
    let mut su04_illegal_pages = Vec::new();
    for p in source["Supp04PluginNavigate"]["IllegalPages"]
        .as_array()
        .unwrap()
    {
        let page = p.as_str().unwrap();
        assert_eq!(plugins::navigation_destination(page), None);
        let raw = serde_json::to_vec(&json!({
            "action": "ui.navigate",
            "arguments": { "page": page }
        }))
        .unwrap();
        let parsed: Action = plugins::parse_fixture_model(&raw, 2048).unwrap();
        assert_eq!(parsed.permission(true), None);
        su04_illegal_pages.push(json!({
            "Page": page,
            "Permission": Value::Null,
            "Destination": Value::Null
        }));
    }
    let mut su04_raw_negatives = Vec::new();
    for c in source["Supp04PluginNavigate"]["RawNegativeActions"]
        .as_array()
        .unwrap()
    {
        let raw = c["Raw"].as_str().unwrap();
        let parsed = plugins::parse_fixture_model::<Action>(raw.as_bytes(), 2048);
        let rejected = match parsed {
            Err(_) => true,
            Ok(a) => a.permission(true).is_none(),
        };
        assert!(rejected, "{}", c["Id"]);
        su04_raw_negatives.push(json!({
            "Id": c["Id"],
            "Raw": raw,
            "Rejected": rejected
        }));
    }

    // -------------------------------------------------------------------------
    // SU05: PanelPluginChoice.Value & Label (2 keys)
    // -------------------------------------------------------------------------
    let read_page_req_raw =
        serde_json::to_vec(&source["Supp05PluginChoices"]["ReadPageRequest"]).unwrap();
    let read_page_req = panel_wire::Request::decode_base(&read_page_req_raw, 0).unwrap();
    assert!(matches!(
        panel_wire::action(&read_page_req),
        Some(runtime::Command::Plugins(_))
    ));
    let view_raw = source["Supp05PluginChoices"]["ControlledViewRaw"]
        .as_str()
        .unwrap();
    let view: FixtureView = plugins::parse_fixture_model(view_raw.as_bytes(), 16384).unwrap();
    view.validate().unwrap();
    let controls = plugins::project_plugin_controls(Some(&view));
    assert!(plugins::project_plugin_controls(None).is_empty());
    assert_eq!(controls.len(), 2);
    assert_eq!(controls[0]["Kind"], json!("choice"));
    assert_eq!(controls[0]["Choices"].as_array().unwrap().len(), 3);
    assert_eq!(controls[0]["Choices"][0]["Value"], json!("quiet"));
    assert_eq!(controls[0]["Choices"][0]["Label"], json!("静音档"));
    assert!(controls[1]["Choices"].is_null());

    let mut page_receipt = Receipt::new(Outcome::Applied);
    page_receipt.payload = Some(json!({
        "Plugins": {
            "Page": {
                "Key": source["Supp05PluginChoices"]["Target"],
                "Running": true,
                "Fault": Value::Null,
                "Title": view.title,
                "Controls": controls
            }
        }
    }));
    let (page_code, mut page_frame) =
        panel_wire::project_receipt(read_page_req.admission.id, 28, page_receipt);
    assert_eq!(page_code, 1);
    let page_client = runtime::fixture_client(root.clone(), base_raw_state());
    page_frame["Snapshot"] = panel_wire::snapshot(&page_client);

    let mut su05_parse_negatives = Vec::new();
    for c in source["Supp05PluginChoices"]["RawParseNegatives"]
        .as_array()
        .unwrap()
    {
        let raw = c["Raw"].as_str().unwrap();
        let err = plugins::parse_fixture_model::<FixtureView>(raw.as_bytes(), 16384)
            .err()
            .expect("expected strict parse rejection");
        su05_parse_negatives.push(json!({
            "Id": c["Id"],
            "Raw": raw,
            "Rejected": true,
            "Error": err
        }));
    }
    let mut su05_validate_negatives = Vec::new();
    for c in source["Supp05PluginChoices"]["ValidateNegatives"]
        .as_array()
        .unwrap()
    {
        let raw = c["Raw"].as_str().unwrap();
        let parsed: FixtureView = plugins::parse_fixture_model(raw.as_bytes(), 16384).unwrap();
        let err = parsed
            .validate()
            .err()
            .expect("expected View::validate rejection");
        su05_validate_negatives.push(json!({
            "Id": c["Id"],
            "Raw": raw,
            "Parsed": true,
            "ValidateRejected": true,
            "Error": err
        }));
    }

    // -------------------------------------------------------------------------
    // SU06: PanelMaintenanceSnapshot 7 fields on Op 35 Action Read(1)
    // -------------------------------------------------------------------------
    let mut su06_cases = Vec::new();
    for c in source["Supp06MaintenanceSettings"]["Cases"]
        .as_array()
        .unwrap()
    {
        let req_raw = serde_json::to_vec(&c["Request"]).unwrap();
        let req = panel_wire::Request::decode_base(&req_raw, 0).unwrap();
        assert!(matches!(
            panel_wire::action(&req),
            Some(runtime::Command::Maintenance(_))
        ));
        let settings = &c["SettingsSubstitute"];
        assert_eq!(settings["DebugAvailable"], json!(false));
        assert_eq!(settings["AllowLocalDestinations"], json!(false));
        let mut receipt = Receipt::new(Outcome::Applied);
        receipt.payload = Some(json!({
            "Maintenance": {
                "Settings": settings,
                "Directory": Value::Null,
                "Report": Value::Null,
                "ExitRequired": false
            }
        }));
        let (code, mut frame) = panel_wire::project_receipt(req.admission.id, 35, receipt);
        assert_eq!(code, 1);
        let client = runtime::fixture_client(root.clone(), base_raw_state());
        frame["Snapshot"] = panel_wire::snapshot(&client);
        assert_eq!(frame["Maintenance"]["Settings"], *settings);
        su06_cases.push(json!({
            "Id": c["Id"],
            "Request": c["Request"],
            "WireFrames": [frame],
            "ProductionDecodeActionAndProjectReceiptExecuted": true,
            "ToolsSettingsPayloadSubstituted": true,
            "ToolsProcessOrFilesystemExecuted": false,
            "ToolsConstructorSource": "native/src/OpenRevo.Tools/Program.cs:56"
        }));
    }
    let mut su06_negatives = Vec::new();
    for c in source["Supp06MaintenanceSettings"]["RawNegativeRequests"]
        .as_array()
        .unwrap()
    {
        let raw = c["Raw"].as_str().unwrap();
        assert!(
            panel_wire::Request::decode_base(raw.as_bytes(), 0).is_none(),
            "{}",
            c["Id"]
        );
        su06_negatives.push(json!({
            "Id": c["Id"],
            "Raw": raw,
            "Decoded": false
        }));
    }

    // -------------------------------------------------------------------------
    // SU07: PanelUpdatePreferences (3 keys) + PanelUpdateSnapshot.ReleaseTag/ReleaseNotes (2 keys)
    // -------------------------------------------------------------------------
    let mut su07_pref_cases = Vec::new();
    for c in source["Supp07Updates"]["PreferenceCases"].as_array().unwrap() {
        let req_raw = serde_json::to_vec(&c["Request"]).unwrap();
        let req = panel_wire::Request::decode_base(&req_raw, 0).unwrap();
        assert!(matches!(
            panel_wire::action(&req),
            Some(runtime::Command::Application(_))
        ));
        let mut receipt = Receipt::new(Outcome::Applied);
        receipt.payload = Some(json!({
            "Application": {
                "Directory": Value::Null,
                "StartupAvailable": false,
                "StartupEnabled": Value::Null,
                "UpdatePreferences": c["UpdatePreferencesSubstitute"]
            }
        }));
        let (code, mut frame) = panel_wire::project_receipt(req.admission.id, 36, receipt);
        assert_eq!(code, 1);
        let client = runtime::fixture_client(root.clone(), base_raw_state());
        frame["Snapshot"] = panel_wire::snapshot(&client);
        assert_eq!(
            frame["Application"]["UpdatePreferences"],
            c["UpdatePreferencesSubstitute"]
        );
        su07_pref_cases.push(json!({
            "Id": c["Id"],
            "Request": c["Request"],
            "WireFrames": [frame],
            "ProductionDecodeActionAndProjectReceiptExecuted": true,
            "ToolsPreferencesPayloadSubstituted": true,
            "ToolsOrFilesystemExecuted": false,
            "ToolsConstructorSource": "native/src/OpenRevo.Tools/Program.cs:87-101"
        }));
    }

    let default_shared = updates::Shared::new(false, Arc::new(|| {}));
    let default_phase0 = default_shared.snapshot();
    assert!(!default_shared.verified());
    assert_eq!(default_phase0["Phase"], json!(0));
    assert!(default_phase0.get("ReleaseTag").is_none());
    assert!(default_phase0.get("ReleaseNotes").is_none());

    let mut su07_snap_cases = Vec::new();
    for c in source["Supp07Updates"]["SnapshotCases"].as_array().unwrap() {
        let client = runtime::fixture_client(root.clone(), base_raw_state());
        let rev_before = client.update_revision();
        client.set_fixture_update(c["UpdateStateSubstitute"].clone());
        let rev_after = client.update_revision();
        assert_eq!(rev_before, rev_after);
        let snap = panel_wire::snapshot(&client);
        assert_eq!(snap["Update"], c["UpdateStateSubstitute"]);
        su07_snap_cases.push(json!({
            "Id": c["Id"],
            "WireFrames": [json!({ "Version": 15, "Kind": 2, "Snapshot": snap })],
            "ProductionPanelWireSnapshotAndUpdateSnapshotExecuted": true,
            "CfgTestSetFixtureUpdateUsedNoPublishNoRevisionBump": true,
            "UpdateStateSubstituted": true,
            "VerifiedDownloadPayloadObjectPresent": false,
            "NetworkOrDownloadOrInstallExecuted": false
        }));
    }
    let mut su07_negatives = Vec::new();
    for c in source["Supp07Updates"]["RawNegativeRequests"]
        .as_array()
        .unwrap()
    {
        let raw = c["Raw"].as_str().unwrap();
        assert!(
            panel_wire::Request::decode_base(raw.as_bytes(), 0).is_none(),
            "{}",
            c["Id"]
        );
        su07_negatives.push(json!({
            "Id": c["Id"],
            "Raw": raw,
            "Decoded": false
        }));
    }

    let output = json!({
        "SchemaVersion": 1,
        "Domain": source["Domain"],
        "Status": source["Status"],
        "SourcePath": source_path,
        "SourceSha256": crypto::bytes(&source_bytes).unwrap(),
        "ReferenceSnapshots": source["ReferenceSnapshots"],
        "EvidenceLimits": source["EvidenceLimits"],
        "Supp01Device": {
            "StableKeys": source["Supp01Device"]["StableKeys"],
            "Cases": su01_cases
        },
        "Supp02TelemetryOverviewPower": {
            "UnreachableOverviewKeys21": source["Supp02TelemetryOverviewPower"]["UnreachableOverviewKeys21"],
            "AlwaysNullPowerDerivedKeys3": source["Supp02TelemetryOverviewPower"]["AlwaysNullPowerDerivedKeys3"],
            "ReachablePowerKeys9": source["Supp02TelemetryOverviewPower"]["ReachablePowerKeys9"],
            "ReachabilityStatements": {
                "Overview21": "telemetry.rs:205 hardcodes Overview=Value::Null in Rust Core; Full ResidentPanelConnection.cs:301-315 assembles Overview from foreground X03 ResidentSensorReading.",
                "PowerDerivedTgp3": "telemetry_hal.rs:24,86 hardcodes TgpWatts/BaseTgpWatts/MaximumBoostWatts=Value::Null in Rust Core; Full ResidentPanelConnection.cs:276-295 derives them from GpuTarget + X03 ResidentSensorCapabilities.",
                "Power9": "telemetry.rs:178-188,205 populates Details.Power only on demand==2 && ready via HardwareSession::overview_power (H6 not extracted; explicit substitute projected through panel_wire::snapshot)."
            },
            "Cases": su02_cases
        },
        "Supp03UnverifiedTuning": {
            "StableKeys": source["Supp03UnverifiedTuning"]["StableKeys"],
            "ReachabilityStatement": "Produced only inside HardwareSession::tuning_editor_command Action 1 (tuning_editor.rs:647-677) when active, not declared, supports custom_tuning, and probe_tuning returns error prefixed with 工厂功耗边界无效; reads 9 EC addresses under OperationLock + desktop::query(18). TuningEditor::snapshot never produces Unverified. Zero Baseline cannot pass Action 2..14.",
            "Cases": su03_cases,
            "ZeroBaselineWireRejects": su03_wire_rejects,
            "NonReadEmptyBaselineRejects": su03_rejects
        },
        "Supp04PluginNavigate": {
            "StableKeys": source["Supp04PluginNavigate"]["StableKeys"],
            "FrameKindBoundaries": {
                "Kind5PluginNavigate": "Only kind carrying non-null Destination (1..=5); produced at panel.rs:517-525 via panel::plugin_navigate_frame after Shared::navigation foreground/matching-lease/NAVIGATE re-check.",
                "Kind6TrayNotice": "Destination must be null/absent; panel.rs:548 emits Message only (truncated to 1024 chars in Controller::show_notice; C# PanelFrame.Valid cap 4096).",
                "Kind7Presentation": "Not present in RevoCore base v15; belongs solely to RevoUI Candidate Contract 1. Never synthesize Kind 6/7 with Destination."
            },
            "LegalDestinationCases": su04_cases,
            "IllegalPageChecks": su04_illegal_pages,
            "RawNegativeActionChecks": su04_raw_negatives
        },
        "Supp05PluginChoices": {
            "StableKeys": source["Supp05PluginChoices"]["StableKeys"],
            "PositiveCase": {
                "Id": "su05-controlled-choice-controls",
                "Request": source["Supp05PluginChoices"]["ReadPageRequest"],
                "WireFrames": [page_frame],
                "ProductionParseValidateAndProjectControlsExecuted": true,
                "ProductionProjectControlsNoneEmptyVerified": true,
                "ProductionProjectReceiptExecuted": true,
                "PageRunningFaultEnvelopeSubstituted": true,
                "ManagerFullFlowOrWorkerExecuted": false,
                "ControlledFixture": true
            },
            "RawParseNegativeChecks": su05_parse_negatives,
            "ValidateNegativeChecks": su05_validate_negatives
        },
        "Supp06MaintenanceSettings": {
            "StableKeys": source["Supp06MaintenanceSettings"]["StableKeys"],
            "Cases": su06_cases,
            "RawNegativeRequestChecks": su06_negatives
        },
        "Supp07Updates": {
            "StableKeys": source["Supp07Updates"]["StableKeys"],
            "DefaultPhase0Snapshot": default_phase0,
            "DefaultPhase0OmitsReleaseTagAndNotes": true,
            "DefaultPhase0VerifiedPayloadPresent": false,
            "PreferenceCases": su07_pref_cases,
            "SnapshotCases": su07_snap_cases,
            "RawNegativeRequestChecks": su07_negatives
        }
    });

    let out_dir = project.join("evidence/business-contracts-20261125/producer-supplement-v1");
    fs::create_dir_all(&out_dir).unwrap();
    let out_path = out_dir.join("core-output.v1.json");
    fs::write(&out_path, serde_json::to_vec_pretty(&output).unwrap()).unwrap();
    println!("{}", out_path.display());
}

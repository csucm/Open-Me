//! Pure plugin schemas and explicit maintenance/update result projection.
use super::*;
use crate::resident::{crypto,panel_wire,runtime,updates};
use std::{fs,path::Path};

#[test]
fn plugin_maintenance_contract_export() {
    let project=Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap();
    let source_path=project.join("native/contracts/plugin-maintenance/v1/cases.json");
    let source:Value=serde_json::from_slice(&fs::read(&source_path).unwrap()).unwrap();
    let root=project.join(".build/plugin-maintenance-contract-checks");
    let mut decoded=Vec::new();
    for c in source["Requests"].as_array().unwrap() {
        let r=panel_wire::Request::decode_base(&serde_json::to_vec(&c["Request"]).unwrap(),0).unwrap();
        assert!(panel_wire::action(&r).is_some());
        decoded.push(json!({"Id":c["Id"],"Request":c["Request"],"Decoded":true,"ServiceBodyExecuted":false}));
    }
    let mut actions=Vec::new();
    for c in source["ActionCases"].as_array().unwrap() {
        let a:Action=models::parse(&serde_json::to_vec(&c["Action"]).unwrap(),2048).unwrap();
        assert_eq!(json!(a.permission(c["Navigate"]==true)),c["ExpectedPermission"]);
        assert_eq!(json!(a.resource()),c["ExpectedResource"]);
        actions.push(json!({"Id":c["Id"],"Permission":a.permission(c["Navigate"]==true),"Resource":a.resource()}));
    }
    assert!(models::parse::<Action>(br#"{"action":"fanBoost.set","action":"bad","arguments":{"enabled":true}}"#,2048).is_err());
    let view:View=models::parse(&serde_json::to_vec(&source["ViewSubstitute"]).unwrap(),16384).unwrap();
    view.validate().unwrap();let mut duplicate=view.clone();duplicate.controls.push(duplicate.controls[0].clone());assert!(duplicate.validate().is_err());
    let approval=Approval {version:1,plugin_id:"offline-plugin".into(),package_digest:"a".repeat(64),permissions:vec![VIEW.into()]};assert!(approval.validate());
    let document=Document::default();assert!(document.validate());let mut bad=document.clone();bad.version=2;assert!(!bad.validate());
    let manifest:Manifest=serde_json::from_value(source["ManifestSubstitute"].clone()).unwrap();
    manifest.platform.as_ref().unwrap().validate(&manifest.permissions).unwrap();
    let package=Package {directory:root.clone(),manifest,digest:"a".repeat(64),files:BTreeMap::new()};
    theme::validate(&package).unwrap();let colors=theme::compose([&package]).unwrap();assert_eq!(colors.len(),1);
    let mut osd=package.clone();osd.manifest.platform.as_mut().unwrap().contributions.theme[0].surface="osd".into();
    assert!(theme::validate(&osd).is_err());assert!(theme::compose([&package,&package]).is_err());
    let raw_state=json!({"Accepting":true,"Active":true,"Admission":{"capabilities":{"performance":true,"fan_boost":true,"battery":false}}});
    let raw_state=super::super::state_snapshot::PublishedCoreState::from_fixture_value(raw_state);
    assert!(capabilities::available(PERFORMANCE,&raw_state));assert!(!capabilities::available(BATTERY,&raw_state));
    let catalog=capabilities::catalog(&raw_state);
    let shared=updates::Shared::new(false,Arc::new(||{}));assert!(!shared.verified());let default_update=shared.snapshot();
    let client=runtime::fixture_client(root.clone(),json!({"Revision":12,"Initialized":true,"Active":true,"Mode":2,
        "Theme":{"Revision":1,"Colors":colors},"Admission":{"capabilities":{}},
        "PanelPreferences":{"TrayContents":"performance,gpu,battery,panel"}}));
    let mut snapshot=panel_wire::snapshot(&client);
    snapshot["Theme"]["Colors"]=json!(colors.iter().map(|c|json!({"Surface":c.surface,"Mode":c.mode,"Token":c.token,"Value":c.value})).collect::<Vec<_>>());
    let mut cases=Vec::new();
    for c in source["ProjectionCases"].as_array().unwrap() {
        let code=c["OutcomeSubstitute"].as_i64().unwrap();
        let outcome=match code {1=>Outcome::Applied,2=>Outcome::ReadbackConfirmed,3=>Outcome::CommandSent,
            4=>Outcome::Rejected,9=>Outcome::ConfigurationSaved,10=>Outcome::ConfigurationSaveFailed,_=>panic!("unknown outcome")};
        let mut receipt=Receipt::new(outcome);let group=c["PayloadGroup"].as_str().unwrap();
        let payload=match group {
            "Plugins"=>json!({"Entries":[source["PluginEntrySubstitute"]],"Errors":[],
                "Page":if c["Id"]=="plugin-view-page" {source["PluginPageSubstitute"].clone()}else{Value::Null},"Directory":null}),
            "Maintenance"=>json!({"Settings":null,"Directory":null,"Report":if c["Id"]=="report-read" {Some("explicit offline sanitized report substitute")}else{None},
                "ExitRequired":c["ActiveSubstitute"]!=true}),
            "Application"=>json!({"Directory":null,"StartupAvailable":c["Id"]=="startup-enabled","StartupEnabled":if c["Id"]=="startup-enabled" {Some(true)}else{None},"UpdatePreferences":null}),
            _=>panic!("unknown payload"),
        };
        receipt.payload=Some(json!({group:payload}));
        if matches!(receipt.outcome,Outcome::Rejected|Outcome::ConfigurationSaveFailed) {receipt.message=Some("离线插件/维护/更新服务结果替身".into());}
        let mut frame=if c["Id"]=="show-menu-sent" {panel_wire::result(1,3)}else{
            panel_wire::project_receipt(1,c["Operation"].as_i64().unwrap() as i32,receipt).1};
        let mut state=snapshot.clone();state["Active"]=c["ActiveSubstitute"].clone();
        if c["ActiveSubstitute"]!=true {state["Mode"]=Value::Null;}
        frame["Snapshot"]=state;assert_eq!(frame["Outcome"],c["OutcomeSubstitute"]);
        cases.push(json!({"Id":c["Id"],"WireFrames":[frame],"ServiceResultAndResourcesSubstituted":true,
            "PostMessageOrMaintenanceExecuted":false}));
    }
    let mut phases=Vec::new();
    for phase in source["UpdatePhases"].as_array().unwrap() {
        let mut state=default_update.clone();state["Phase"]=phase.clone();
        state["AvailableVersion"]=if phase.as_u64().unwrap()>=3 {json!("0.7.3")}else{Value::Null};
        *shared.state.lock().unwrap()=state;
        let mut s=snapshot.clone();s["Update"]=shared.snapshot();
        phases.push(json!({"PhaseSubstitute":phase,"WireFrames":[json!({"Version":15,"Kind":2,"Snapshot":s})],
            "ProductionSharedSnapshotExecuted":true,"UpdateWorkerExecuted":false,
            "VerifiedPayloadObjectPresent":shared.verified(),"EnvelopeAssembledFromExplicitUpdateState":true}));
    }
    let negatives:Vec<_>=source["NegativeRequests"].as_array().unwrap().iter().map(|r|{
        assert!(panel_wire::Request::decode_base(&serde_json::to_vec(r).unwrap(),0).is_none());json!({"Request":r,"Decoded":false})}).collect();
    let result=json!({"SchemaVersion":1,"Domain":source["Domain"],"SourcePath":source_path,
        "SourceSha256":crypto::bytes(&fs::read(&source_path).unwrap()).unwrap(),"EvidenceLimits":source["EvidenceLimits"],
        "Cases":cases,"DecodedRequests":decoded,"ActionChecks":actions,"CapabilitiesCatalog":catalog,
        "PureChecks":{"StrictDuplicateRejected":true,"DuplicateViewControlRejected":true,"ApprovalValid":true,
            "DocumentValid":true,"DocumentWrongVersionRejected":true,"ThemeOsdRejected":true,"ThemeConflictRejected":true},
        "UpdatePhaseCases":phases,"NegativeRequests":negatives,"ExistingToolChecks":source["ExistingToolChecks"]});
    let path=project.join("evidence/business-contracts-20261125/plugin-maintenance-v1/core-output.v1.json");
    fs::write(&path,serde_json::to_vec_pretty(&result).unwrap()).unwrap();println!("{}",path.display());
}

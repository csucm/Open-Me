//! Settings and lifecycle boundary evidence; only isolated scratch layout writes.
use super::*;
use crate::resident::{crypto,panel_wire,runtime,queue::{Admission,Denied}};
use openrevo_core::system::{resident_request::RequestRoute,resident_wake::PanelWake};
use std::sync::atomic::Ordering;

#[test]
fn lifecycle_contract_export() {
    let project=Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap();
    let source_path=project.join("native/contracts/lifecycle-settings/v1/cases.json");
    let source:Value=serde_json::from_slice(&fs::read(&source_path).unwrap()).unwrap();
    let root=project.join(".build/lifecycle-contract-checks");fs::create_dir_all(&root).unwrap();
    let root=fs::canonicalize(root).unwrap();
    // These commits are deterministic scratch-only writes, not installed preferences.
    let overview=commit_layout(&root,&json!({"Overview":source["Overview"]})).unwrap();
    assert_eq!(overview["Overview"],source["Overview"]);
    let mini_path=root.join("mini-layout.json");
    fs::write(&mini_path,serde_json::to_vec(&json!({"Version":1,"Top":[],"Quick":[null,null,null,null,null,null]})).unwrap()).unwrap();
    let saved=commit_layout(&root,&json!({"Mini":source["MiniLayout"]})).unwrap();
    assert_eq!(saved["Mini"],source["MiniLayout"]);
    let raw=source["LayoutFileEvidence"]["UnreadableBytes"].as_str().unwrap().as_bytes();
    fs::write(&mini_path,raw).unwrap();
    assert!(commit_layout(&root,&json!({"Mini":source["MiniLayout"],"ReplaceUnrecognized":false})).is_err());
    assert_eq!(fs::read(&mini_path).unwrap(),raw);
    let invalid=layouts(&root);assert!(invalid["MiniIssue"].is_string());
    assert_eq!(normalize_overview(&json!(["cpu","bad","cpu","battery"])),vec!["cpu","battery"]);
    assert!(valid_mini(&source["MiniLayout"]));
    let client=runtime::fixture_client(root.clone(),json!({"Revision":12,"Initialized":true,"Active":true,"Mode":2,
        "Layouts":saved,"Admission":{"capabilities":{}},"PanelPreferences":{"TrayContents":"performance,gpu,battery,panel"}}));
    let snapshot=panel_wire::snapshot(&client);
    let mut decoded=Vec::new();
    for c in source["Requests"].as_array().unwrap() {
        let r=panel_wire::Request::decode_base(&serde_json::to_vec(&c["Request"]).unwrap(),0).unwrap();
        assert!(panel_wire::action(&r).is_some());decoded.push(json!({"Id":c["Id"],"Request":c["Request"],"Decoded":true}));
    }
    let detach=json!({"Version":15,"Id":1,"Operation":7,"ObservedWake":0,"Draft":source["Draft"]});
    let parsed=panel_wire::Request::decode_base(&serde_json::to_vec(&detach).unwrap(),0).unwrap();
    assert!(matches!(parsed.admission.route,RequestRoute::Detach));assert!(panel_wire::action(&parsed).is_none());
    let mut wake_frames=Vec::new();
    for target in source["WakeTargets"].as_array().unwrap() {
        let t=target.as_u64().unwrap() as u32;let w=PanelWake::new(t).ok().unwrap();
        let next=w.raise(t).ok().unwrap();assert_eq!(next.sequence,1);
        assert!(w.mark_delivered(2).is_err());w.mark_delivered(1).ok().unwrap();
        w.begin_detach(0).ok().unwrap();let stopped=w.stop();assert!(stopped.flags!=0);
        wake_frames.push(json!({"Target":t,"WireFrames":[json!({"Version":15,"Kind":3,"Wake":next.sequence,"WakeTarget":t})],
            "StateAfterStop":{"Sequence":stopped.sequence,"Delivered":stopped.delivered,"Flags":stopped.flags},
            "Producer":"pure PanelWake state + explicit wire envelope; no Controller/pipe"}));
    }
    assert!(PanelWake::new(5).is_err());
    let gate=Admission::default();let accepted=gate.enter(gate.reserve(false).unwrap()).unwrap();
    assert!(matches!(gate.reserve(false),Err(Denied::Busy)));let queued=gate.reserve(true).unwrap();
    gate.stop();assert!(!gate.accepting());drop(accepted);assert!(matches!(gate.enter(queued),Err(Denied::Closing)));
    let cancelled=Admission::default();let ticket=cancelled.reserve(true).unwrap();
    ticket.cancellation().store(true,Ordering::Release);assert!(matches!(cancelled.enter(ticket),Err(Denied::Cancelled)));
    let mut cases=Vec::new();
    for c in source["ProjectionCases"].as_array().unwrap() {
        let outcome=match c["Outcome"].as_str().unwrap() {"Rejected"=>Outcome::Rejected,"ReadbackConfirmed"=>Outcome::ReadbackConfirmed,
            "ConfigurationSaved"=>Outcome::ConfigurationSaved,"ConfigurationSaveFailed"=>Outcome::ConfigurationSaveFailed,
            "Busy"=>Outcome::Busy,"Closing"=>Outcome::Closing,_=>panic!("unknown outcome")};
        let mut receipt=Receipt::new(outcome);
        if matches!(receipt.outcome,Outcome::Rejected|Outcome::ConfigurationSaveFailed) {receipt.message=Some("离线会话/设置结果替身".into());}
        let (_,mut frame)=panel_wire::project_receipt(1,c["Operation"].as_i64().unwrap() as i32,receipt);
        let mut state=snapshot.clone();state["Ready"]=c["Ready"].clone();state["Active"]=c["Active"].clone();
        if c["Active"]!=true {state["Mode"]=Value::Null;}
        frame["Snapshot"]=state;assert_eq!(frame["Outcome"],c["ExpectedWire"]);
        cases.push(json!({"Id":c["Id"],"WireFrames":[frame],"ServiceResultAndSessionSubstituted":true}));
    }
    let negatives:Vec<_>=source["NegativeRequests"].as_array().unwrap().iter().map(|r|{
        assert!(panel_wire::Request::decode_base(&serde_json::to_vec(r).unwrap(),0).is_none());json!({"Request":r,"Decoded":false})}).collect();
    let frames=json!([{"Version":15,"Kind":1,"Snapshot":snapshot,"Draft":source["Draft"],"Wake":0,"WakeTarget":0},panel_wire::result(1,7)]);
    let result=json!({"SchemaVersion":1,"Domain":source["Domain"],"SourcePath":source_path,
        "SourceSha256":crypto::bytes(&fs::read(&source_path).unwrap()).unwrap(),"EvidenceLimits":source["EvidenceLimits"],
        "Cases":cases,"DecodedRequests":decoded,"NegativeRequests":negatives,"WakeCases":wake_frames,
        "DraftCase":{"Request":detach,"Route":"Detach","DeviceCommandProduced":false,"WireFrames":frames,
            "TransportAndDraftStorageExecuted":false},"LayoutEvidence":{"Saved":saved,"Unrecognized":invalid,
            "OriginalBytesPreserved":true,"ReplaceBackupExecuted":false,"ScratchRoot":root},
        "AdmissionChecks":{"BusyWithoutWait":true,"QueuedCancelledByStop":true,"PreAdmissionCancellation":true}});
    let path=project.join("evidence/business-contracts-20261125/lifecycle-v1/core-output.v1.json");
    fs::write(&path,serde_json::to_vec_pretty(&result).unwrap()).unwrap();println!("{}",path.display());
}

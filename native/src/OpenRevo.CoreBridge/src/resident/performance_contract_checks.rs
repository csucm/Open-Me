//! Pure request/projection evidence. Device outcomes and session state are inputs.
use super::*;
use crate::resident::{crypto, panel_wire, protocol, runtime};
use std::{fs, path::Path};

#[test]
fn performance_contract_export() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap();
    let source_path = project.join("native/contracts/performance-fan/v1/cases.json");
    let source: Value = serde_json::from_slice(&fs::read(&source_path).unwrap()).unwrap();
    let root = project.join(".build/performance-contract-checks");
    fs::create_dir_all(&root).unwrap();
    let root = fs::canonicalize(root).unwrap();
    let mut decoded = Vec::new();
    for c in source["DecodeCases"].as_array().unwrap() {
        let mode = admission::decode_classic_mode(c["Custom"].as_u64().unwrap() as u8,
            c["Clamp"].as_u64().unwrap() as u8,c["Index"].as_u64().unwrap() as u8);
        assert_eq!(json!(mode),c["Expected"]);
        decoded.push(json!({"Input":c,"Actual":mode}));
    }
    let mut cases = Vec::new();
    for c in source["Cases"].as_array().unwrap() {
        let raw = serde_json::to_vec(&c["Request"]).unwrap();
        assert!(protocol::decode_after(&raw,0).is_some());
        let request = panel_wire::Request::decode_base(&raw,0).unwrap();
        match panel_wire::action(&request).unwrap() {
            runtime::Command::Factory {mode,dc_confirmed} => {
                assert_eq!(json!(mode),c["Request"]["Value"]); assert!(dc_confirmed);
            }
            runtime::Command::ToggleBoost => assert_eq!(request.admission.operation,5),
            _ => panic!("unexpected command"),
        }
        let mut owner = HardwareSession::new(root.clone(),false);
        owner.delegated_active = true;
        owner.mode = c["StateSubstitute"]["Mode"].as_u64().map(|v|v as u8);
        let error = || c["MessageSubstitute"].as_str().unwrap().to_owned();
        let mut receipt = match c["StageSubstitute"].as_str().unwrap() {
            "confirmed" => owner.finish(Ok(Outcome::ReadbackConfirmed),false),
            "sent" => owner.finish(Ok(Outcome::CommandSent),false),
            "prewrite-error" => owner.finish(Err(error()),false),
            "attempted-error" => owner.finish(Err(error()),true),
            _ => panic!("unknown source stage"),
        };
        receipt.warning = c["WarningSubstitute"].as_str().map(str::to_owned);
        let state = &c["StateSubstitute"];
        let client = runtime::fixture_client(root.clone(),json!({"Revision":12,"Initialized":true,
            "Active":owner.active(),"Mode":state["Mode"],"Control":{"FanClamp":state["FanClamp"]},
            "RequestedFanBoost":state["RequestedFanBoost"],
            "Admission":{"capabilities":{"performance":true,"fan_boost":true}},
            "PanelPreferences":{"TrayContents":"performance,gpu,battery,panel"}}));
        let (_,mut frame) = panel_wire::project_receipt(request.admission.id,request.admission.operation,receipt);
        frame["Snapshot"] = panel_wire::snapshot(&client);
        for key in ["Mode","FanBoost","RequestedFanBoost","Active"] {
            assert_eq!(frame["Snapshot"][key],c["Expected"][key],"{} {key}",c["Id"]);
        }
        assert_eq!(frame["Outcome"],c["Expected"]["Outcome"]);
        assert_eq!(json!(owner.faulted),c["Expected"]["Faulted"]);
        cases.push(json!({"Id":c["Id"],"Request":c["Request"],"Expected":c["Expected"],
            "WireFrames":[frame],"CorePrivateEvidence":{"StageSubstitute":c["StageSubstitute"],
                "StateSubstitute":state,"HardwareFaulted":owner.faulted,"DeviceTransactionExecuted":false}}));
    }
    let negatives: Vec<Value> = source["NegativeRequests"].as_array().unwrap().iter().map(|v| {
        let raw = serde_json::to_vec(v).unwrap();
        assert!(panel_wire::Request::decode_base(&raw,0).is_none());
        json!({"Request":v,"Decoded":false,"WireFrames":[]})
    }).collect();
    let output = json!({"SchemaVersion":1,"Domain":source["Domain"],"SourcePath":source_path,
        "SourceSha256":crypto::bytes(&fs::read(&source_path).unwrap()).unwrap(),
        "EvidenceLimits":source["EvidenceLimits"],"Cases":cases,"DecodeChecks":decoded,
        "NegativeRequests":negatives});
    let path = project.join("evidence/business-contracts-20261125/performance-v1/core-output.v1.json");
    fs::write(&path,serde_json::to_vec_pretty(&output).unwrap()).unwrap();
    println!("{}",path.display());
}

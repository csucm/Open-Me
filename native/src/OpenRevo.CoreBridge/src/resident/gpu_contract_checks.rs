//! Current/firmware/pending pure projections; OS, firmware and writes are not run.
use super::*;
use crate::resident::{crypto, panel_wire, protocol, runtime};

#[test]
fn gpu_contract_export() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap();
    let source_path = project.join("native/contracts/gpu-mode/v1/cases.json");
    let source: Value = serde_json::from_slice(&fs::read(&source_path).unwrap()).unwrap();
    let root = project.join(".build/gpu-contract-checks");
    fs::create_dir_all(&root).unwrap();
    let root = fs::canonicalize(root).unwrap();
    let mut decoded = Vec::new();
    for c in source["RuntimeDecodeCases"].as_array().unwrap() {
        let actual = Runtime::decode(c["Raw"].as_u64());
        assert_eq!(json!(actual),c["Expected"]);
        decoded.push(json!({"Input":c,"Actual":actual}));
    }
    let mut cases = Vec::new();
    for c in source["Cases"].as_array().unwrap() {
        let raw = serde_json::to_vec(&c["Request"]).unwrap();
        assert!(protocol::decode_after(&raw,0).is_some());
        let request = panel_wire::Request::decode_base(&raw,0).unwrap();
        match panel_wire::action(&request).unwrap() {
            runtime::Command::ReadGpu => assert_eq!(request.admission.operation,8),
            runtime::Command::SelectGpu {target,expected} => {
                assert_eq!(json!(target),c["Request"]["Value"]);
                assert_eq!(json!(expected),c["Request"]["Expected"]);
            }
            _ => panic!("unexpected command"),
        }
        let input = &c["ControlSubstitute"];
        let mut control = GpuControl::new(root.clone());
        control.firmware = FirmwareFact::from_cache_state(&input["Firmware"]);
        control.fresh = input["Fresh"]==true;
        control.declared = input["Declared"]==true;
        control.boot = Some(Boot {boot_unix:0,initial_mode:input["InitialMode"].as_i64().unwrap() as i32,
            firmware_mode:input["Firmware"]["Mode"].as_i64().unwrap() as i32,legacy_pending:input["LegacyPending"]==true});
        control.runtime = Runtime {supported:input["RuntimeSupported"].as_bool(),igpu:input["RuntimeIgpu"].as_bool()};
        let gpu = json!(control.snapshot());
        assert_eq!(gpu,c["Expected"]["Gpu"],"{}",c["Id"]);
        let mut owner = HardwareSession::new(root.clone(),false);
        owner.delegated_active = true;
        let error = || c["MessageSubstitute"].as_str().unwrap().to_owned();
        let receipt = match c["StageSubstitute"].as_str().unwrap() {
            "confirmed" => owner.finish(Ok(Outcome::ReadbackConfirmed),false),
            "skipped" => owner.finish(Ok(Outcome::Skipped),false),
            "sent" => owner.finish(Ok(Outcome::CommandSent),false),
            "prewrite-error" => owner.finish(Err(error()),false),
            "attempted-error" => owner.finish(Err(error()),true),
            "refresh-error" => Receipt::error(Outcome::Unknown,error()),
            _ => panic!("unknown source stage"),
        };
        let client = runtime::fixture_client(root.clone(),json!({"Revision":12,"Initialized":true,
            "Active":owner.active(),"Mode":2,"Gpu":gpu,"Admission":{"capabilities":{}},
            "PanelPreferences":{"TrayContents":"performance,gpu,battery,panel"}}));
        let (_,mut frame) = panel_wire::project_receipt(request.admission.id,request.admission.operation,receipt);
        frame["Snapshot"] = panel_wire::snapshot(&client);
        assert_eq!(frame["Snapshot"]["Gpu"],c["Expected"]["Gpu"]);
        assert_eq!(frame["Snapshot"]["Active"],c["Expected"]["Active"]);
        assert_eq!(frame["Outcome"],c["Expected"]["Outcome"]);
        assert_eq!(json!(owner.faulted),c["Expected"]["Faulted"]);
        cases.push(json!({"Id":c["Id"],"Request":c["Request"],"Expected":c["Expected"],"WireFrames":[frame],
            "CorePrivateEvidence":{"StageSubstitute":c["StageSubstitute"],"HardwareFaulted":owner.faulted,
                "Known":known(&control.firmware),"Supports":[supports(&control.firmware,1),supports(&control.firmware,2),supports(&control.firmware,3)],
                "ControlSubstitute":input,"PhysicalSelectionOrRefreshExecuted":false}}));
    }
    let negatives: Vec<Value> = source["NegativeRequests"].as_array().unwrap().iter().map(|v| {
        let raw = serde_json::to_vec(v).unwrap();
        assert!(panel_wire::Request::decode_base(&raw,0).is_none());
        json!({"Request":v,"Decoded":false,"WireFrames":[]})
    }).collect();
    let output = json!({"SchemaVersion":1,"Domain":source["Domain"],"SourcePath":source_path,
        "SourceSha256":crypto::bytes(&fs::read(&source_path).unwrap()).unwrap(),
        "EvidenceLimits":source["EvidenceLimits"],"Cases":cases,"RuntimeDecodeChecks":decoded,"NegativeRequests":negatives});
    let path = project.join("evidence/business-contracts-20261125/gpu-v1/core-output.v1.json");
    fs::write(&path,serde_json::to_vec_pretty(&output).unwrap()).unwrap();
    println!("{}",path.display());
}

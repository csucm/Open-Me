//! Request/ABI rejection and synthetic read-state projection; never Sensors::read.
use super::*;
use crate::resident::{crypto,hardware::{Outcome,Receipt},panel_wire,runtime};
use std::{fs,path::Path};

#[test]
fn telemetry_contract_export() {
    let project=Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap();
    let source_path=project.join("native/contracts/telemetry-switch/v1/cases.json");
    let source:Value=serde_json::from_slice(&fs::read(&source_path).unwrap()).unwrap();
    let positive:Request=serde_json::from_value(source["PositiveAbiRequest"].clone()).unwrap();
    assert_eq!(positive.core_cpu,Some(67));assert_eq!(positive.generation,3);
    let mut sensors=Sensors::default();
    let handle=(&mut sensors as *mut Sensors).cast();
    let mut output=vec![0u8;65536];let mut negatives=Vec::new();
    for c in source["NegativeAbiRequests"].as_array().unwrap() {
        let raw=c["RawRequest"].as_str().unwrap().as_bytes();
        let code=unsafe {or_native_panel_sensor_read(handle,raw.as_ptr(),raw.len(),output.as_mut_ptr(),16384)};
        assert_eq!(json!(code),c["ExpectedCode"]);
        negatives.push(json!({"Id":c["Id"],"RawRequest":c["RawRequest"],"ActualCode":code,
            "ProductionAbiEarlyReturnExecuted":true,"SensorsReadExecuted":false}));
    }
    let input=vec![b' ';2049];let mut buffers=Vec::new();
    for c in source["BufferNegativeCases"].as_array().unwrap() {
        let code=unsafe {or_native_panel_sensor_read(handle,input.as_ptr(),c["Length"].as_u64().unwrap() as usize,
            output.as_mut_ptr(),c["Capacity"].as_u64().unwrap() as usize)};
        assert_eq!(code,-1);buffers.push(json!({"Input":c,"ActualCode":code,"SensorsReadExecuted":false}));
    }
    let null_code=unsafe {or_native_panel_sensor_read(ptr::null_mut(),input.as_ptr(),1,output.as_mut_ptr(),16384)};
    assert_eq!(null_code,-1);
    let mut cases=Vec::new();
    for c in source["Cases"].as_array().unwrap() {
        let raw=serde_json::to_vec(&c["Request"]).unwrap();
        let request=panel_wire::Request::decode_base(&raw,0).unwrap();assert!(panel_wire::action(&request).is_some());
        let switch=c["SwitchValueSubstitute"].clone();let demand=c["DemandSubstitute"].as_i64().unwrap();
        let summary=json!({"SampledAt":source["At"],"CpuPercent":0.0,"UsedMemoryGiB":12.0,"TotalMemoryGiB":32.0,
            "BatteryPercent":80,"OnAc":true,"Charging":false});
        let details=if (2..=4).contains(&demand) {json!({"Ec":{"CpuFan":1200,"GpuFan":0,
            "BatteryLimit":80,"FanBoost":false,"Status":"explicit offline readings"},
            "Temperature":{"Cpu":67,"Gpu":Value::Null,"CpuSource":"explicit offline Core reading"},
            "Overview":Value::Null,"Power":Value::Null,"Sampling":{"At":source["At"],"Demand":demand,
                "Generation":source["Generation"],"AllowGpu":false,"SampleGpu":false,"Discrete":true,
                "CoreCpu":67,"ProbeCaps":false}})}else{Value::Null};
        let client=runtime::fixture_client(project.join(".build/telemetry-contract-checks"),json!({
            "Revision":12,"Initialized":c["ReadySubstitute"],"Active":c["ActiveSubstitute"],"Mode":2,
            "SystemSummary":if demand!=0 {summary}else{Value::Null},"Details":details,
            "Admission":{"capabilities":{"performance":c["CapabilitySubstitute"],"fan_boost":c["CapabilitySubstitute"]}},
            "Switches":{"Camera":switch,"Microphone":switch,"WinLock":switch,"Wifi":switch,"Bluetooth":switch,
                "Touchpad":switch,"FnLock":switch,"CameraAvailable":c["CameraAvailableSubstitute"],
                "MonochromeLevel":Value::Null,"MonochromeAt":Value::Null},
            "PanelPreferences":{"TrayContents":"performance,gpu,battery,panel"}}));
        let outcome=match c["OutcomeSubstitute"].as_i64().unwrap() {1=>Outcome::Applied,2=>Outcome::ReadbackConfirmed,
            3=>Outcome::CommandSent,6=>Outcome::Unknown,_=>panic!("unknown source outcome")};
        let mut receipt=Receipt::new(outcome);
        if matches!(receipt.outcome,Outcome::Unknown) {receipt.message=Some("离线开关服务结果替身".into());}
        let (_,mut frame)=panel_wire::project_receipt(request.admission.id,request.admission.operation,receipt);
        frame["Snapshot"]=panel_wire::snapshot(&client);
        assert_eq!(frame["Outcome"],c["Expected"]["Outcome"]);
        for key in ["Active","Ready","CanSelectMode"] {assert_eq!(frame["Snapshot"][key],c["Expected"][key]);}
        assert_eq!(frame["Snapshot"]["Switches"]["FnLock"],c["Expected"]["FnLock"]);
        cases.push(json!({"Id":c["Id"],"Request":c["Request"],"Expected":c["Expected"],"WireFrames":[frame],
            "CorePrivateEvidence":{"DemandSubstitute":demand,"ReadingSessionAndOutcomeSubstituted":true,
                "SwitchOrTelemetryServiceExecuted":false}}));
    }
    let result=json!({"SchemaVersion":1,"Domain":source["Domain"],"SourcePath":source_path,
        "SourceSha256":crypto::bytes(&fs::read(&source_path).unwrap()).unwrap(),"EvidenceLimits":source["EvidenceLimits"],
        "Cases":cases,"PositiveAbiRequestDtoDecodedOnly":source["PositiveAbiRequest"],"NegativeAbiChecks":negatives,
        "BufferNegativeChecks":buffers,"NullHandleCode":null_code,"ApiCapacityMax":source["ApiCapacityMax"],
        "UiCurrentBufferBytes":source["UiCurrentBufferBytes"],"SuccessfulReadOverflowExecuted":false,
        "DefaultResourceCleanupCheck":"separate telemetry_cleanup_contract from same source; no OS/GPU resources created"});
    let path=project.join("evidence/business-contracts-20261125/telemetry-v1/core-output.v1.json");
    fs::write(&path,serde_json::to_vec_pretty(&result).unwrap()).unwrap();println!("{}",path.display());
}

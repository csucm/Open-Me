//! R03/R04/X01 pure validators and real frame projection. OS/service results
//! are explicit inputs: this module never calls service execute(4/5/7).
use super::*;
use crate::resident::{crypto, panel_wire, protocol, runtime};
use std::{fs, path::Path};

fn request(value: &Value) -> panel_wire::Request {
    let raw = serde_json::to_vec(value).unwrap();
    let parsed = panel_wire::Request::decode_base(&raw,0).unwrap();
    assert!(protocol::decode_after(&raw,0).is_some());
    assert!(matches!(panel_wire::action(&parsed),Some(runtime::Command::Desktop { .. })));
    parsed
}
fn result_frame(owner: &HardwareSession, id: i64, receipt: Receipt) -> Value {
    let (_,mut frame) = panel_wire::project_receipt(id,27,receipt);
    let client = runtime::fixture_client(owner.root.clone(),json!({"Revision":12,"Initialized":true,
        "Active":owner.active(),"Mode":1,"Admission":{"capabilities":{}},
        "PanelPreferences":{"TrayContents":"performance,gpu,battery,panel"}}));
    frame["Snapshot"] = panel_wire::snapshot(&client);
    frame
}
fn negatives(source: &Value) -> Vec<Value> {
    source["NegativeRequests"].as_array().unwrap().iter().map(|case| {
        let raw = serde_json::to_vec(&json!({"Version":15,"Id":101,"Operation":27,"Desktop":case["Desktop"]})).unwrap();
        assert!(panel_wire::Request::decode_base(&raw,0).is_none(),"{}",case["Id"]);
        json!({"Id":case["Id"],"RawRequest":String::from_utf8(raw).unwrap(),"Decoded":false,"WireFrames":[]})
    }).collect()
}
fn save(project: &Path, name: &str, source_path: &Path, source: &Value,
        cases: Vec<Value>, checks: Value, executed: &[&str]) {
    let output = json!({"SchemaVersion":1,"Action":source["Action"],"RoleIds":source["RoleIds"],
        "SourcePath":source_path,"SourceSha256":crypto::bytes(&fs::read(source_path).unwrap()).unwrap(),
        "EvidenceLimits":source["EvidenceLimits"],"ProductionBoundariesExecuted":executed,
        "NotExecuted":["service execute4/5/7","OS matrix/Gamma/rollback/profile association",
            "actual config/file import persistence","Actor/pipe/Full/Mini/product windows"],
        "Cases":cases,"NegativeRequests":negatives(source),"PureChecks":checks});
    let path = project.join("evidence/business-contracts-20261125").join(name).join("core-output.v1.json");
    fs::write(&path,serde_json::to_vec_pretty(&output).unwrap()).unwrap();
    println!("{}",path.display());
}

#[test]
fn color_icc_contract_export() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap();
    let scratch = project.join(".build/color-icc-contract-checks");
    fs::create_dir_all(&scratch).unwrap();
    let scratch = fs::canonicalize(scratch).unwrap();
    let source_path = project.join("native/contracts/display-color/v1/cases.json");
    let source: Value = serde_json::from_slice(&fs::read(&source_path).unwrap()).unwrap();
    let mut validation = Vec::new();
    for case in source["NativeValidationCases"].as_array().unwrap() {
        let mut value = source["BasePreset"].clone();
        for (key,field) in case["Patch"].as_object().unwrap() { value[key] = field.clone(); }
        let mut native: display_tuning::DisplayColorPreset = serde_json::from_value(value).unwrap();
        if case["InjectNonfiniteGain"]==true { native.gain_r = f32::NAN; }
        let result = native_services::validate_color(&native);
        assert_eq!(json!(result.is_ok()),case["ExpectedValid"],"{}",case["Id"]);
        validation.push(json!({"Id":case["Id"],"Valid":result.is_ok(),"Message":result.err()}));
    }
    let mut matrices = Vec::new();
    for case in source["MatrixCases"].as_array().unwrap() {
        let expected = vec![0.5f32;25];
        let mut actual = vec![0.5f32;case["Length"].as_u64().unwrap() as usize];
        actual[2] += case["Delta"].as_f64().unwrap() as f32;
        if case["InjectNaN"]==true { actual[0]=f32::NAN; }
        let matches = display_tuning::native_color_matrix_matches(&expected,&actual);
        assert_eq!(json!(matches),case["ExpectedMatch"]);
        matrices.push(json!({"Id":case["Id"],"Matches":matches,"OsMatrixReadOrWrite":false}));
    }
    let mut produced = Vec::new();
    for case in source["Cases"].as_array().unwrap() {
        let parsed = request(&case["Request"]);
        let mut owner = HardwareSession::new(scratch.clone(),false);
        owner.delegated_active = true;
        let native: display_tuning::DisplayColorPreset = serde_json::from_value(case["PresetSubstitute"].clone()).unwrap();
        native_services::validate_color(&native).unwrap();
        let receipt = match case["StageSubstitute"].as_str().unwrap() {
            "applied" => Receipt::new(if case["Request"]["Desktop"]["Enabled"]==true {Outcome::ReadbackConfirmed}else{Outcome::ConfigurationSaved}),
            // This is the exact non-hardware error constructor. Calling finish
            // with attempted=true would incorrectly fault the session.
            "attempted-error" => Receipt::error(Outcome::Unknown,case["ServiceMessageSubstitute"].as_str().unwrap()),
            "prewrite-error" => owner.finish(Err(case["ServiceMessageSubstitute"].as_str().unwrap().into()),false),
            _ => panic!("unknown source stage"),
        };
        let mut receipt = receipt;
        let projected = preset(&native,&[]);
        assert_eq!(projected["FactoryAvailable"],false);
        assert_eq!(preset(&native,&[native.clone()])["FactoryAvailable"],true);
        let mut color = case["ColorStateSubstitute"].clone();
        color["ActivePreset"]=projected.clone();
        color["Presets"]=json!([projected]);
        color["Icc"]=Value::Null;
        receipt.payload=Some(json!({"Desktop":{"Color":color}}));
        let frame = result_frame(&owner,parsed.admission.id,receipt);
        assert_eq!(frame["Outcome"],case["Expected"]["Outcome"]);
        assert_eq!(frame["Snapshot"]["Active"],case["Expected"]["Active"]);
        assert_eq!(json!(owner.faulted),case["Expected"]["Faulted"]);
        assert_eq!(frame.get("Message").cloned().unwrap_or(Value::Null),case["Expected"]["Message"]);
        produced.push(json!({"Id":case["Id"],"Request":case["Request"],"Expected":case["Expected"],
            "WireFrames":[frame],"CorePrivateEvidence":{"StageSubstitute":case["StageSubstitute"],
                "HardwareFaulted":owner.faulted,"OsAndPersistenceExecuted":false,
                "ColorStateAndSelectedPresetSubstituted":true,"PresetSelectionAndValuesMergeExecuted":false}}));
    }
    save(project,"color-v1",&source_path,&source,produced,json!({"NativeValidation":validation,"MatrixChecks":matrices}),
        &["strict decode/action","validate_color","values/preset FactoryAvailable",
          "native_color_matrix_matches","Receipt::error Unknown without fault; finish(false)","project_receipt/snapshot"]);

    let source_path = project.join("native/contracts/icc-profile/v1/cases.json");
    let source: Value = serde_json::from_slice(&fs::read(&source_path).unwrap()).unwrap();
    let upload_folder = project.join("evidence/business-contracts-20261125/icc-v1/uploads");
    fs::create_dir_all(&upload_folder).unwrap();
    let mut produced = Vec::new();
    for case in source["Cases"].as_array().unwrap() {
        let parsed = request(&case["Request"]);
        let mut owner = HardwareSession::new(scratch.clone(),false);
        owner.delegated_active=true;
        let mut evidence = json!({"OsOrImportExecuted":false,"HardwareFaulted":false});
        let receipt = if case["Kind"]=="import" {
            let file = &case["ProfileFile"];
            let mut data = fs::read(file["Path"].as_str().unwrap()).unwrap();
            assert_eq!(crypto::bytes(&data).unwrap().to_uppercase(),file["Sha256"].as_str().unwrap());
            match case["Mutation"].as_str().unwrap() {
                "none" => (),
                "magic" => data[36]=0,
                "length" => data[0..4].copy_from_slice(&1u32.to_be_bytes()),
                "tag" => data[132+4..132+8].copy_from_slice(&u32::MAX.to_be_bytes()),
                _ => panic!("unknown mutation"),
            }
            assert_eq!(parsed.upload,data.len());
            let name = case["Request"]["Desktop"]["FileName"].as_str().unwrap();
            let valid = native_services::validate_icc(name,&data);
            assert_eq!(json!(valid.is_ok()),case["Expected"]["ContentValid"]);
            let raw_path = upload_folder.join(format!("{}.bin",case["Id"].as_str().unwrap()));
            fs::write(&raw_path,&data).unwrap();
            evidence["RawUpload"]=json!({"Path":raw_path,"Bytes":data.len(),"Sha256":crypto::bytes(&data).unwrap(),
                "SourceFilePath":file["Path"],"SourceFileSha256":file["Sha256"],"Mutation":case["Mutation"]});
            evidence["UploadCountDecodedByProduction"]=json!(parsed.upload);
            evidence["ContentValidationMessage"]=json!(valid.as_ref().err());
            match valid {
                Err(error) => owner.finish(Err(error),false),
                Ok(()) if case["StageSubstitute"]=="storage-error" => owner.finish(Err(case["MessageSubstitute"].as_str().unwrap().into()),false),
                Ok(()) => Receipt::new(Outcome::ConfigurationSaved),
            }
        } else {
            assert_eq!(parsed.upload,0);
            match case["StageSubstitute"].as_str().unwrap() {
                "service-success" => Receipt::new(Outcome::ReadbackConfirmed),
                "prewrite-error" => owner.finish(Err(case["MessageSubstitute"].as_str().unwrap().into()),false),
                "attempted-error" => Receipt::error(Outcome::Unknown,case["MessageSubstitute"].as_str().unwrap()),
                _ => panic!("unknown stage"),
            }
        };
        let frame = result_frame(&owner,parsed.admission.id,receipt);
        assert_eq!(frame["Outcome"],case["Expected"]["Outcome"],"{}",case["Id"]);
        assert_eq!(frame["Snapshot"]["Active"],case["Expected"]["Active"]);
        assert_eq!(json!(owner.faulted),case["Expected"]["Faulted"]);
        produced.push(json!({"Id":case["Id"],"Request":case["Request"],"Expected":case["Expected"],
            "WireFrames":[frame],"CorePrivateEvidence":evidence}));
    }
    let mut content = Vec::new();
    for case in source["ContentBoundaryCases"].as_array().unwrap() {
        let length = case["Length"].as_u64().unwrap() as usize;
        let mut data = vec![0u8;length];
        data[0..4].copy_from_slice(&(length as u32).to_be_bytes());
        data[36..40].copy_from_slice(b"acsp");
        let valid = native_services::validate_icc("synthetic.icc",&data).is_ok();
        assert_eq!(json!(valid),case["ExpectedValid"]);
        content.push(json!({"Id":case["Id"],"Length":length,"Valid":valid,"Input":"synthetic minimum tag-free header, not a full real-world color profile"}));
    }
    save(project,"icc-v1",&source_path,&source,produced,json!({"ContentBoundaries":content}),
        &["strict decode/action/upload byte count","validate_icc on real repository profile bytes and explicit mutations",
          "Receipt::error Unknown without fault; finish(false)","project_receipt/snapshot"]);
}

#[test]
fn color_wide_contract_export() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap();
    let source_path = project.join("native/contracts/display-color/supplement-wide-v1/cases.json");
    let source: Value = serde_json::from_slice(&fs::read(&source_path).unwrap()).unwrap();
    let related = &source["RelatedV1Source"];
    assert_eq!(crypto::bytes(&fs::read(related["Path"].as_str().unwrap()).unwrap()).unwrap().to_uppercase(),related["Sha256"]);
    let native: Vec<display_tuning::DisplayColorPreset> = serde_json::from_value(source["PresetsSubstitute"].clone()).unwrap();
    for p in &native { native_services::validate_color(p).unwrap(); }
    let choices: Vec<Value> = native.iter().map(|p|preset(p,&[])).collect();
    let wide = &choices[0];
    let negative = json!({"Version":15,"Id":3,"Operation":27,"Desktop":{"Command":"color",
        "PresetId":wide["Id"],"Enabled":true,"Factory":false,"Values":wide["Values"]}});
    let decoded = panel_wire::Request::decode_base(&serde_json::to_vec(&negative).unwrap(),0).is_some();
    assert_eq!(json!(decoded),source["ExpectedWideEditDecoded"]);
    let mut cases = Vec::new();
    let owner = HardwareSession::new(project.join(".build/color-wide-contract-checks"),false);
    for (i,c) in source["Cases"].as_array().unwrap().iter().enumerate() {
        let raw = json!({"Version":15,"Id":i+1,"Operation":27,"Desktop":{"Command":"read","Group":2}});
        let parsed = request(&raw);
        let mut color = source["StateSubstitute"].clone();
        color["ActivePreset"] = choices.iter().find(|v|v["Id"]==c["ActivePresetId"]).unwrap().clone();
        color["Presets"] = json!(choices);
        color["Icc"] = Value::Null;
        let mut receipt = Receipt::new(Outcome::Applied);
        receipt.payload = Some(json!({"Desktop":{"Color":color}}));
        let frame = result_frame(&owner,parsed.admission.id,receipt);
        assert_eq!(frame["Outcome"],c["ExpectedOutcome"]);
        cases.push(json!({"Id":c["Id"],"Request":raw,"ActivePresetId":c["ActivePresetId"],"WireFrames":[frame]}));
    }
    let output = json!({"SchemaVersion":1,"Domain":source["Domain"],"SourcePath":source_path,
        "SourceSha256":crypto::bytes(&fs::read(&source_path).unwrap()).unwrap(),"RelatedV1Source":related,
        "EvidenceLimits":source["EvidenceLimits"],"Cases":cases,
        "NegativeRequest":{"Request":negative,"Decoded":decoded,"WireFrames":[]}});
    let path = project.join("evidence/business-contracts-20261125/color-wide-v1/core-output.v1.json");
    fs::write(&path,serde_json::to_vec_pretty(&output).unwrap()).unwrap();
    println!("{}",path.display());
}

#[test]
fn icc_readonly_contract_export() {
    let project=Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap();
    let source_path=project.join("native/contracts/icc-profile/supplement-readonly-v1/cases.json");
    let source:Value=serde_json::from_slice(&fs::read(&source_path).unwrap()).unwrap();
    let related=&source["RelatedFrozenSource"];
    assert_eq!(crypto::bytes(&fs::read(related["Path"].as_str().unwrap()).unwrap()).unwrap().to_uppercase(),related["Sha256"]);
    let native:display_tuning::DisplayColorPreset=serde_json::from_value(source["ColorPresetSubstitute"].clone()).unwrap();
    native_services::validate_color(&native).unwrap();let projected=preset(&native,&[]);
    let owner=HardwareSession::new(project.join(".build/icc-readonly-contract-checks"),false);
    let mut cases=Vec::new();
    for (i,c) in source["Cases"].as_array().unwrap().iter().enumerate() {
        let icc=icc_snapshot(&c["CalibrationStateSubstitute"]);
        assert_eq!(json!(icc.is_none()),c["ExpectedIccNull"]);
        if let Some(v)=&icc {
            assert_eq!(json!(v["Profiles"].as_array().unwrap().len()),c["ExpectedValidProfiles"]);
            assert_eq!(v["ActiveProfile"],"icc_a");
            assert_eq!(v["Profiles"][1]["Name"].as_str().unwrap().chars().count(),160);
        }
        let raw=json!({"Version":15,"Id":i+1,"Operation":27,"Desktop":{"Command":"read","Group":2}});
        let parsed=request(&raw);
        let mut receipt=Receipt::new(Outcome::Applied);
        receipt.payload=Some(json!({"Desktop":{"Color":{"RuntimeEnabled":false,"SavedEnabled":false,
            "GammaApplied":false,"ActivePreset":projected,"Presets":[projected],"Icc":icc}}}));
        let frame=result_frame(&owner,parsed.admission.id,receipt);
        cases.push(json!({"Id":c["Id"],"Request":raw,"CalibrationStateSubstitute":c["CalibrationStateSubstitute"],
            "ExpectedIccNull":c["ExpectedIccNull"],"WireFrames":[frame],"OsReadOrSelectionExecuted":false}));
    }
    let output=json!({"SchemaVersion":1,"Domain":source["Domain"],"SourcePath":source_path,
        "SourceSha256":crypto::bytes(&fs::read(&source_path).unwrap()).unwrap(),"RelatedFrozenSource":related,
        "EvidenceLimits":source["EvidenceLimits"],"Cases":cases});
    let path=project.join("evidence/business-contracts-20261125/icc-readonly-v1/core-output.v1.json");
    fs::write(&path,serde_json::to_vec_pretty(&output).unwrap()).unwrap();println!("{}",path.display());
}

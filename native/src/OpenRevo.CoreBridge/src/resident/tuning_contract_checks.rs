//! Tuning pure boundaries and the real early Baseline rejection, without Read/apply.
use super::*;
use crate::resident::{crypto, gpu::GpuState, panel_wire, protocol, runtime};
use super::super::PerformanceState;

#[path = "test-fixtures/tuning_save_regression_checks.rs"]
mod tuning_save_regression_checks;

fn state(input: &Value) -> TuningSnapshot {
    TuningSnapshot {
        performance: PerformanceState { tables:vec![0;96],latch:0,ap:0,index:0,silent:0,
            custom:0,isolated:0,ramp:0,clamp:0,trigger:0 },
        registers:serde_json::from_value(input["Registers"].clone()).unwrap(),
        gpu:serde_json::from_value::<GpuState>(input["Gpu"].clone()).unwrap(),
        tj_max:input["TjMax"].as_i64().unwrap() as i32,amd:input["Amd"]==true,
        cpu_tuning:input["CpuTuning"]==true,cpu_ceilings:input["CpuCeilings"].clone(),
    }
}
fn patched(base: &Value, patch: &Value) -> Value {
    let mut value = base.clone();
    for (key,v) in patch.as_object().unwrap() {value[key]=v.clone();}
    value
}
fn assert_tuning_command_matches_value(command: &TuningCommand, expected: &Value) {
    let obj = expected.as_object().expect("tuning request must be object");
    assert_eq!(expected["Action"].as_i64(), Some(command.action_code() as i64));
    match expected.get("Baseline").filter(|v| !v.is_null()) {
        Some(v) => assert!(command.baseline.eq_ignore_ascii_case(v.as_str().unwrap())),
        None => assert_eq!(command.baseline, "00000000-0000-0000-0000-000000000000"),
    }
    let allowed = ["Action","Baseline","PresetId","Name","Profile","Declared","Limit","Watts","Bytes"];
    for k in obj.keys() { assert!(allowed.contains(&k.as_str()), "unexpected key {k}"); }
    let absent = |keys: &[&str]| for k in keys {
        assert!(expected.get(*k).is_none_or(Value::is_null), "unexpected field {k}");
    };
    match &command.action {
        TuningAction::Read | TuningAction::OpenDirectory => {
            absent(&["PresetId","Name","Profile","Declared","Limit","Watts","Bytes"]);
        }
        TuningAction::Apply(profile) => {
            assert_eq!(json!(profile), expected["Profile"]);
            absent(&["PresetId","Name","Declared","Limit","Watts","Bytes"]);
        }
        TuningAction::SetCeiling { limit, watts } => {
            assert_eq!(expected["Limit"].as_u64(), Some(*limit as u64));
            assert_eq!(expected["Watts"].as_i64(), Some(*watts as i64));
            absent(&["PresetId","Name","Profile","Declared","Bytes"]);
        }
        TuningAction::SelectPreset(id) | TuningAction::RestorePreset(id) | TuningAction::DeletePreset(id) => {
            assert_eq!(expected["PresetId"].as_str(), Some(id.as_str()));
            absent(&["Name","Profile","Declared","Limit","Watts","Bytes"]);
        }
        TuningAction::CreatePreset(title) => {
            assert_eq!(expected["Name"].as_str(), Some(title.as_str()));
            absent(&["PresetId","Profile","Declared","Limit","Watts","Bytes"]);
        }
        TuningAction::SavePreset { target, profile } => {
            assert_eq!(json!(profile), expected["Profile"]);
            match target {
                SavePresetTarget::Existing(id) => {
                    assert_eq!(expected["PresetId"].as_str(), Some(id.as_str()));
                    absent(&["Name","Declared","Limit","Watts","Bytes"]);
                }
                SavePresetTarget::New(title) => {
                    assert_eq!(expected["Name"].as_str(), Some(title.as_str()));
                    absent(&["PresetId","Declared","Limit","Watts","Bytes"]);
                }
            }
        }
        TuningAction::RenamePreset { id, name, profile } => {
            assert_eq!(expected["PresetId"].as_str(), Some(id.as_str()));
            assert_eq!(expected["Name"].as_str(), Some(name.as_str()));
            assert_eq!(json!(profile), expected["Profile"]);
            absent(&["Declared","Limit","Watts","Bytes"]);
        }
        TuningAction::ImportPreset { bytes } => {
            assert_eq!(expected["Bytes"].as_u64(), Some(*bytes as u64));
            absent(&["PresetId","Name","Profile","Declared","Limit","Watts"]);
        }
        TuningAction::ExportPreset { id, profile } => {
            assert_eq!(expected.get("PresetId").and_then(Value::as_str), id.as_deref());
            assert_eq!(json!(profile), expected["Profile"]);
            absent(&["Name","Declared","Limit","Watts","Bytes"]);
        }
        TuningAction::SaveDeclared(declared) | TuningAction::ApplyDeclared(declared) => {
            assert_eq!(serde_json::to_value(declared).unwrap(), expected["Declared"]);
            absent(&["PresetId","Name","Profile","Limit","Watts","Bytes"]);
        }
    }
}

#[test]
fn tuning_contract_export() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap();
    let source_path = project.join("native/contracts/tuning-profile/v2/cases.json");
    let source: Value = serde_json::from_slice(&fs::read(&source_path).unwrap()).unwrap();
    let root = project.join(".build/tuning-contract-checks");
    let available = state(&source["StateSubstitute"]);
    let profile: TuningProfile = serde_json::from_value(source["BaseProfile"].clone()).unwrap();
    let ranges: Vec<_> = (0..3).map(|i|available.ceiling_range(i)).collect();
    assert_eq!(json!(ranges),source["ExpectedCeilingRanges"]);
    assert_eq!(json!(available.limits()),source["ExpectedLimits"]);
    let mut clamp = available.clone();
    clamp.cpu_ceilings = source["CeilingClampSubstitute"].clone();
    assert_eq!(json!(clamp.limits()),source["ExpectedClampedLimits"]);
    let mut validations = Vec::new();
    for c in source["ProfileValidationCases"].as_array().unwrap() {
        let value = patched(&source["BaseProfile"],&c["Patch"]);
        let p: TuningProfile = serde_json::from_value(value.clone()).unwrap();
        let mut s = available.clone();
        if c["GpuUnknown"]==true {s.gpu.capabilities.supported=false;}
        let result = s.validate(&p,c["Draft"]==true);
        assert_eq!(json!(result.is_ok()),c["ExpectedValid"],"{}",c["Id"]);
        let raw = serde_json::to_vec(&json!({"Version":15,"Id":1,"Operation":34,
            "Tuning":{"Action":2,"Baseline":source["Baseline"],"Profile":value}})).unwrap();
        assert!(panel_wire::Request::decode_base(&raw,0).is_some());
        validations.push(json!({"Id":c["Id"],"WireAccepted":true,"BusinessValid":result.is_ok(),
            "Message":result.err(),"Draft":c["Draft"]}));
    }
    let mut excessive = profile.clone();
    excessive.pl1=230;excessive.pl2=230;excessive.pl4=255;
    let fitted = available.fit_profile(excessive);
    available.validate(&fitted,true).unwrap();
    let mut names = Vec::new();
    for c in source["NameCases"].as_array().unwrap() {
        let result = name(c["Value"].as_str().unwrap());
        assert_eq!(json!(result.is_ok()),c["ExpectedValid"]);
        names.push(json!({"Input":c,"Actual":result.ok()}));
    }
    let mut ids = Vec::new();
    for c in source["FileIdCases"].as_array().unwrap() {
        let result = profile_file(&root,c["Value"].as_str().unwrap());
        assert_eq!(json!(result.is_ok()),c["ExpectedValid"]);
        ids.push(json!({"Input":c,"Path":result.ok(),"FileOpened":false}));
    }
    let preset = Preset {id:"user_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),name:"离线调校".into(),
        icon:"performance".into(),built_in:false,profile:profile.clone(),adjustments:Vec::new()};
    let exported = export(&preset).unwrap();
    let mut uploads = Vec::new();
    let upload_folder = project.join("evidence/business-contracts-20261125/tuning-v2/uploads");
    fs::create_dir_all(&upload_folder).unwrap();
    for encoding in source["EncodingCases"].as_array().unwrap() {
        let mut bytes = Vec::new();
        match encoding.as_str().unwrap() {
            "utf8" => bytes.extend_from_slice(exported.as_bytes()),
            "utf8-bom" => {bytes.extend_from_slice(&[0xef,0xbb,0xbf]);bytes.extend_from_slice(exported.as_bytes());}
            "utf16-le" | "utf16-be" => {
                let little = encoding=="utf16-le";
                bytes.extend_from_slice(if little {&[0xff,0xfe]}else{&[0xfe,0xff]});
                for w in exported.encode_utf16() {bytes.extend_from_slice(&if little {w.to_le_bytes()}else{w.to_be_bytes()});}
            }
            _ => panic!("unknown encoding"),
        }
        let value: Value = parse(&bytes).unwrap();
        assert_eq!(value["native_profile"],json!(profile));
        let raw = json!({"Version":15,"Id":1,"Operation":34,"Tuning":{"Action":9,
            "Baseline":source["Baseline"],"Bytes":bytes.len()}});
        let parsed = panel_wire::Request::decode_base(&serde_json::to_vec(&raw).unwrap(),0).unwrap();
        assert_eq!(parsed.upload,bytes.len());
        let path = upload_folder.join(format!("{}.bin",encoding.as_str().unwrap()));
        fs::write(&path,&bytes).unwrap();
        uploads.push(json!({"Encoding":encoding,"Request":raw,"Path":path,"Bytes":bytes.len(),
            "Sha256":crypto::bytes(&bytes).unwrap(),"ParsedNativeProfileMatches":true,"FullImportExecuted":false}));
    }
    assert!(parse::<Value>(&[0xff,0xfe,1]).is_err());
    let mut actions = Vec::new();
    for c in source["Actions"].as_array().unwrap() {
        let raw = serde_json::to_vec(&c["Request"]).unwrap();
        assert!(protocol::decode_after(&raw,0).is_some());
        let parsed = panel_wire::Request::decode_base(&raw,0).unwrap();
        match panel_wire::action(&parsed).unwrap() {
            runtime::Command::TuningEditor {request,..} => assert_tuning_command_matches_value(&request,&c["Request"]["Tuning"]),
            _ => panic!("unexpected command"),
        }
        actions.push(json!({"Action":c["Action"],"Request":c["Request"],"Decoded":true,
            "ServiceBodyExecuted":false,"UploadBytes":parsed.upload}));
    }
    let mut editor = TuningEditor::new(root.clone());
    editor.baseline = source["Baseline"].as_str().map(str::to_owned);
    editor.classic = Some(available.clone());editor.current=Some(profile);
    editor.presets=vec![preset];editor.selected=Some("user_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into());
    let classic = editor.snapshot(&Value::Null).unwrap();
    let mut declared = TuningEditor::new(root.clone());
    declared.baseline = editor.baseline.clone();
    declared.manifest=source["DeclaredManifest"].as_str().map(str::to_owned);
    declared.declared=Some(source["DeclaredCapabilitiesSubstitute"].clone());
    let mut declared_checks = Vec::new();
    for c in source["DeclaredCases"].as_array().unwrap() {
        let request = patched(&source["DeclaredProfile"],&c["Patch"]);
        let result = declared.declared_profile(&request);
        assert_eq!(json!(result.is_ok()),c["ExpectedValid"]);
        declared_checks.push(json!({"Id":c["Id"],"Validated":result.as_ref().ok(),"Error":result.err()}));
    }
    let saved = declared.declared_profile(&source["DeclaredProfile"]).unwrap();
    let prefs = json!({"DeclaredTuning":saved});
    let declared_snapshot = declared.snapshot(&prefs).unwrap();
    assert!(declared_snapshot["Declared"]["Saved"].get("Manifest").is_none(),
        "public Saved leaked persisted Manifest");
    assert_eq!(prefs["DeclaredTuning"]["Manifest"],source["DeclaredManifest"]);
    let mut public_saved_cases = Vec::new();
    let mut saved_value_checks = Vec::new();
    for (i,c) in source["PublicSavedProjectionCases"].as_array().unwrap().iter().enumerate() {
        let mut private_saved = patched(&saved,&c["SavedPatch"]);
        for key in c["RemoveSavedFields"].as_array().unwrap() {
            private_saved.as_object_mut().unwrap().remove(key.as_str().unwrap());
        }
        if c["AddPointExtension"]==true || c["RemovePointField"].is_string() || c["NullPointField"].is_string() {
            for key in ["CpuCurve","GpuCurve"] {
                for point in private_saved[key].as_array_mut().unwrap() {
                    if c["AddPointExtension"]==true {point["HistoricalPointExtension"]=json!(true);}
                    if let Some(field)=c["RemovePointField"].as_str() {point.as_object_mut().unwrap().remove(field);}
                    if let Some(field)=c["NullPointField"].as_str() {point[field]=Value::Null;}
                }
            }
        }
        let case_prefs=if c["HasSaved"]==true {json!({"DeclaredTuning":private_saved})}else{json!({})};
        let original=case_prefs.clone();
        let observed=declared.snapshot(&case_prefs).unwrap();
        assert_eq!(observed["Declared"]["Saved"],c["ExpectedSaved"],"{}",c["Id"]);
        assert_eq!(case_prefs,original);
        let evidence=json!({"Id":c["Id"],"Snapshot":observed,"PrivatePreferencesUnchanged":true,
            "PersistedProfileSubstitute":case_prefs,"ProductionSnapshotExecuted":true});
        if c["PureValueOnly"]==true {
            saved_value_checks.push(evidence);
        } else {
            let id=1001+i as i64;
            let request=json!({"Version":15,"Id":id,"Operation":34,"Tuning":{"Action":1}});
            assert!(panel_wire::Request::decode_base(&serde_json::to_vec(&request).unwrap(),0).is_some());
            let mut receipt=Receipt::new(Outcome::Applied);
            receipt.payload=Some(json!({"Tuning":observed}));
            let (_,frame)=panel_wire::project_receipt(id,34,receipt);
            public_saved_cases.push(json!({"Id":c["Id"],"Request":request,"WireFrames":[frame],
                "Evidence":evidence,"ServiceOutcomeSubstituted":true,"ActorExecuted":false}));
        }
    }
    let mut baseline_cases = Vec::new();
    for baseline in [None,source["StaleBaseline"].as_str()] {
        let mut owner = HardwareSession::new(root.clone(),false);owner.delegated_active=true;
        let mut e = TuningEditor::new(root.clone());e.baseline=baseline.map(str::to_owned);
        let request = json!({"Action":14,"Baseline":source["Baseline"]});
        let dto: contract::PanelTuningRequest = serde_json::from_value(request.clone()).unwrap();
        let typed_request = tuning_command(&dto).unwrap();
        let mut prefs = json!({"Untouched":true});
        let receipt=owner.tuning_editor_command(&mut e,&typed_request,None,&mut prefs);
        assert!(matches!(receipt.outcome,Outcome::Rejected));assert!(!owner.faulted);
        assert!(receipt.payload.is_none());assert_eq!(prefs,json!({"Untouched":true}));
        let (_,frame)=panel_wire::project_receipt(20,34,receipt);
        baseline_cases.push(json!({"ExistingBaseline":baseline,"Request":request,"WireFrames":[frame],
            "ProductionEarlyReturnExecuted":true,"Faulted":owner.faulted,"PrefsUnchanged":true}));
    }
    let mut cases=Vec::new();
    for (i,c) in source["ProjectionCases"].as_array().unwrap().iter().enumerate() {
        let outcome=match c["Outcome"].as_str().unwrap() {
            "Applied"=>Outcome::Applied,"ReadbackConfirmed"=>Outcome::ReadbackConfirmed,
            "CommandSent"=>Outcome::CommandSent,"ConfigurationSaved"=>Outcome::ConfigurationSaved,
            "ConfigurationSaveFailed"=>Outcome::ConfigurationSaveFailed,"Rejected"=>Outcome::Rejected,
            "Unknown"=>Outcome::Unknown,_=>panic!("unknown outcome"),
        };
        let mut receipt=Receipt::new(outcome);
        let mut tuning=if c["Channel"]=="declared" {declared_snapshot.clone()}else{classic.clone()};
        if c["Channel"]=="classic-export" {tuning["Export"]=json!(exported);tuning["ExportName"]=json!("离线调校.json");}
        receipt.payload=Some(json!({"Tuning":tuning}));
        if matches!(receipt.outcome,Outcome::Rejected|Outcome::Unknown|Outcome::ConfigurationSaveFailed) {
            receipt.message=Some("离线调校服务结果替身".into());
        }
        let client=runtime::fixture_client(root.clone(),json!({"Revision":12,"Initialized":true,
            "Active":c["Active"],"Mode":4,"Admission":{"capabilities":{}},
            "PanelPreferences":{"TrayContents":"performance,gpu,battery,panel"}}));
        let (_,mut frame)=panel_wire::project_receipt(i as i64+1,34,receipt);
        frame["Snapshot"]=panel_wire::snapshot(&client);
        assert_eq!(frame["Outcome"],c["ExpectedWire"]);
        cases.push(json!({"Id":c["Id"],"ExpectedOutcome":c["ExpectedWire"],"WireFrames":[frame],
            "ServiceResultAndSessionSubstituted":true}));
    }
    let output=json!({"SchemaVersion":2,"Domain":source["Domain"],"SourcePath":source_path,
        "SourceSha256":crypto::bytes(&fs::read(&source_path).unwrap()).unwrap(),"EvidenceLimits":source["EvidenceLimits"],
        "StateSubstitute":source["StateSubstitute"],"Cases":cases,"Actions":actions,"BaselineCases":baseline_cases,
        "ProfileValidation":validations,"CeilingRanges":ranges,"Limits":available.limits(),"ClampedLimits":clamp.limits(),
        "FittedDraft":fitted,"DeclaredChecks":declared_checks,"NameChecks":names,"FileIdChecks":ids,
        "Uploads":uploads,"OddUtf16Rejected":true,"PreviousVersion":source["PreviousVersion"],
        "PublicSavedCases":public_saved_cases,"SavedValueChecks":saved_value_checks,
        "TemperatureCheck":"not rerun for v2; unchanged temperature function has frozen v1 same-data evidence"});
    let path=project.join("evidence/business-contracts-20261125/tuning-v2/core-output.v2.json");
    fs::write(&path,serde_json::to_vec_pretty(&output).unwrap()).unwrap();println!("{}",path.display());
}

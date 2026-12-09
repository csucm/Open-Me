//! Independent missing-custom evidence; original v1 samples remain frozen.
use super::*;
use crate::resident::{crypto, panel_wire, protocol, runtime};

#[test]
fn custom_missing_contract_export() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap();
    let source_path = project.join("native/contracts/performance-fan/supplement-custom-missing-v1/cases.json");
    let source_bytes = fs::read(&source_path).unwrap();
    let source: Value = serde_json::from_slice(&source_bytes).unwrap();
    let related = &source["RelatedFrozenPerformance"];
    let frozen_bytes = fs::read(project.join(related["Path"].as_str().unwrap())).unwrap();
    assert_eq!(json!(crypto::bytes(&frozen_bytes).unwrap()), related["Sha256"]);
    let frozen: Value = serde_json::from_slice(&frozen_bytes).unwrap();
    let find = |id: &str| frozen["Cases"].as_array().unwrap().iter()
        .find(|c| c["Id"] == id).unwrap();
    let snapshot = find(related["SnapshotCase"].as_str().unwrap())["WireFrames"][0]["Snapshot"].clone();
    let classic = find(related["ClassicReferenceCase"].as_str().unwrap());
    assert!(classic["WireFrames"][0].get("Tuning").is_none());
    let tuning = &source["RelatedFrozenTuningSource"];
    let tuning_bytes = fs::read(project.join(tuning["Path"].as_str().unwrap())).unwrap();
    assert_eq!(json!(crypto::bytes(&tuning_bytes).unwrap()), tuning["Sha256"]);
    let original_tuning: Value = serde_json::from_slice(&tuning_bytes).unwrap();
    let case = &source["Case"];
    let admission = &case["DeclaredAdmissionSubstitute"];
    assert_eq!(admission["manifest"], original_tuning["DeclaredManifest"]);
    assert_eq!(admission["declared_tuning"], original_tuning["DeclaredCapabilitiesSubstitute"]);
    let raw = serde_json::to_vec(&case["Request"]).unwrap();
    assert!(protocol::decode_after(&raw, 0).is_some());
    let request = panel_wire::Request::decode_base(&raw, 0).unwrap();
    assert!(matches!(panel_wire::action(&request), Some(runtime::Command::Factory { mode: 4, .. })));

    let mut owner = HardwareSession::new(project.join(".build/custom-missing-contract"), false);
    owner.delegated_active = true;
    owner.admission = admission.clone();
    let mut editor = TuningEditor::new(project.join(".build/custom-missing-contract"));
    let mut prefs = case["PreferencesSubstitute"].clone();
    // The real declared Action1 generates a GUID. No probe/apply branch is taken.
    let receipt = owner.select_saved_custom(&mut editor, &mut prefs);
    assert!(matches!(&receipt.outcome, Outcome::Rejected));
    assert_eq!(receipt.message.as_deref(), case["Expected"]["Message"].as_str());
    assert_eq!(prefs, case["PreferencesSubstitute"]);
    assert!(owner.active() && !owner.faulted);
    let observed = editor.snapshot(&prefs).unwrap();
    assert_eq!(observed["Baseline"].as_str().unwrap().len(), 36);
    assert!(observed["Declared"].is_object());
    assert!(observed["Declared"]["Saved"].is_null());
    assert_eq!(receipt.payload.as_ref().unwrap()["Tuning"], observed);
    let (_, mut frame) = panel_wire::project_receipt(request.admission.id, request.admission.operation, receipt);
    assert_eq!(frame["Outcome"], case["Expected"]["Outcome"]);
    assert_eq!(frame["Tuning"], observed);
    frame["Snapshot"] = snapshot.clone();
    let output = json!({"SchemaVersion":1,"Domain":source["Domain"],
        "SourcePath":source_path,"SourceSha256":crypto::bytes(&source_bytes).unwrap(),
        "EvidenceLimits":source["EvidenceLimits"],"RelatedFrozenPerformance":related,
        "RelatedFrozenTuningSource":tuning,"Cases":[{"Id":case["Id"],"Request":case["Request"],
            "WireFrames":[frame],"CorePrivateEvidence":{"GuidGenerationExecuted":true,
                "GeneratedBaseline":observed["Baseline"],"ProductionSelectSavedCustomExecuted":true,
                "ProductionAction1Executed":true,"PreferencesUnchanged":prefs==case["PreferencesSubstitute"],
                "Active":owner.active(),"Faulted":owner.faulted,
                "SnapshotSourceCase":related["SnapshotCase"],"SnapshotReferenceUnmodified":true,
                "ActorExecuted":false,"HardwareProbeOrApplyExecuted":false}}],
        "ClassicMissingReference":{"Source":related["Path"],"SourceSha256":related["Sha256"],
            "CaseId":related["ClassicReferenceCase"],"Outcome":classic["WireFrames"][0]["Outcome"],
            "HasTuning":false,"ExistingReceiptWasSubstituted":true,"ClassicServiceExecuted":false}});
    let path = project.join("evidence/business-contracts-20261125/performance-custom-missing-v1/core-output.v1.json");
    fs::write(&path, serde_json::to_vec_pretty(&output).unwrap()).unwrap();
    println!("{}", path.display());
}

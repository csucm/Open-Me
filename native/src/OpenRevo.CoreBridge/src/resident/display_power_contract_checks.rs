//! Pure display state and real safe early returns. No WMI/OS writes or sleeps.
use super::*;
use crate::resident::{crypto, hardware::{Outcome,Receipt},panel_wire,runtime};
use openrevo_core::system::session_power::SessionPower;
use std::{fs,path::Path};

fn panel() -> PanelState {
    PanelState {width:1920,height:1080,hertz:60,rates:vec![60,120],device:r"\\.\DISPLAY1".into(),
        panel:"OFFLINE".into(),monitor_path:r"\\?\DISPLAY#OFFLINE#A".into(),
        instance:Some(r"DISPLAY\OFFLINE\A".into()),source_adapter:Default::default(),target_adapter:Default::default()}
}
#[test]
fn display_power_contract_export() {
    let project=Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap();
    let source_path=project.join("native/contracts/display-power/v1/cases.json");
    let source:Value=serde_json::from_slice(&fs::read(&source_path).unwrap()).unwrap();
    let mut reports=Vec::new();
    for c in source["BrightnessReports"].as_array().unwrap() {
        let mut d=Display::default();d.panel=Some(panel());d.brightness=Some(60);
        let mut old=panel();if c["SamePanel"]!=true {old.monitor_path.push_str("-other");}
        let (tx,rx)=mpsc::channel();
        d.brightness_job=Some(BrightnessJob {panel:old,write:true,gate:Arc::new(AtomicU8::new(ISSUED)),reply:rx});
        tx.send(BrightnessReport {actual:c["Actual"].as_u64().map(|v|v as u8),
            result:if c["ResultOk"]==true {Ok(())}else{Err("离线驱动结果替身".into())}}).unwrap();
        let result=d.receive_brightness(Duration::ZERO).unwrap();
        assert_eq!(json!(result.is_err()),c["ExpectedError"]);
        assert_eq!(json!(d.brightness),c["ExpectedBrightness"]);
        reports.push(json!({"Id":c["Id"],"ActualSnapshot":d.snapshot(),"Error":result.err(),
            "SyntheticReport":true,"DeviceReadExecuted":false}));
    }
    let (tx,rx)=mpsc::channel();
    let gate=Arc::new(AtomicU8::new(PREPARING));
    let job=BrightnessJob {panel:panel(),write:true,gate:gate.clone(),reply:rx};
    assert!(job.may_write());job.cancel_before_write();assert!(!job.may_write());
    assert_eq!(gate.load(Ordering::Acquire),CANCELLED);drop(tx);drop(job);
    let (tx,rx)=mpsc::channel();
    let issued=BrightnessJob {panel:panel(),write:true,gate:Arc::new(AtomicU8::new(ISSUED)),reply:rx};
    issued.cancel_before_write();assert!(issued.may_write());drop(tx);drop(issued);
    let now=Instant::now();let mut d=Display::default();
    assert!(d.visible_read_due(now));d.last_read_attempt=Some(now);
    assert!(!d.visible_read_due(now+Duration::from_secs(2)));
    assert!(d.visible_read_due(now+Duration::from_secs(3)));
    d.panel=Some(panel());d.brightness=Some(0);assert!(!d.visible_read_due(now+Duration::from_secs(4)));
    d.invalidate();assert!(d.visible_read_due(now+Duration::from_secs(4)));
    let mut trials=Vec::new();
    for c in source["TrialEarlyCases"].as_array().unwrap() {
        let mut d=Display::default();
        let id="11111111-1111-1111-1111-111111111111";
        let kind=c["Kind"].as_str().unwrap();
        let result=match kind {
            "begin-no-panel"=>d.begin_trial(60,120).map(|_|()),
            "begin-wrong-expected"=>{d.panel=Some(panel());d.begin_trial(144,120).map(|_|())},
            "begin-existing"=>{d.trial=Some(Trial {ticket:TrialTicket {id:id.into(),target:120,deadline_unix_ms:0},previous:panel(),started:now});d.begin_trial(60,120).map(|_|())},
            _=>{
                if kind!="finish-missing" {
                    let kept=kind.starts_with("finish-kept");
                    d.last_trial=Some(super::super::state_snapshot::LastTrialFact { id:id.into(), kept, confirmed_hertz:Some(60),
                        error:if kind=="finish-error" {Some("离线恢复失败".into())}else{None} });
                }
                let keep=matches!(kind,"finish-kept-repeat"|"finish-restored-conflict");
                d.finish_trial(id,keep)
            }
        };
        assert_eq!(json!(result.is_ok()),c["ExpectedOk"],"{}",c["Id"]);
        trials.push(json!({"Id":c["Id"],"Ok":result.is_ok(),"Message":result.err(),
            "ProductionEarlyReturnExecuted":true,"OsTrialExecuted":false}));
    }
    let mut power=SessionPower::default();assert!(!power.keep_awake_enabled());
    assert_eq!(power.begin_screen_off(),350);assert_eq!(power.begin_screen_off(),0);
    power.finish_screen_off();assert_eq!(power.begin_screen_off(),350);power.finish_screen_off();
    let mut cases=Vec::new();
    for c in source["Cases"].as_array().unwrap() {
        let raw=serde_json::to_vec(&c["Request"]).unwrap();
        let request=panel_wire::Request::decode_base(&raw,0).unwrap();assert!(panel_wire::action(&request).is_some());
        let code=c["OutcomeFinalSubstitute"].as_i64().unwrap();
        let mut d=Display::new(c["LowRefreshSubstitute"]==true);
        let mut current=panel();current.hertz=c["HertzSubstitute"].as_u64().unwrap() as u32;d.panel=Some(current);
        d.brightness=c["BrightnessSubstitute"].as_u64().map(|v|v as u8);
        let client=runtime::fixture_client(project.join(".build/display-power-contract-checks"),json!({
            "Revision":12,"Initialized":true,"Active":c["SessionActiveSubstitute"],"Mode":2,"KeepAwake":c["KeepAwakeSubstitute"],
            "Display":d.snapshot(),"Admission":{"capabilities":{}},
            "PanelPreferences":{"TrayContents":"performance,gpu,battery,panel"}}));
        let mut frame=if request.admission.operation==20 && matches!(code,8|6) {
            // The dispatch-only trial conversion is source-reviewed, not run here.
            let mut frame=panel_wire::result(request.admission.id,code as i32);
            if c["TrialSubstitute"].is_object() {frame["Trial"]=c["TrialSubstitute"].clone();}frame
        }else{
            let outcome=match code {1=>Outcome::Applied,2=>Outcome::ReadbackConfirmed,3=>Outcome::CommandSent,
                4=>Outcome::Rejected,6=>Outcome::Unknown,9=>Outcome::ConfigurationSaved,
                10=>Outcome::ConfigurationSaveFailed,_=>panic!("unknown code")};
            let mut r=Receipt::new(outcome);r.message=c["MessageSubstitute"].as_str().map(str::to_owned);
            if c["Request"]["Desktop"]["Command"].as_str().is_some_and(|s|matches!(s,
                "read"|"power-policy"|"power-plan"|"power-recovery"|"display-auto-refresh")) {
                let mut power=source["PowerStateSubstitute"].clone();
                power["LowRefreshOnBattery"]=c["LowRefreshSubstitute"].clone();
                r.payload=Some(json!({"Desktop":{"Power":power}}));
            }
            panel_wire::project_receipt(request.admission.id,request.admission.operation,r).1
        };
        if let Some(message)=c["MessageSubstitute"].as_str() {frame["Message"]=json!(message);}
        frame["Snapshot"]=panel_wire::snapshot(&client);
        assert_eq!(frame["Outcome"],c["Expected"]["Outcome"]);
        assert_eq!(frame["Snapshot"]["Active"],c["Expected"]["Active"]);
        assert_eq!(frame["Snapshot"]["Display"]["Brightness"],c["Expected"]["Brightness"]);
        assert_eq!(frame["Snapshot"]["Display"]["Hertz"],c["Expected"]["Hertz"]);
        assert_eq!(frame["Snapshot"]["KeepAwake"],c["Expected"]["KeepAwake"]);
        cases.push(json!({"Id":c["Id"],"Request":c["Request"],"Expected":c["Expected"],"WireFrames":[frame],
            "CorePrivateEvidence":{"ServiceResultAndSessionSubstituted":true,
                "TrialDispatchExecuted":false,"FinalTrialResultWrappedOnly":request.admission.operation==20}}));
    }
    let negatives:Vec<_>=source["NegativeRequests"].as_array().unwrap().iter().map(|r|{
        assert!(panel_wire::Request::decode_base(&serde_json::to_vec(r).unwrap(),0).is_none());
        json!({"Request":r,"Decoded":false,"WireFrames":[]})}).collect();
    let output=json!({"SchemaVersion":1,"Domain":source["Domain"],"SourcePath":source_path,
        "SourceSha256":crypto::bytes(&fs::read(&source_path).unwrap()).unwrap(),"EvidenceLimits":source["EvidenceLimits"],
        "Cases":cases,"NegativeRequests":negatives,"BrightnessReportChecks":reports,"TrialEarlyChecks":trials,
        "PureChecks":{"PreparingCancelled":true,"IssuedNotCancelled":true,"Retry3Seconds":true,
            "BrightnessZeroIsKnown":true,"ScreenOffBeginDelays":[350,0,350],"PowerRequestsCreated":false},
        "PowerPolicyKeysSourceReviewed":source["PowerPolicyKeys"]});
    let path=project.join("evidence/business-contracts-20261125/display-power-v1/core-output.v1.json");
    fs::write(&path,serde_json::to_vec_pretty(&output).unwrap()).unwrap();println!("{}",path.display());
}

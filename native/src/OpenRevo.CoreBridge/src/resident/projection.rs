//! Deterministic boundary projections from observed facts; no sampling or capture.
use super::state_snapshot::*;
use serde_json::{json, Value};

fn signed(n: u64) -> i64 { i64::try_from(n).unwrap_or(0) }

pub(super) fn project_wire_snapshot(s: &PublishedCoreState, plugins: PluginProjection, update_revision: u64, update: Value) -> Value {
    let revision=s.revision.wrapping_add(plugins.revision).wrapping_add(update_revision);
    let pref=&s.preferences; let osd=&s.osd; let switches=&s.switches;
    let panel=s.display.panel.as_ref();
    let layouts=s.layouts.as_object().map(|_|s.layouts.clone()).unwrap_or_else(||json!({
        "Overview":["cpu","gpu","vram","fan","performance","battery","display"],
        "Mini":{"Top":["performance","gpu","refresh","brightness","keyboard","battery"],"Quick":["boost","camera","mic","win","awake","screen"]},"MiniIssue":null}));
    json!({"Revision":signed(revision),"Ready":s.initialized,"Active":s.active,
        "Mode":if s.active{s.mode.clone()}else{Value::Null},"CanSelectMode":s.active&&s.capabilities.performance==Some(true),
        "CanSetBatteryLimit":s.active&&s.battery_writable,"CanToggleFanBoost":s.active&&s.capabilities.fan_boost==Some(true),
        "BatteryLimit":if s.active{s.battery_limit.clone()}else{Value::Null},
        "FanBoost":if s.active{s.fan_boost}else{None},"RequestedFanBoost":if s.active{s.requested_fan_boost.clone()}else{Value::Null},
        "KeepAwake":s.keep_awake==Some(true),"WaitingForTakeover":s.waiting_for_takeover,
        "Gpu":s.gpu,
        "Switches":{"Camera":switches.camera,"Microphone":switches.microphone,"WinLock":switches.win_lock,"Wifi":switches.wifi,"Bluetooth":switches.bluetooth,
            "Touchpad":switches.touchpad,"FnLock":switches.fn_lock,"CameraAvailable":switches.camera_available==true,"MonochromeLevel":switches.monochrome_level,"MonochromeAt":switches.monochrome_at},
        "Display":{"Hertz":panel.map(|p|p.hertz),"Rates":panel.map(|p|p.rates.as_slice()).unwrap_or_default(),"Brightness":s.display.brightness,"Active":panel.is_some(),
            "Width":panel.map_or(0,|p|p.width),"Height":panel.map_or(0,|p|p.height),"Device":panel.map(|p|p.device.as_str()),"Panel":panel.map(|p|p.panel.as_str())},
        "RunningBackgroundPlugins":signed(plugins.running_background as u64),"PluginRevision":signed(plugins.revision),
        "Osd":{"Enabled":osd.enabled.as_bool().unwrap_or(true),"Appearance":{"Theme":osd.theme.as_str().unwrap_or("cinema"),
            "Scale":osd.scale.as_i64().unwrap_or(100),"Position":osd.position.as_str().unwrap_or("top-left"),"Motion":osd.motion.as_str().unwrap_or("normal")}},
        "Preferences":{"Theme":pref.theme.as_i64().unwrap_or(1),"SampleSeconds":pref.sample_seconds.as_i64().unwrap_or(2),"WakeMode":pref.wake_mode.as_str().unwrap_or("remember"),
            "MiniAutoHide":pref.mini_auto_hide.as_bool().unwrap_or(true),"BatteryOverride":pref.battery_override==true,"TrayTelemetry":pref.tray_telemetry==true,"TrayContents":pref.tray_contents},
        "Layouts":layouts,"LowRefreshOnBattery":s.display.low_refresh_on_battery,"Device":s.device,
        "SystemSummary":s.telemetry.summary,"Details":s.telemetry.details,"Theme":s.theme,"PluginCatalogRevision":signed(plugins.revision),"Update":update})
}

pub(super) fn project_diagnostic_snapshot(s: &PublishedCoreState, plugins: PluginProjection, update_revision: u64, update: Value) -> Value {
    let mut v=if !s.published {
        json!({"Revision":s.revision,"Initialized":s.initialized,"PanelPreferences":s.preferences,"LastMini":s.last_mini,
            "Layouts":s.layouts,"Osd":s.osd,"Display":{"LowRefreshOnBattery":s.display.low_refresh_on_battery}})
    } else {
        json!({"Revision":s.revision,
            "Build":{"Public":env!("OPENREVO_PUBLIC_VERSION"),"Internal":env!("OPENREVO_INTERNAL_VERSION"),"Protocol":openrevo_core::system::resident_request::PANEL_REVISION},
            "Ready":s.diagnostic.ready,"Initialized":s.initialized,"PanelPreferences":s.preferences,"LastMini":s.last_mini,
            "Layouts":s.layouts,"Active":s.active,"Mode":s.mode,"Osd":s.osd,"Display":s.display,
            "Tuning":s.diagnostic.tuning,"PhysicalMode":s.diagnostic.physical_mode,"Control":s.diagnostic.control,
            "BatteryLimit":s.battery_limit,"BatteryWritable":s.battery_writable,"Admission":s.diagnostic.admission,"Faulted":s.faulted,
            "RequestedFanBoost":s.requested_fan_boost,"KeepAwake":s.keep_awake,"WaitingForTakeover":s.waiting_for_takeover,
            "PhysicalModeAttempted":s.diagnostic.physical_mode_attempted,"Switches":s.switches.diagnostic_value(),"Gpu":s.gpu,
            "OsdNotice":s.osd_notice,"PresentationDemand":s.presentation_demand,"Accepting":s.accepting,
            "SystemSummary":s.telemetry.summary,"Details":s.telemetry.details,"TraySample":s.telemetry.tray,"Device":s.device,"Theme":s.theme})
    };
    v["RunningBackgroundPlugins"]=json!(plugins.running_background);
    v["PluginRevision"]=json!(plugins.revision);
    v["PluginCatalogRevision"]=json!(plugins.revision);
    v["Update"]=update;
    v["Revision"]=json!(s.revision.wrapping_add(plugins.revision).wrapping_add(update_revision));
    v
}

pub(super) fn project_plugin_summary(s: &SystemSummaryFact) -> Value {
    json!({"sampledAt":s.sampled_at,"cpuPercent":s.cpu_percent,"usedMemoryGiB":s.used_memory_gi_b,
        "totalMemoryGiB":s.total_memory_gi_b,"batteryPercent":s.battery_percent,"onAc":s.on_ac,"charging":s.charging})
}

pub(super) fn build_device_info(a: &Value, identity: (&str,&str,&str), declared: bool, supports_fn: bool, supports_custom_tuning: bool) -> DeviceInfoFacts {
    let (board,product,processor)=identity;
    DeviceInfoFacts { board:board.into(), product:product.into(), processor:processor.into(), declared,
        integrated_only:a["discrete_gpu"]==false, supports_custom_tuning:supports_custom_tuning||a["declared_tuning"].is_object(),
        supports_fn_lock:supports_fn, can_send_fn_lock:supports_fn&&a["fn_lock_via_ec"]!=true&&a["fn_lock_readback"]!=true,
        supports_touchpad:!declared||a["touchpad_control"]==true }
}

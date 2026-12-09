//! Actor-published facts. JSON remains only at actual storage/dynamic/diagnostic seams.
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Default)]
pub(super) struct CapabilityFacts {
    pub ready: bool,
    pub performance: Option<bool>,
    pub fan_boost: Option<bool>,
    pub battery: Option<bool>,
}
impl CapabilityFacts {
    pub fn from_admission(a: &Value) -> Self {
        Self { ready: a["ready"] == true, performance: a["capabilities"]["performance"].as_bool(),
            fan_boost: a["capabilities"]["fan_boost"].as_bool(), battery: a["capabilities"]["battery"].as_bool() }
    }
    pub fn feature(&self, feature: &str) -> Option<bool> {
        match feature { "performance" => self.performance, "fan_boost" => self.fan_boost,
            "battery" => self.battery, _ => None }
    }
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct GpuFacts {
    pub fresh: bool, pub declared: bool, pub firmware_mode: i64, pub runtime_mode: i64,
    pub restart_pending: bool, pub integrated: bool, pub hybrid: bool, pub discrete: bool,
}
impl GpuFacts {
    pub fn supports(&self, target: i32) -> bool {
        match target { 1 => self.integrated, 2 => self.hybrid, 3 => self.discrete, _ => false }
    }
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct PanelFact {
    pub width: u32, pub height: u32, pub hertz: u32, pub rates: Vec<u32>,
    pub device: String, pub panel: String,
}
impl From<&super::display::PanelState> for PanelFact {
    fn from(p: &super::display::PanelState) -> Self {
        Self { width:p.width, height:p.height, hertz:p.hertz, rates:p.rates.clone(),
            device:p.device.clone(), panel:p.panel.clone() }
    }
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct LastTrialFact {
    pub id: String, pub kept: bool, pub confirmed_hertz: Option<u32>, pub error: Option<String>,
}
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct DisplayFacts {
    pub panel: Option<PanelFact>, pub brightness: Option<u8>, pub read_attempted: bool,
    pub panel_read_error: Option<String>, pub brightness_read_error: Option<String>,
    pub trial: Option<super::display::TrialTicket>, pub last_trial: Option<LastTrialFact>,
    pub low_refresh_on_battery: bool,
}

// The mutable switch bag is also used by desktop observations. Preserve its
// absent/null/value and extra-key diagnostic shape, without a second full state tree.
#[derive(Clone, Default)]
pub(super) struct SwitchFacts {
    pub camera: Value, pub microphone: Value, pub win_lock: Value, pub wifi: Value,
    pub bluetooth: Value, pub touchpad: Value, pub fn_lock: Value,
    pub camera_available: Value, pub monochrome_level: Value, pub monochrome_at: Value,
    present: u16, extra: serde_json::Map<String, Value>, non_object: Option<Value>,
}
impl SwitchFacts {
    pub fn from_observed(v: &Value) -> Self {
        let keys=["Camera","Microphone","WinLock","Wifi","Bluetooth","Touchpad","FnLock","CameraAvailable","MonochromeLevel","MonochromeAt"];
        let mut extra=v.as_object().cloned().unwrap_or_default();
        let mut present=0;
        for (i,key) in keys.iter().enumerate() { if extra.remove(*key).is_some() { present|=1<<i; } }
        Self { camera:v["Camera"].clone(), microphone:v["Microphone"].clone(), win_lock:v["WinLock"].clone(),
            wifi:v["Wifi"].clone(), bluetooth:v["Bluetooth"].clone(), touchpad:v["Touchpad"].clone(),
            fn_lock:v["FnLock"].clone(), camera_available:v["CameraAvailable"].clone(),
            monochrome_level:v["MonochromeLevel"].clone(), monochrome_at:v["MonochromeAt"].clone(),
            present, extra, non_object:(!v.is_object()).then(||v.clone()) }
    }
    pub fn diagnostic_value(&self) -> Value {
        if let Some(v)=&self.non_object { return v.clone(); }
        let mut map=self.extra.clone();
        for (i,(key,value)) in [("Camera",self.camera.clone()),("Microphone",self.microphone.clone()),
            ("WinLock",self.win_lock.clone()),("Wifi",self.wifi.clone()),("Bluetooth",self.bluetooth.clone()),
            ("Touchpad",self.touchpad.clone()),("FnLock",self.fn_lock.clone()),("CameraAvailable",self.camera_available.clone()),
            ("MonochromeLevel",self.monochrome_level.clone()),("MonochromeAt",self.monochrome_at.clone())].into_iter().enumerate() {
            if self.present&(1<<i)!=0 { map.insert(key.into(),value); }
        }
        Value::Object(map)
    }
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct PanelPreferencesFacts {
    pub theme: Value, pub sample_seconds: Value, pub wake_mode: Value,
    pub mini_auto_hide: Value, pub battery_override: Value, pub tray_telemetry: Value, pub tray_contents: Value,
}
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct OsdPreferencesFacts {
    pub enabled: Value, pub theme: Value, pub scale: Value, pub position: Value, pub motion: Value,
}
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct DeviceInfoFacts {
    pub board: String, pub product: String, pub processor: String, pub declared: bool,
    pub integrated_only: bool, pub supports_custom_tuning: bool, pub supports_fn_lock: bool,
    pub can_send_fn_lock: bool, pub supports_touchpad: bool,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct OsdNoticeFacts { pub sequence: u64, pub feature: String, pub value: Value }

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct SystemSummaryFact {
    pub sampled_at: Option<String>, pub cpu_percent: Option<f64>, pub used_memory_gi_b: Option<f64>,
    pub total_memory_gi_b: Option<f64>, pub battery_percent: Option<u8>, pub on_ac: Option<bool>, pub charging: Option<bool>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct EcTelemetryFact {
    pub cpu_fan: Option<u64>, pub gpu_fan: Option<u64>, pub battery_limit: Option<u8>,
    pub fan_boost: Option<bool>, pub status: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct ThermalTelemetryFact { pub cpu: Option<i32>, pub gpu: Option<i32>, pub cpu_source: String }
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct GpuTargetFact { pub base_offset: Option<u8>, pub boost_on: Option<bool>, pub boost_watts: Option<u8> }
#[derive(Clone, Default)]
pub(super) enum PowerGpuTarget { #[default] Omitted, Present(Option<GpuTargetFact>) }
#[derive(Clone, Default)]
pub(super) struct OverviewPowerFact {
    pub mode: u64, pub pl1_watts: Option<u64>, pub detail: String, pub at: Option<String>, pub gpu_target: PowerGpuTarget,
}
impl Serialize for OverviewPowerFact {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map=serializer.serialize_map(None)?;
        map.serialize_entry("Mode", &self.mode)?; map.serialize_entry("Pl1Watts", &self.pl1_watts)?;
        for key in ["TgpWatts", "BaseTgpWatts", "MaximumBoostWatts"] { map.serialize_entry(key, &Option::<i32>::None)?; }
        if let PowerGpuTarget::Present(ref target)=self.gpu_target { map.serialize_entry("GpuTarget", target)?; }
        map.serialize_entry("Detail", &self.detail)?; map.serialize_entry("At", &self.at)?; map.end()
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct SamplingPlanFact {
    pub at: Option<String>, pub demand: u8, pub generation: u64, pub allow_gpu: bool,
    pub sample_gpu: bool, pub discrete: Option<bool>, pub core_cpu: Option<i32>, pub probe_caps: bool,
}
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct DetailedTelemetryFact {
    pub ec: Option<EcTelemetryFact>, pub temperature: ThermalTelemetryFact, pub overview: Option<()>,
    pub power: Option<OverviewPowerFact>, pub sampling: SamplingPlanFact,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct TraySampleFact {
    pub at: Option<String>, pub cpu: Option<i32>, pub cpu_percent: Option<f64>,
    pub gpu: Option<i32>, pub gpu_percent: Option<i32>, pub gpu_read: bool,
}
#[derive(Clone, Default)]
pub(super) struct TelemetryFacts {
    pub summary: Option<SystemSummaryFact>, pub details: Option<DetailedTelemetryFact>, pub tray: Option<TraySampleFact>,
}
#[derive(Clone, Copy, Default)]
pub(super) struct PluginProjection { pub running_background: usize, pub revision: u64 }

#[derive(Clone, Default)]
pub(super) struct DiagnosticOpaque {
    pub admission: Value, pub control: Value, pub tuning: Value, pub physical_mode: Value,
    pub ready: Value, pub physical_mode_attempted: bool,
}
#[derive(Clone, Default)]
pub(super) struct PublishedCoreState {
    pub published: bool, pub revision: u64, pub initialized: bool, pub accepting: bool, pub active: bool,
    pub faulted: bool, pub waiting_for_takeover: bool, pub presentation_demand: u8,
    pub mode: Value, pub battery_limit: Value, pub battery_writable: bool, pub fan_boost: Option<bool>,
    pub requested_fan_boost: Value, pub keep_awake: Option<bool>, pub last_mini: Option<bool>,
    pub capabilities: CapabilityFacts, pub gpu: GpuFacts, pub display: DisplayFacts, pub switches: SwitchFacts,
    pub preferences: PanelPreferencesFacts, pub osd: OsdPreferencesFacts, pub layouts: Value,
    pub device: Option<DeviceInfoFacts>, pub osd_notice: Option<OsdNoticeFacts>,
    pub telemetry: TelemetryFacts, pub theme: Value, pub diagnostic: DiagnosticOpaque,
}

#[cfg(test)]
impl PublishedCoreState {
    /// Existing offline fixtures remain Value inputs; production never decodes a
    /// published JSON tree or retains such a tree alongside these facts.
    pub fn from_fixture_value(v: Value) -> Self {
        let a=&v["Admission"]; let g=&v["Gpu"]; let d=&v["Display"]; let p=&v["PanelPreferences"]; let o=&v["Osd"];
        let mut state=Self {
            published:v.get("Build").is_some(), revision:v["Revision"].as_u64().unwrap_or(0), initialized:v["Initialized"] == true,
            accepting:v["Accepting"] == true, active:v["Active"] == true, faulted:v["Faulted"] == true,
            waiting_for_takeover:v["WaitingForTakeover"] == true, presentation_demand:v["PresentationDemand"].as_u64().unwrap_or(0) as u8,
            mode:v["Mode"].clone(), battery_limit:v["BatteryLimit"].clone(), battery_writable:v["BatteryWritable"] == true,
            fan_boost:v["Control"]["FanClamp"].as_u64().map(|n| n&64!=0), requested_fan_boost:v["RequestedFanBoost"].clone(),
            keep_awake:v["KeepAwake"].as_bool(), last_mini:v["LastMini"].as_bool(), capabilities:CapabilityFacts::from_admission(a),
            gpu:GpuFacts { fresh:g["Fresh"] == true, declared:g["Declared"] == true, firmware_mode:g["FirmwareMode"].as_i64().unwrap_or(0),
                runtime_mode:g["RuntimeMode"].as_i64().unwrap_or(0), restart_pending:g["RestartPending"] == true,
                integrated:g["Integrated"] == true, hybrid:g["Hybrid"] == true, discrete:g["Discrete"] == true },
            preferences:PanelPreferencesFacts { theme:p["Theme"].clone(), sample_seconds:p["SampleSeconds"].clone(), wake_mode:p["WakeMode"].clone(),
                mini_auto_hide:p["MiniAutoHide"].clone(), battery_override:p["BatteryOverride"].clone(), tray_telemetry:p["TrayTelemetry"].clone(), tray_contents:p["TrayContents"].clone() },
            osd:OsdPreferencesFacts { enabled:o["Enabled"].clone(), theme:o["Theme"].clone(), scale:o["Scale"].clone(), position:o["Position"].clone(), motion:o["Motion"].clone() },
            layouts:v["Layouts"].clone(), switches:SwitchFacts::from_observed(&v["Switches"]), theme:v["Theme"].clone(),
            diagnostic:DiagnosticOpaque { ready:v["Ready"].clone(), admission:a.clone(), control:v["Control"].clone(), tuning:v["Tuning"].clone(),
                physical_mode:v["PhysicalMode"].clone(), physical_mode_attempted:v["PhysicalModeAttempted"] == true },
            ..Self::default()
        };
        if let Some(panel)=d["Panel"].as_object() {
            let field=|key:&str| panel.get(key).unwrap_or(&Value::Null);
            state.display.panel=Some(PanelFact { width:field("Width").as_u64().unwrap_or(0) as u32, height:field("Height").as_u64().unwrap_or(0) as u32,
                hertz:field("Hertz").as_u64().unwrap_or(0) as u32, rates:field("Rates").as_array().map(|xs|xs.iter().filter_map(Value::as_u64).map(|n|n as u32).collect()).unwrap_or_default(),
                device:field("Device").as_str().unwrap_or_default().into(), panel:field("Panel").as_str().unwrap_or_default().into() });
        }
        state.display.brightness=d["Brightness"].as_u64().map(|n|n as u8);
        state.display.low_refresh_on_battery=d["LowRefreshOnBattery"] == true;
        state.display.read_attempted=d["ReadAttempted"] == true;
        state.display.panel_read_error=d["PanelReadError"].as_str().map(str::to_owned);
        state.display.brightness_read_error=d["BrightnessReadError"].as_str().map(str::to_owned);
        if let Some(id)=d["Trial"]["Id"].as_str() {
            state.display.trial=Some(super::display::TrialTicket { id:id.into(), target:d["Trial"]["Target"].as_u64().unwrap_or(0) as u32,
                deadline_unix_ms:d["Trial"]["DeadlineUnixMs"].as_u64().map(u128::from).unwrap_or(u128::MAX) });
        }
        if let Some(id)=d["LastTrial"]["Id"].as_str() {
            state.display.last_trial=Some(LastTrialFact { id:id.into(), kept:d["LastTrial"]["Kept"] == true,
                confirmed_hertz:d["LastTrial"]["ConfirmedHertz"].as_u64().map(|n|n as u32), error:d["LastTrial"]["Error"].as_str().map(str::to_owned) });
        }
        if let Some(sequence)=v["OsdNotice"]["Sequence"].as_u64() {
            state.osd_notice=Some(OsdNoticeFacts { sequence, feature:v["OsdNotice"]["Feature"].as_str().unwrap_or_default().into(), value:v["OsdNotice"]["Value"].clone() });
        }
        state.telemetry.summary=serde_json::from_value(v["SystemSummary"].clone()).ok();
        state.telemetry.tray=serde_json::from_value(v["TraySample"].clone()).ok();
        let details=&v["Details"];
        if details.is_object() {
            let power=&details["Power"];
            let observed_power=power.is_object().then(||OverviewPowerFact { mode:power["Mode"].as_u64().unwrap_or(0), pl1_watts:power["Pl1Watts"].as_u64(),
                detail:power["Detail"].as_str().unwrap_or_default().into(), at:power["At"].as_str().map(str::to_owned),
                gpu_target:match power.get("GpuTarget") { None=>PowerGpuTarget::Omitted, Some(t)=>PowerGpuTarget::Present(serde_json::from_value(t.clone()).ok()) } });
            state.telemetry.details=Some(DetailedTelemetryFact { ec:serde_json::from_value(details["Ec"].clone()).ok(),
                temperature:serde_json::from_value(details["Temperature"].clone()).unwrap_or_default(), overview:None, power:observed_power,
                sampling:serde_json::from_value(details["Sampling"].clone()).unwrap_or_default() });
        }
        // Device and telemetry fixture shapes are decoded by field, without a
        // second production parser or a retained fixture-only bypass cache.
        if let Some(info)=v["Device"].as_object() {
            let text=|key:&str| info.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
            let on=|key:&str| info.get(key).is_some_and(|v|v == true);
            state.device=Some(DeviceInfoFacts { board:text("Board"), product:text("Product"), processor:text("Processor"), declared:on("Declared"),
                integrated_only:on("IntegratedOnly"), supports_custom_tuning:on("SupportsCustomTuning"), supports_fn_lock:on("SupportsFnLock"),
                can_send_fn_lock:on("CanSendFnLock"), supports_touchpad:on("SupportsTouchpad") });
        }
        state
    }
}

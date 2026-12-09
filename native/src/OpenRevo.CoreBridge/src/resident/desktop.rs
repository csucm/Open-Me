//! Desktop operations are submitted only to the existing hardware actor.
use super::{read, ControlState, DeviceExecution, HardwareSession, Outcome, PersistenceFact, Receipt, SettlementFacts};
use crate::resident::{
    desktop_power,
    platform::{validate_directory, OperationLock},
};
use openrevo_core::driver::wmi_ec as ec;
use openrevo_core::system::{display_tuning, native_services};
use serde_json::{json, Value};
use crate::transport_contract::{self as contract, PanelDesktopRequest};
impl PanelDesktopRequest {
    pub(in crate::resident) fn command_name(&self) -> &'static str {
        use PanelDesktopRequest::*;
        match self {
            PanelReadDesktop(_) => "read",
            PanelSetKeyboardRgb(_) => "keyboard-rgb",
            PanelSetMonochrome(_) => "keyboard-white",
            PanelUndoKeyboardRgb(_) => "keyboard-undo",
            PanelSetLightingZone(_) => "zone",
            PanelSetColor(_) => "color",
            PanelApplyIcc(_) => "icc-select",
            PanelImportIcc(_) => "icc-import",
            PanelSetPowerPolicy(_) => "power-policy",
            PanelSelectPowerPlan(_) => "power-plan",
            PanelRecoverPowerPlans(_) => "power-recovery",
            PanelSetLowRefresh(_) => "display-auto-refresh",
            PanelScreenOff(_) => "display-off",
        }
    }
    pub(in crate::resident) fn desktop_diagnostic(&self) -> (Value, bool) {
        use PanelDesktopRequest::*;
        let (level, rgb, zone, key) = match self {
            PanelSetKeyboardRgb(v) => (Some(v.level), Some(v.rgb), None, None),
            PanelSetMonochrome(v) => (Some(v.level), None, None, None),
            PanelSetLightingZone(v) => (Some(v.level), Some(v.rgb), Some(v.zone.as_str()), None),
            PanelSetPowerPolicy(v) => (None, None, None, Some(v.key.as_str())),
            _ => (None, None, None, None),
        };
        (json!({"command":self.command_name(),"level":level,"rgb":rgb,"zone":zone,"key":key}),
            matches!(self, PanelReadDesktop(_)))
    }
}
#[derive(Default)]
pub struct DesktopState {
    lighting: Option<([u8; 5], [u8; 5])>,
    monochrome_observation: Option<MonochromeObservation>,
}

// A real read returning None differs from no read. Keep the completion time
// with that observation until the actor publishes Switches; never date a replay.
struct MonochromeObservation {
    level: Option<u8>,
    at: Option<String>,
}
fn observe_monochrome() -> MonochromeObservation {
    let level = crate::native_overview::read_monochrome();
    let at = u64::try_from(crate::resident::platform::unix_ms()).ok()
        .and_then(crate::resident::panel_wire::utc_iso);
    MonochromeObservation { level, at }
}
impl DesktopState {
    pub(in crate::resident) fn clear_monochrome_observation(&mut self) {
        self.monochrome_observation = None;
    }
    pub(in crate::resident) fn apply_monochrome_observation(&mut self, switches: &mut Value, invalidate: bool) {
        if let Some(observed) = self.monochrome_observation.take() {
            switches["MonochromeLevel"] = json!(observed.level);
            switches["MonochromeAt"] = json!(observed.at);
        } else if invalidate {
            switches["MonochromeLevel"] = Value::Null;
        }
    }
    pub(in crate::resident) fn read_monochrome_switch(&mut self, switches: &mut Value) {
        // HAL already validates its read manifest. Write admission must not
        // suppress a read-only model or an observation outside takeover.
        self.monochrome_observation = Some(observe_monochrome());
        self.apply_monochrome_observation(switches, false);
    }
}
fn monochrome_target(active: bool, classic: bool, level: u64, levels: &[u8]) -> Result<u8, String> {
    u8::try_from(level).ok().filter(|level| active && !classic && levels.contains(level))
        .ok_or_else(|| "设备未提供此白色背光档位".into())
}
fn monochrome_keyboard_value(active: bool, levels: &[u8], actual: Option<u8>) -> Value {
    let levels = if active { levels } else { &[] };
    json!({"Kind":"White","Name":"白色背光","CanSetRgb":false,"CanUndoRgb":false,
        "CommandOnly":true,"ConfirmedRgb":null,"MonochromeLevels":levels,
        "MonochromeReadback":actual.filter(|level| levels.contains(level))})
}
fn monochrome_write_outcome(requested: u8, actual: Option<u8>) -> Outcome {
    if actual == Some(requested) { Outcome::ReadbackConfirmed } else { Outcome::CommandSent }
}

#[cfg(test)]
#[path = "monochrome_contract_checks.rs"]
mod monochrome_contract_checks;
pub fn query(kind: u32) -> Result<Value, String> {
    let mut bytes = vec![0u8; 65536];
    let mut count = unsafe { crate::or_native_query(kind, 0, bytes.as_mut_ptr(), bytes.len()) };
    if count as usize > bytes.len() && count > 0 {
        if count > 8 * 1024 * 1024 {
            return Err("Core状态超过边界".into());
        }
        bytes.resize(count as usize, 0);
        count = unsafe { crate::or_native_query(kind, 0, bytes.as_mut_ptr(), bytes.len()) };
    }
    if count <= 1 || count as usize > bytes.len() {
        return Err(format!("Core状态读取失败 ({kind}/{count})"));
    }
    serde_json::from_slice(&bytes[..count as usize - 1]).map_err(|e| e.to_string())
}
fn current_lighting() -> Result<[u8; 5], String> {
    ec::wmi_batch_read_ec_checked(&[1897, 1898, 1899, 1932, 1895])
        .map_err(|address| format!("灯光读取未确认 ({address:#06x})"))?
        .try_into()
        .map_err(|_| "灯光读取不完整".into())
}
fn lighting_rgb(bytes: &[u8; 5]) -> u32 {
    let channel = |value: u8| ((f64::from(value) * 255.0 / 50.0).round_ties_even() as u32).min(255);
    (channel(bytes[0]) << 16) | (channel(bytes[1]) << 8) | channel(bytes[2])
}
fn confirmed_keyboard_rgb(bytes: &[u8; 5]) -> Value {
    let level = if bytes[3] & 2 != 0 {
        0
    } else {
        (bytes[3] >> 5).min(4)
    };
    json!({"Rgb":lighting_rgb(bytes),"Level":level,"Rainbow":bytes[4]&128!=0})
}
fn same(a: &[u8; 5], b: &[u8; 5]) -> bool {
    a[..3] == b[..3] && a[3] & !16 == b[3] & !16 && a[4] & !32 == b[4] & !32
}
fn declared_rgb_command(request: &contract::PanelSetKeyboardRgb) -> Result<u32, String> {
    let level = request.level;
    if level > 1 { return Err("当前背光通道仅支持开关".into()); }
    let effect = if level == 0 { 0 } else if request.rainbow { 2 } else { 1 };
    Ok((effect << 24) | request.rgb)
}
fn zone_speed(cap: &Value, request: &contract::PanelSetLightingZone) -> Result<Value, String> {
    if cap["CanSet"] != true || !cap["Effects"].as_array().is_some_and(|a| a.contains(&json!(request.effect))) {
        return Err("设备未提供此灯区或灯效".into());
    }
    Ok(if cap["HasSpeed"] == true { json!(request.speed) } else { cap["SavedCommand"]["Speed"].clone() })
}

#[cfg(test)]
#[path = "rgb_zone_contract_checks.rs"]
mod rgb_zone_contract_checks;
#[cfg(test)]
#[path = "color_icc_contract_checks.rs"]
mod color_icc_contract_checks;
fn classic_rgb_target(before: [u8; 5], rgb: u32, level: u8, rainbow: bool) -> [u8; 5] {
    let scale = |c: u32| {
        if c == 0 {
            0
        } else {
            ((c * 50 / 255).clamp(1, 50)) as u8
        }
    };
    let (mut r, mut g, mut b) = (
        scale((rgb >> 16) & 255),
        scale((rgb >> 8) & 255),
        scale(rgb & 255),
    );
    if rgb == lighting_rgb(&before)
        && before[..3].iter().all(|byte| *byte <= 50)
    {
        // A level-only change must preserve the confirmed EC RGB bytes.
        (r, g, b) = (before[0], before[1], before[2]);
    } else if rgb == 0xffffff {
        (r, g, b) = (50, 40, 40);
    }
    if rainbow || level == 0 {
        (r, g, b) = (0, 0, 0);
    }
    let backlight = (before[3] & 13)
        | match level {
            0 => 18,
            1 => 48,
            2 => 80,
            3 => 112,
            _ => 144,
        };
    let trigger =
        (before[4] & !128) | 32 | if rainbow && level > 0 { 128 } else { 0 };
    [r, g, b, backlight, trigger]
}

fn zones_snapshot_from_state(active: bool, state: &Value) -> Vec<Value> {
    let saved = &state["saved"];
    let mut zones = Vec::new();
    for (zone, prefix, speed) in [
        ("front", "lb", state["ec_front"] != true),
        ("hinge", "hinge", true),
        ("logo", "logo", false),
    ] {
        let key = |suffix: &str| saved[format!("{prefix}_{suffix}")].clone();
        let color = key("color")
            .as_str()
            .and_then(|s| u32::from_str_radix(s.trim_start_matches('#'), 16).ok())
            .unwrap_or(0);
        let effects = if zone == "logo" && state["ec_logo"] == true {
            vec![1, 2, 20]
        } else {
            vec![1, 2, 20, 3, 4, 6, 9, 10]
        };
        zones.push(json!({"SavedCommand":{"Zone":zone,"Enabled":key("enabled"),"Effect":key("effect"),"Level":key("brightness"),"Speed":key("speed").as_i64().unwrap_or(2),"Rgb":color},"CanSet":active&&state[zone]==true,"HasSpeed":speed,"Effects":effects}));
    }
    zones
}

fn values(p: &display_tuning::DisplayColorPreset) -> Value {
    json!({"Temperature":p.color_temp_k,"Saturation":p.saturation,"Contrast":p.contrast,"Gamma":p.gamma,"Red":p.gain_r,"Green":p.gain_g,"Blue":p.gain_b})
}
fn preset(
    p: &display_tuning::DisplayColorPreset,
    factory: &[display_tuning::DisplayColorPreset],
) -> Value {
    json!({"Id":p.id,"Name":p.name.chars().take(160).collect::<String>(),"Values":values(p),"FactoryAvailable":factory.iter().any(|f|f.id==p.id)})
}
fn icc_snapshot(icc: &Value) -> Option<Value> {
    let device = icc["current_device_name"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 128);
    let profiles=icc["profiles"].as_array().map(|a|a.iter().filter_map(|p|p["id"].as_str().filter(|s|!s.is_empty()&&s.len()<=512).map(|id|json!({"Id":id,"Name":p["name"].as_str().unwrap_or("").chars().take(160).collect::<String>()}))).collect::<Vec<_>>()).unwrap_or_default();
    device.map(|d|json!({"Device":d,"ActiveProfile":icc["active_profile_id"],"Enabled":icc["enabled"],"HdrActive":icc["hdr_active"],"Profiles":profiles}))
}
fn sha(bytes: &[u8]) -> Result<String, String> {
    crate::resident::crypto::bytes(bytes)
}
impl HardwareSession {
    fn monochrome_snapshot(&self, actual: Option<u8>) -> Value {
        monochrome_keyboard_value(self.active(), crate::native_admission::monochrome_levels(), actual)
    }
    fn keyboard_snapshot(&self, state: &mut DesktopState) -> Result<Value, String> {
        // A selected declarative keyboard contract needs no unrelated HID discovery.
        if !self.classic() && self.admission["monochrome_control"] == true {
            let observed = observe_monochrome();
            let keyboard = self.monochrome_snapshot(observed.level);
            state.monochrome_observation = Some(observed);
            return Ok(keyboard);
        }
        if !self.classic() && self.admission["declared_rgb"] == true {
            return Ok(json!({"Kind":"SingleZone","Name":"单区 RGB","CanSetRgb":self.active(),
                "CanUndoRgb":false,"CommandOnly":true,"ConfirmedRgb":null,
                "MonochromeLevels":[],"MonochromeReadback":null}));
        }
        let capability = query(5)?;
        let board = crate::resident::platform::bios_string("BaseBoardProduct").unwrap_or_default();
        let models = query(6).unwrap_or(Value::Null);
        let hint = models
            .as_array()
            .and_then(|a| {
                a.iter().find(|v| {
                    v["model_id"]
                        .as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case(&board))
                })
            })
            .and_then(|v| v["keyboard_type"].as_str());
        let single = self.classic() && self.state.as_ref().map_or_else(
            || self.supports("rgb"),
            |s| crate::native_admission::classic_single_zone_supported(Some(s.support2)),
        );
        let (kind, label) = if capability["per_key"] == true {
            ("PerKey", "逐键 RGB")
        } else if capability["four_zone"] == true {
            ("4Zone", "四区 RGB")
        } else if single {
            ("SingleZone", "单区 RGB")
        } else {
            match hint {
                Some("White" | "MonochromeWhite") => ("White", "白色背光"),
                Some("None") => ("None", "无键盘背光"),
                _ => ("Unknown", "背光类型未识别"),
            }
        };
        let confirmed = if kind == "SingleZone" && single {
            current_lighting().ok().map(|v| confirmed_keyboard_rgb(&v))
        } else {
            None
        };
        let classic_writable = single && confirmed.is_some()
            && read(ec::ADDR_FAN_ISOLATED).is_ok_and(|value| value & 7 == 0);
        Ok(
            json!({"Kind":kind,"Name":label,"CanSetRgb":self.active()&&kind=="SingleZone"&&classic_writable,"CanUndoRgb":self.active()&&state.lighting.is_some(),"CommandOnly":false,"ConfirmedRgb":confirmed,"MonochromeLevels":[],"MonochromeReadback":null}),
        )
    }
    fn zones_snapshot(&self) -> Result<Vec<Value>, String> {
        let state = native_services::lighting_state();
        Ok(zones_snapshot_from_state(self.active(), &state))
    }
    pub fn desktop_snapshot(
        &self,
        state: &mut DesktopState,
        group: i32,
        settings: &crate::resident::policy::DesktopPreferences,
        low: bool,
    ) -> Value {
        match group {
            1 => {
                json!({"Lighting":{"Keyboard":self.keyboard_snapshot(state).ok(),"Zones":self.zones_snapshot().unwrap_or_default()}})
            }
            2 => {
                let tuning = display_tuning::get_current_tuning_state();
                let mut choices: Vec<_> = tuning
                    .presets
                    .iter()
                    .filter(|p| !p.id.is_empty() && p.id.len() <= 100)
                    .map(|p| preset(p, &tuning.factory_presets))
                    .collect();
                if !choices.iter().any(|p| p["Id"] == tuning.active_preset.id) {
                    choices.push(preset(&tuning.active_preset, &tuning.factory_presets));
                }
                let icc = native_services::calibration_state();
                json!({"Color":{"RuntimeEnabled":display_tuning::native_active(),"SavedEnabled":tuning.enabled,"GammaApplied":display_tuning::native_gamma_applied(),"ActivePreset":preset(&tuning.active_preset,&tuning.factory_presets),"Presets":choices,"Icc":icc_snapshot(&icc)}})
            }
            3 => {
                let windows = desktop_power::policies().unwrap_or_default();
                let power = native_services::power_state();
                let usb = power["trigger"]
                    .as_u64()
                    .map(|v| v & u64::from(ec::TRIGGER_USB_CHARGE) != 0);
                let recovery = power["recovery"]
                    .as_u64()
                    .map(|v| v & u64::from(ec::AC_RECOVERY_BITMASK) != 0);
                let supported = windows.iter().any(|p| p["Supported"] == true);
                let master = supported.then(|| {
                    windows
                        .iter()
                        .filter(|p| p["Supported"] == true)
                        .all(|p| p["Enabled"] == true)
                });
                let mut policies = vec![
                    json!({"Key":"office","Supported":self.active(),"Enabled":settings.sleep_office}),
                    json!({"Key":"link","Supported":true,"Enabled":settings.performance_link}),
                    json!({"Key":"master","Supported":supported,"Enabled":master}),
                    json!({"Key":"usb","Supported":self.active()&&usb.is_some(),"Enabled":usb}),
                    json!({"Key":"recovery","Supported":self.active()&&recovery.is_some(),"Enabled":recovery}),
                ];
                policies.extend(windows);
                json!({"Power":{"Plans":desktop_power::plans().unwrap_or_default(),"ActivePlan":desktop_power::active().ok(),"Policies":policies,"LowRefreshOnBattery":low}})
            }
            _ => Value::Null,
        }
    }
    pub fn set_keyboard_white(&mut self, state: &mut DesktopState, level: u64) -> Receipt {
        self.keyboard_white(state, Some(level))
    }
    fn keyboard_white(&mut self, state: &mut DesktopState, requested: Option<u64>) -> Receipt {
        let mut attempted = false;
        let mut device = DeviceExecution::Rejected;
        let mut keyboard_reply = None;
        let result = (|| -> Result<Outcome, String> {
            let _lock = OperationLock::enter()?;
            self.guard()?;
            self.audit("desktop-service-intent", json!({"command":"keyboard-white"}))?;
            let level = monochrome_target(self.active(), self.classic(),
                requested.ok_or("缺少背光档位")?, crate::native_admission::monochrome_levels())?;
            self.audit("keyboard-white-intent", json!({"level":level,"channel":self.admission["channel"],"manifest":self.admission["manifest"]}))?;
            let write_started = std::time::Instant::now();
            attempted = true;
            device = DeviceExecution::Unknown;
            crate::native_admission::set_monochrome(level)?;
            let write_ms = write_started.elapsed().as_millis();
            let read_started = std::time::Instant::now();
            let observed = observe_monochrome();
            let actual = observed.level;
            keyboard_reply = Some(self.monochrome_snapshot(actual));
            state.monochrome_observation = Some(observed);
            device = if actual == Some(level) { DeviceExecution::ReadbackConfirmed }
                else { DeviceExecution::CommandSent { readback_observed: actual } };
            let _ = self.audit("keyboard-white-readback", json!({"requested":level,"actual":actual,"confirmed":actual==Some(level),
                "writeMs":write_ms,"readMs":read_started.elapsed().as_millis(),"readbackAvailable":actual.is_some()}));
            Ok(monochrome_write_outcome(level, actual))
        })();
        let mut receipt = self.finish(result, attempted)
            .with_facts(SettlementFacts::completed(device, PersistenceFact::NotApplicable));
        let keyboard = keyboard_reply.or_else(|| self.keyboard_snapshot(state).ok());
        receipt.payload = Some(json!({"Desktop":{"Lighting":{"Keyboard":keyboard,"Zones":[]}}}));
        receipt
    }
    fn confirm_classic_lighting(
        &self,
        request_id: u64,
        command: &str,
        before: [u8; 5],
        target: [u8; 5],
        actual: [u8; 5],
    ) -> Result<(), String> {
        if same(&actual, &target) {
            return Ok(());
        }
        let _ = self.audit(
            "keyboard-lighting-final-readback-failed",
            json!({"request":request_id,"command":command,"before":before,"target":target,"actual":actual}),
        );
        Err("灯光最终回读不一致".into())
    }

    pub fn execute_desktop(
        &mut self,
        state: &mut DesktopState,
        request_id: u64,
        request: &PanelDesktopRequest,
        upload: Option<&[u8]>,
        root: &std::path::Path,
    ) -> Receipt {
        if let PanelDesktopRequest::PanelSetMonochrome(value) = request {
            return self.keyboard_white(state, Some(value.level as u64));
        }
        let mut attempted = false;
        let mut result_message = None;
        let mut keyboard_reply = None;
        let result = (|| -> Result<Outcome, String> {
            let _lock = OperationLock::enter()?;
            let command = request.command_name();
            if matches!(request, PanelDesktopRequest::PanelReadDesktop(_)) {
                return Ok(Outcome::Applied);
            }
            self.guard()?;
            self.audit("desktop-service-intent", json!({"command":command}))?;
            use PanelDesktopRequest::*;
            match request {
                PanelSetKeyboardRgb(_) | PanelUndoKeyboardRgb(_) => {
                    let mut keyboard = self.keyboard_snapshot(state)?;
                    let edit = if let PanelSetKeyboardRgb(value) = request { Some(value) } else { None };
                    let undo = edit.is_none();
                    if !undo && keyboard["CanSetRgb"] != true
                        || undo && (!self.active() || state.lighting.is_none())
                    {
                        return Err("背光通道不可用或没有可撤销操作".into());
                    }
                    if keyboard["CommandOnly"] == true {
                        if undo {
                            return Err("声明式背光不提供撤销".into());
                        }
                        let packed = declared_rgb_command(edit.ok_or("声明式背光不提供撤销")?)?;
                        attempted = true;
                        let code = crate::native_admission::or_native_declared_control(
                            5,
                            packed,
                        );
                        if code != 0 {
                            return Err(format!("背光命令发送失败 ({code})"));
                        }
                        keyboard_reply = Some(keyboard);
                        return Ok(Outcome::CommandSent);
                    }
                    if !self.active() {
                        return Err("请先启用硬件接管".into());
                    }
                    let control = ControlState::read()?;
                    self.check_root(&control)?;
                    if !crate::native_admission::classic_single_zone_supported(Some(control.support2)) {
                        return Err("本机未匹配单区RGB协议".into());
                    }
                    if read(1989)? & 7 != 0 {
                        return Err("风扇隔离控制与单区灯光通道冲突".into());
                    }
                    let before = current_lighting()?;
                    let after = if undo {
                        let (previous, expected) = state.lighting.ok_or("无可撤销更改")?;
                        if !same(&before, &expected) {
                            return Err("灯光状态已被外部更改，未执行撤销".into());
                        }
                        previous
                    } else {
                        let value = edit.ok_or("颜色缺失")?;
                        classic_rgb_target(before, value.rgb, value.level as u8, value.rainbow)
                    };
                    if !undo && same(&before, &after) {
                        keyboard["ConfirmedRgb"] = confirmed_keyboard_rgb(&before);
                        keyboard_reply = Some(keyboard);
                        return Ok(Outcome::ReadbackConfirmed);
                    }
                    self.audit(
                        "keyboard-lighting-intent",
                        json!({"before":before,"after":after}),
                    )?;
                    self.guard()?;
                    attempted = true;
                    crate::native_admission::apply_classic_transaction(
                        json!({"kind":"lighting","project":control.project,"old_red":before[0],"old_green":before[1],"old_blue":before[2],"old_backlight":before[3],"old_trigger":before[4],"red":after[0],"green":after[1],"blue":after[2],"backlight":after[3],"trigger":after[4]}),
                    )?;
                    let confirmed = current_lighting()?;
                    self.confirm_classic_lighting(request_id, command, before, after, confirmed)?;
                    state.lighting = if undo {
                        None
                    } else {
                        Some((before, confirmed))
                    };
                    keyboard["ConfirmedRgb"] = confirmed_keyboard_rgb(&confirmed);
                    keyboard["CanUndoRgb"] = json!(state.lighting.is_some() && self.active());
                    keyboard_reply = Some(keyboard);
                }
                PanelSetLightingZone(value) => {
                    let zone = value.zone.as_str();
                    let zones = self.zones_snapshot()?;
                    let cap = zones
                        .iter()
                        .find(|z| z["SavedCommand"]["Zone"] == zone)
                        .ok_or("不支持此灯区")?;
                    let speed = zone_speed(cap, value)?;
                    let rgb = value.rgb;
                    attempted = true;
                    native_services::execute(
                        6,
                        json!({"zone":zone,"enabled":value.enabled,"effect":value.effect,"brightness":value.level,"speed":speed,"color":format!("#{rgb:06X}")}),
                    )?;
                    return Ok(Outcome::CommandSent);
                }
                PanelSetColor(value) => {
                    let state = display_tuning::get_current_tuning_state();
                    let id = value.preset_id.as_str();
                    let presets = if value.factory {
                        &state.factory_presets
                    } else {
                        &state.presets
                    };
                    let mut selected = presets
                        .iter()
                        .find(|p| p.id == id)
                        .cloned()
                        .or_else(|| {
                            (!value.factory && state.active_preset.id == id)
                                .then_some(state.active_preset)
                        })
                        .ok_or("色彩预设已变更，请刷新")?;
                    if let Some(edit) = &value.values {
                        if let Some(v) = edit.temperature {
                            selected.color_temp_k = v as u32;
                        }
                        for (value, target) in [
                            (edit.saturation, &mut selected.saturation),
                            (edit.contrast, &mut selected.contrast),
                            (edit.gamma, &mut selected.gamma),
                            (edit.red, &mut selected.gain_r),
                            (edit.green, &mut selected.gain_g),
                            (edit.blue, &mut selected.gain_b),
                        ] {
                            if let Some(v) = value { *target = v as f32; }
                        }
                    }
                    native_services::validate_color(&selected)?;
                    attempted = true;
                    native_services::execute(
                        7,
                        json!({"enabled":value.enabled,"preset":selected}),
                    )?;
                    return Ok(if value.enabled {
                        Outcome::ReadbackConfirmed
                    } else {
                        Outcome::ConfigurationSaved
                    });
                }
                PanelApplyIcc(request) => {
                    let panel = crate::resident::display::PanelState::read()?;
                    let value = serde_json::to_value(panel).map_err(|e| e.to_string())?;
                    if value["Device"] != request.device.as_str() {
                        return Err("物理内屏未激活或显示拓扑已改变".into());
                    }
                    attempted = true;
                    native_services::execute(
                        4,
                        json!({"device":request.device,"profile":request.profile}),
                    )?;
                }
                PanelImportIcc(value) => {
                    let bytes = upload.ok_or("ICC上传不完整")?;
                    if usize::try_from(value.bytes).ok() != Some(bytes.len()) {
                        return Err("ICC上传长度不匹配".into());
                    }
                    let file = value.file_name.as_str();
                    native_services::validate_icc(file, bytes)?;
                    let stem = std::path::Path::new(file)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect::<String>();
                    let stem = stem.trim_matches('_').chars().take(40).collect::<String>();
                    let suffix = if file.to_ascii_lowercase().ends_with(".icm") {
                        "icm"
                    } else {
                        "icc"
                    };
                    let name = format!("openrevo_{stem}_{}.{}", &sha(bytes)?[..12], suffix);
                    native_services::execute(5, json!({"name":name,"bytes":bytes}))?;
                    return Ok(Outcome::ConfigurationSaved);
                }
                PanelSetPowerPolicy(value) => {
                    let key = value.key.as_str();
                    let on = value.enabled;
                    if matches!(key, "usb" | "recovery") {
                        if !self.active() {
                            return Err("请先连接设备".into());
                        }
                        let root = ControlState::read()?;
                        self.check_root(&root)?;
                        let (address, mask) = if key == "usb" {
                            (ec::ADDR_TRIGGER_BYTE, ec::TRIGGER_USB_CHARGE)
                        } else {
                            (ec::ADDR_AC_RECOVERY, ec::AC_RECOVERY_BITMASK)
                        };
                        let before = read(address)?;
                        let target = if on { before | mask } else { before & !mask };
                        self.guard()?;
                        attempted = true;
                        native_services::execute(
                            2,
                            json!({"key":key,"expected":before,"enabled":on}),
                        )?;
                        if read(address)? != target || ControlState::read()? != root {
                            return Err("供电状态或无关硬件位回读不一致".into());
                        }
                    } else {
                        attempted = true;
                        desktop_power::set_policy(key, on)?;
                    }
                }
                PanelSelectPowerPlan(value) => {
                    attempted = true;
                    desktop_power::select(
                        &String::from(value.scheme.clone()),
                        &String::from(value.expected.clone()),
                    )?;
                }
                PanelRecoverPowerPlans(value) => {
                    if !value.confirmed {
                        return Err("恢复电源方案需要明确确认".into());
                    }
                    validate_directory(root)?;
                    attempted = true;
                    let message = desktop_power::recover(root)?;
                    result_message = Some(message);
                    return Ok(Outcome::Applied);
                }
                _ => return Err("未知桌面操作".into()),
            }
            self.audit("desktop-service-confirmed", json!({"command":command}))?;
            Ok(Outcome::ReadbackConfirmed)
        })();
        let hardware_transaction = matches!(request,
            PanelDesktopRequest::PanelSetKeyboardRgb(_) | PanelDesktopRequest::PanelUndoKeyboardRgb(_)
            | PanelDesktopRequest::PanelSetMonochrome(_) | PanelDesktopRequest::PanelSetLightingZone(_))
            || matches!(request, PanelDesktopRequest::PanelSetPowerPolicy(value)
                if matches!(value.key.as_str(), "usb" | "recovery"));
        let mut receipt = if attempted && !hardware_transaction {
            match result {
                Ok(outcome) => Receipt::new(outcome),
                Err(error) => Receipt::error(Outcome::Unknown, error),
            }
        } else {
            self.finish(result, attempted)
        };
        if receipt.message.is_none() {
            receipt.message = result_message;
        }
        if matches!(request, PanelDesktopRequest::PanelSetKeyboardRgb(_)
            | PanelDesktopRequest::PanelUndoKeyboardRgb(_) | PanelDesktopRequest::PanelSetMonochrome(_)) {
            let keyboard = keyboard_reply.or_else(|| self.keyboard_snapshot(state).ok());
            receipt.payload =
                Some(json!({"Desktop":{"Lighting":{"Keyboard":keyboard,"Zones":[]}}}));
        }
        receipt
    }
}

// Generated transport declarations; DO NOT EDIT.
// Structurally closed wire roots; product pairing is verified separately.
// Schema SHA256: 00b2b67206c8a68e29617abc2aa836e62ecf9f8b5d46beb8055bf90899123d93
// Generator SHA256: b0db3070e9d238bb484a9c937050b6eb4ffbab3d7f707209fa5a63dcecf37d2f
use serde::{Deserialize, Deserializer, Serialize};

fn required_option<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    Option::<T>::deserialize(d)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TransportGuid(String);
impl Default for TransportGuid {
    fn default() -> Self { Self("00000000-0000-0000-0000-000000000000".into()) }
}
impl TryFrom<String> for TransportGuid {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.len() != 36 || !value.bytes().enumerate().all(|(index, byte)| {
            if [8, 13, 18, 23].contains(&index) { byte == b'-' } else { byte.is_ascii_hexdigit() }
        }) { return Err("Invalid GUID"); }
        Ok(Self(value.to_ascii_lowercase()))
    }
}
impl From<TransportGuid> for String {
    fn from(value: TransportGuid) -> Self { value.0 }
}
impl TransportGuid {
    pub fn empty(&self) -> bool { self == &Self::default() }
}

pub const REVISION: i32 = 15;
pub const FRONTEND_CONTRACT: i32 = 2;
pub const MAXIMUM_ICC_BYTES: i32 = 4194304;
pub const MAXIMUM_TUNING_PRESET_BYTES: i32 = 1048576;
pub const PIPE_PREFIX: &str = "OpenRevo.Resident.Panel.";
pub const TRAY_DEFAULT: &str = "performance,gpu,battery,panel";
pub const TRAY_IDS: &[&str] = &["performance", "gpu", "battery", "panel", "boost", "awake"];
pub const VISUAL_CONTRACT: i32 = 1;
pub const TRANSPORT_PROFILE: &str = "V15VisualBoundary1";
pub const TRANSPORT_SCHEMA_DIGEST: &str = "00b2b67206c8a68e29617abc2aa836e62ecf9f8b5d46beb8055bf90899123d93";
pub const TRANSPORT_GENERATOR_DIGEST: &str = "b0db3070e9d238bb484a9c937050b6eb4ffbab3d7f707209fa5a63dcecf37d2f";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelWakeTarget(pub i32);
impl PanelWakeTarget {
    pub fn is_defined(self) -> bool { matches!(self.0, 0 | 1 | 2 | 3 | 4) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelFrontendRole(pub i32);
impl PanelFrontendRole {
    pub fn is_defined(self) -> bool { matches!(self.0, 1 | 2) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelFrontendPhase(pub i32);
impl PanelFrontendPhase {
    pub fn is_defined(self) -> bool { matches!(self.0, 1 | 2 | 3 | 4 | 5) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelFrontendAction(pub i32);
impl PanelFrontendAction {
    pub fn is_defined(self) -> bool { matches!(self.0, 1 | 2 | 3) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelDesktopGroup(pub i32);
impl PanelDesktopGroup {
    pub fn is_defined(self) -> bool { matches!(self.0, 1 | 2 | 3) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelTuningAction(pub i32);
impl PanelTuningAction {
    pub fn is_defined(self) -> bool { matches!(self.0, 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelCpuLimit(pub i32);
impl PanelCpuLimit {
    pub fn is_defined(self) -> bool { matches!(self.0, 0 | 1 | 2) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelMaintenanceAction(pub i32);
impl PanelMaintenanceAction {
    pub fn is_defined(self) -> bool { matches!(self.0, 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelApplicationAction(pub i32);
impl PanelApplicationAction {
    pub fn is_defined(self) -> bool { matches!(self.0, 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelUpdatePhase(pub i32);
impl PanelUpdatePhase {
    pub fn is_defined(self) -> bool { matches!(self.0, 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelPreferenceKind(pub i32);
impl PanelPreferenceKind {
    pub fn is_defined(self) -> bool { matches!(self.0, 1 | 2 | 3 | 4 | 5 | 6 | 7) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelPluginOperation(pub i32);
impl PanelPluginOperation {
    pub fn is_defined(self) -> bool { matches!(self.0, 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelPluginDestination(pub i32);
impl PanelPluginDestination {
    pub fn is_defined(self) -> bool { matches!(self.0, 1 | 2 | 3 | 4 | 5) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelPresentationDemand(pub i32);
impl PanelPresentationDemand {
    pub fn is_defined(self) -> bool { matches!(self.0, 0 | 1 | 2 | 3 | 4 | 5) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelOperation(pub i32);
impl PanelOperation {
    pub fn is_defined(self) -> bool { matches!(self.0, 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 18 | 19 | 20 | 21 | 22 | 23 | 24 | 25 | 26 | 27 | 28 | 29 | 30 | 31 | 32 | 33 | 34 | 35 | 36 | 37) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelFrameKind(pub i32);
impl PanelFrameKind {
    pub fn is_defined(self) -> bool { matches!(self.0, 1 | 2 | 3 | 4 | 5 | 6 | 7) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelOutcome(pub i32);
impl PanelOutcome {
    pub fn is_defined(self) -> bool { matches!(self.0, 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelRequestSettlement(pub i32);
impl PanelRequestSettlement {
    pub fn is_defined(self) -> bool { matches!(self.0, 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelDeviceExecution(pub i32);
impl PanelDeviceExecution {
    pub fn is_defined(self) -> bool { matches!(self.0, 1 | 2 | 3 | 4 | 5 | 6) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelPersistenceState(pub i32);
impl PanelPersistenceState {
    pub fn is_defined(self) -> bool { matches!(self.0, 1 | 2 | 3 | 4 | 5) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelPersistenceTarget(pub i32);
impl PanelPersistenceTarget {
    pub fn is_defined(self) -> bool { matches!(self.0, 1 | 2 | 3) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelGpuReadbackStage(pub i32);
impl PanelGpuReadbackStage {
    pub fn is_defined(self) -> bool { matches!(self.0, 1 | 2) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "Command", deny_unknown_fields)]
pub enum PanelDesktopRequest {
    #[serde(rename = "read")]
    PanelReadDesktop(PanelReadDesktop),
    #[serde(rename = "keyboard-rgb")]
    PanelSetKeyboardRgb(PanelSetKeyboardRgb),
    #[serde(rename = "keyboard-white")]
    PanelSetMonochrome(PanelSetMonochrome),
    #[serde(rename = "keyboard-undo")]
    PanelUndoKeyboardRgb(PanelUndoKeyboardRgb),
    #[serde(rename = "zone")]
    PanelSetLightingZone(PanelSetLightingZone),
    #[serde(rename = "color")]
    PanelSetColor(PanelSetColor),
    #[serde(rename = "icc-select")]
    PanelApplyIcc(PanelApplyIcc),
    #[serde(rename = "icc-import")]
    PanelImportIcc(PanelImportIcc),
    #[serde(rename = "power-policy")]
    PanelSetPowerPolicy(PanelSetPowerPolicy),
    #[serde(rename = "power-plan")]
    PanelSelectPowerPlan(PanelSelectPowerPlan),
    #[serde(rename = "power-recovery")]
    PanelRecoverPowerPlans(PanelRecoverPowerPlans),
    #[serde(rename = "display-auto-refresh")]
    PanelSetLowRefresh(PanelSetLowRefresh),
    #[serde(rename = "display-off")]
    PanelScreenOff(PanelScreenOff),
}
impl PanelDesktopRequest {
    pub fn valid(&self) -> bool {
        match self {
            Self::PanelReadDesktop(value) => value.valid(),
            Self::PanelSetKeyboardRgb(value) => value.valid(),
            Self::PanelSetMonochrome(value) => value.valid(),
            Self::PanelUndoKeyboardRgb(value) => value.valid(),
            Self::PanelSetLightingZone(value) => value.valid(),
            Self::PanelSetColor(value) => value.valid(),
            Self::PanelApplyIcc(value) => value.valid(),
            Self::PanelImportIcc(value) => value.valid(),
            Self::PanelSetPowerPolicy(value) => value.valid(),
            Self::PanelSelectPowerPlan(value) => value.valid(),
            Self::PanelRecoverPowerPlans(value) => value.valid(),
            Self::PanelSetLowRefresh(value) => value.valid(),
            Self::PanelScreenOff(value) => value.valid(),
        }
    }
}

pub fn battery_limit(value: Option<i32>) -> bool {
    value.is_some_and(|item| matches!(item, 60 | 80 | 100))
}

pub fn tuning_name(name: Option<&str>) -> bool {
    name.is_none() || (name.as_ref().is_some_and(|text| (1..=12).contains(&text.encode_utf16().count())) && name.as_ref().is_some_and(|text| !text.chars().any(char::is_control)))
}

pub fn fan_curve_shape(curve: Option<&[PanelFanPoint]>) -> bool {
    curve.as_ref().is_some_and(|items| items.len() == 8) && curve.as_ref().is_some_and(|items| items.iter().all(|item| (item.celsius >= 30 && item.celsius <= 100) && (item.percent >= 0 && item.percent <= 100)))
}

pub fn preset_identifier(id: Option<&str>) -> bool {
    id.is_none() || (id.as_ref().is_some_and(|text| (1..=64).contains(&text.encode_utf16().count())) && id.as_ref().is_some_and(|text| text.bytes().all(|byte| b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_".contains(&byte))))
}

pub fn logging_filter(filter: Option<&str>) -> bool {
    matches!(filter.as_deref(), Some("") | Some("cooler") | Some("custom") | Some("light") | Some("power") | Some("ec") | Some("device") | Some("ui"))
}

pub fn overview_items(items: Option<&[String]>) -> bool {
    items.as_ref().is_some_and(|items| items.len() <= 7) && items.as_ref().is_some_and(|items| items.iter().all(|item| matches!(item.as_str(), "cpu" | "gpu" | "vram" | "fan" | "performance" | "battery" | "display"))) && items.as_ref().is_some_and(|items| items.iter().collect::<std::collections::HashSet<_>>().len() == items.iter().count())
}

pub fn tray_contents(value: Option<&str>) -> bool {
    value.as_deref().is_some_and(|text| text.is_empty() || { let ids: Vec<_> = text.split(',').collect(); ids.iter().all(|id| TRAY_IDS.contains(id)) && ids.iter().collect::<std::collections::HashSet<_>>().len() == ids.len() })
}

pub fn plugin_id(id: Option<&str>) -> bool {
    id.as_ref().is_some_and(|text| (1..=64).contains(&text.encode_utf16().count())) && id.as_ref().is_some_and(|text| text.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)) && id.as_ref().is_some_and(|text| text.bytes().all(|byte| b"abcdefghijklmnopqrstuvwxyz0123456789-_".contains(&byte)))
}

pub fn grant(value: Option<&str>) -> bool {
    value.as_ref().is_some_and(|text| (1..=64).contains(&text.encode_utf16().count())) && value.as_ref().is_some_and(|text| text.bytes().all(|byte| b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.-".contains(&byte)))
}

pub fn valid_result_for_request(request: &PanelRequest, frame: &PanelFrame) -> bool {
    request.valid() && frame.valid() && (request.id == frame.request_id) && matches!(frame.kind.0, 4) && (match request.operation.0 { 4 => frame.result_facts.as_ref().is_some_and(|item| item.readback_observed.is_none() && item.gpu_readback.is_none() && matches!(item.device.0, 1 | 3 | 4 | 5 | 6) && (item.persistence.target.is_none() || item.persistence.target.is_some_and(|item| matches!(item.0, 1)))), 8 => frame.result_facts.as_ref().is_some_and(|item| item.readback_observed.is_none() && matches!(item.device.0, 1 | 4 | 6) && (item.gpu_readback.is_none() || item.gpu_readback.is_some_and(|item| matches!(item.0, 1))) && (item.persistence.target.is_none() || item.persistence.target.is_some_and(|item| matches!(item.0, 2 | 3)))), 9 => frame.result_facts.as_ref().is_some_and(|item| item.readback_observed.is_none() && (item.persistence.target.is_none() || item.persistence.target.is_some_and(|item| matches!(item.0, 2 | 3)))), 27 => if matches!(request.desktop.as_ref(), Some(PanelDesktopRequest::PanelSetMonochrome(_))) { frame.result_facts.as_ref().is_some_and(|item| item.gpu_readback.is_none() && matches!(item.device.0, 1 | 3 | 4 | 5 | 6) && (item.persistence.target.is_none() && matches!(item.persistence.state.0, 1 | 2 | 5))) } else { frame.result_facts.is_none() }, 1 | 2 | 3 | 5 | 6 | 7 | 10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 18 | 19 | 20 | 21 | 22 | 23 | 24 | 25 | 26 | 28 | 29 | 30 | 31 | 32 | 33 | 34 | 35 | 36 | 37 => frame.result_facts.is_none(), _ => false })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelPluginKey {
    #[serde(rename = "Id")]
    pub id: String,
    #[serde(rename = "Digest")]
    pub digest: String,
}

impl PanelPluginKey {
    pub fn valid(&self) -> bool { plugin_id(Some(self.id.as_str())) && (64..=64).contains(&self.digest.encode_utf16().count()) && self.digest.bytes().all(|byte| b"0123456789abcdefABCDEF".contains(&byte)) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelFrontendState {
    #[serde(rename = "Contract")]
    pub contract: i32,
    #[serde(rename = "Role")]
    pub role: PanelFrontendRole,
    #[serde(rename = "Phase")]
    pub phase: PanelFrontendPhase,
    #[serde(rename = "Epoch")]
    pub epoch: i64,
    #[serde(rename = "Lease")]
    pub lease: i64,
    #[serde(rename = "Target")]
    pub target: PanelWakeTarget,
}

impl PanelFrontendState {
    pub fn valid(&self) -> bool { (self.contract == FRONTEND_CONTRACT) && self.role.is_defined() && self.phase.is_defined() && (self.epoch > 0) && (self.lease >= 0) && self.target.is_defined() && (if matches!(self.phase.0, 2 | 3) { self.lease > 0 } else { self.lease == 0 }) }
    pub const CURRENT_CONTRACT: i32 = FRONTEND_CONTRACT;
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelFrontendRequest {
    #[serde(rename = "Action")]
    pub action: PanelFrontendAction,
    #[serde(rename = "Epoch")]
    pub epoch: i64,
    #[serde(rename = "Target", default)]
    pub target: Option<PanelWakeTarget>,
    #[serde(rename = "Contract", default)]
    pub contract: Option<i32>,
}

impl PanelFrontendRequest {
    pub fn valid(&self) -> bool { (self.epoch > 0) && ((matches!(self.action.0, 1 | 2) && self.target.is_none()) || (matches!(self.action.0, 3) && self.target.is_some_and(|item| matches!(item.0, 1 | 2 | 3 | 4)))) && (if matches!(self.action.0, 1) { self.contract.is_some_and(|item| item == FRONTEND_CONTRACT) } else { self.contract.is_none() }) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelFanPoint {
    #[serde(rename = "Celsius")]
    pub celsius: i32,
    #[serde(rename = "Percent")]
    pub percent: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelDeclaredProfile {
    #[serde(rename = "Pl1", deserialize_with = "required_option")]
    pub pl1: Option<i32>,
    #[serde(rename = "Pl2", deserialize_with = "required_option")]
    pub pl2: Option<i32>,
    #[serde(rename = "Temperature")]
    pub temperature: i32,
    #[serde(rename = "CustomFans")]
    pub custom_fans: bool,
    #[serde(rename = "CpuCurve")]
    pub cpu_curve: Vec<PanelFanPoint>,
    #[serde(rename = "GpuCurve")]
    pub gpu_curve: Vec<PanelFanPoint>,
    #[serde(rename = "RestoreOnAc")]
    pub restore_on_ac: bool,
}

impl PanelDeclaredProfile {
    pub fn valid(&self) -> bool { (self.pl1.is_none() || self.pl1.is_some_and(|item| item >= 0)) && (self.pl2.is_none() || self.pl2.is_some_and(|item| item >= 0)) && (matches!(self.temperature, 0) || (self.temperature >= 70 && self.temperature <= 100)) && fan_curve_shape(Some(self.cpu_curve.as_slice())) && fan_curve_shape(Some(self.gpu_curve.as_slice())) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelMiniLayout {
    #[serde(rename = "Top")]
    pub top: Vec<String>,
    #[serde(rename = "Quick")]
    pub quick: Vec<Option<String>>,
}

impl PanelMiniLayout {
    pub fn valid(&self) -> bool { (self.top.len() <= 6) && (self.quick.len() == 6) && self.top.iter().all(|item| matches!(item.as_str(), "performance" | "gpu" | "refresh" | "brightness" | "keyboard" | "battery")) && self.quick.iter().all(|item| matches!(item.as_deref(), None | Some("touchpad") | Some("win") | Some("fn") | Some("camera") | Some("mic") | Some("osd") | Some("boost") | Some("awake") | Some("screen"))) && self.top.iter().collect::<std::collections::HashSet<_>>().len() == self.top.iter().count() && self.quick.iter().flatten().collect::<std::collections::HashSet<_>>().len() == self.quick.iter().flatten().count() }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelLayouts {
    #[serde(rename = "Overview")]
    pub overview: Vec<String>,
    #[serde(rename = "Mini")]
    pub mini: PanelMiniLayout,
    #[serde(rename = "MiniIssue", deserialize_with = "required_option")]
    pub mini_issue: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelReadDesktop {
    #[serde(rename = "Group")]
    pub group: PanelDesktopGroup,
}

impl PanelReadDesktop {
    pub fn valid(&self) -> bool { self.group.is_defined() }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelSetKeyboardRgb {
    #[serde(rename = "Rgb")]
    pub rgb: u32,
    #[serde(rename = "Level")]
    pub level: i32,
    #[serde(rename = "Rainbow")]
    pub rainbow: bool,
}

impl PanelSetKeyboardRgb {
    pub fn valid(&self) -> bool { (self.rgb <= 16777215) && (self.level >= 0 && self.level <= 4) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelSetMonochrome {
    #[serde(rename = "Level")]
    pub level: i32,
}

impl PanelSetMonochrome {
    pub fn valid(&self) -> bool { self.level >= 0 && self.level <= 255 }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelUndoKeyboardRgb {
}

impl PanelUndoKeyboardRgb {
    pub fn valid(&self) -> bool { true }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelSetLightingZone {
    #[serde(rename = "Zone")]
    pub zone: String,
    #[serde(rename = "Enabled")]
    pub enabled: bool,
    #[serde(rename = "Effect")]
    pub effect: i32,
    #[serde(rename = "Level")]
    pub level: i32,
    #[serde(rename = "Speed")]
    pub speed: i32,
    #[serde(rename = "Rgb")]
    pub rgb: u32,
}

impl PanelSetLightingZone {
    pub fn valid(&self) -> bool { matches!(self.zone.as_str(), "front" | "hinge" | "logo") && (self.level >= 0 && self.level <= 4) && (self.speed >= 0 && self.speed <= 4) && matches!(self.effect, 1 | 2 | 3 | 4 | 6 | 9 | 10 | 20) && (self.rgb <= 16777215) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelSetColor {
    #[serde(rename = "PresetId")]
    pub preset_id: String,
    #[serde(rename = "Enabled")]
    pub enabled: bool,
    #[serde(rename = "Factory", default)]
    pub factory: bool,
    #[serde(rename = "Values", default)]
    pub values: Option<PanelColorValues>,
}

impl PanelSetColor {
    pub fn valid(&self) -> bool { (1..=100).contains(&self.preset_id.encode_utf16().count()) && (self.values.is_none() || ((!self.factory) && self.values.as_ref().is_some_and(|item| item.valid()))) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelApplyIcc {
    #[serde(rename = "Device")]
    pub device: String,
    #[serde(rename = "Profile")]
    pub profile: String,
}

impl PanelApplyIcc {
    pub fn valid(&self) -> bool { (1..=512).contains(&self.profile.encode_utf16().count()) && (1..=128).contains(&self.device.encode_utf16().count()) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelImportIcc {
    #[serde(rename = "FileName")]
    pub file_name: String,
    #[serde(rename = "Bytes")]
    pub bytes: i32,
}

impl PanelImportIcc {
    pub fn valid(&self) -> bool { (self.bytes >= 1 && self.bytes <= MAXIMUM_ICC_BYTES) && (5..=260).contains(&self.file_name.encode_utf16().count()) && self.file_name.bytes().all(|byte| !b"/\\:".contains(&byte)) && !self.file_name.chars().any(char::is_control) && (self.file_name.get(self.file_name.len().saturating_sub(".icc".len())..).is_some_and(|suffix| suffix.eq_ignore_ascii_case(".icc")) || self.file_name.get(self.file_name.len().saturating_sub(".icm".len())..).is_some_and(|suffix| suffix.eq_ignore_ascii_case(".icm"))) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelSetPowerPolicy {
    #[serde(rename = "Key")]
    pub key: String,
    #[serde(rename = "Enabled")]
    pub enabled: bool,
}

impl PanelSetPowerPolicy {
    pub fn valid(&self) -> bool { matches!(self.key.as_str(), "office" | "link" | "master" | "usb" | "recovery" | "disconnect_net" | "block_away" | "ignore_sysreq" | "disable_wake_timers" | "deep_sleep" | "hibernate_30m") }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelSelectPowerPlan {
    #[serde(rename = "Scheme")]
    pub scheme: TransportGuid,
    #[serde(rename = "Expected")]
    pub expected: TransportGuid,
}

impl PanelSelectPowerPlan {
    pub fn valid(&self) -> bool { !self.scheme.empty() && !self.expected.empty() }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelRecoverPowerPlans {
    #[serde(rename = "Confirmed")]
    pub confirmed: bool,
}

impl PanelRecoverPowerPlans {
    pub fn valid(&self) -> bool { self.confirmed }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelSetLowRefresh {
    #[serde(rename = "Enabled")]
    pub enabled: bool,
}

impl PanelSetLowRefresh {
    pub fn valid(&self) -> bool { true }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelScreenOff {
}

impl PanelScreenOff {
    pub fn valid(&self) -> bool { true }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelColorValues {
    #[serde(rename = "Temperature", default)]
    pub temperature: Option<i32>,
    #[serde(rename = "Saturation", default)]
    pub saturation: Option<f64>,
    #[serde(rename = "Contrast", default)]
    pub contrast: Option<f64>,
    #[serde(rename = "Gamma", default)]
    pub gamma: Option<f64>,
    #[serde(rename = "Red", default)]
    pub red: Option<f64>,
    #[serde(rename = "Green", default)]
    pub green: Option<f64>,
    #[serde(rename = "Blue", default)]
    pub blue: Option<f64>,
}

impl PanelColorValues {
    pub fn valid(&self) -> bool { (self.temperature.is_none() || self.temperature.is_some_and(|item| item >= 4000 && item <= 9000)) && (self.saturation.is_none() || self.saturation.is_some_and(|item| item >= 0.0 && item <= 2.0)) && (self.contrast.is_none() || self.contrast.is_some_and(|item| item >= 0.5 && item <= 1.5)) && (self.gamma.is_none() || self.gamma.is_some_and(|item| item >= 0.7 && item <= 1.3)) && (self.red.is_none() || self.red.is_some_and(|item| item >= 0.5 && item <= 1.5)) && (self.green.is_none() || self.green.is_some_and(|item| item >= 0.5 && item <= 1.5)) && (self.blue.is_none() || self.blue.is_some_and(|item| item >= 0.5 && item <= 1.5)) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelDesktopSnapshot {
    #[serde(rename = "Lighting", default)]
    pub lighting: Option<PanelLightingSnapshot>,
    #[serde(rename = "Color", default)]
    pub color: Option<PanelColorSnapshot>,
    #[serde(rename = "Power", default)]
    pub power: Option<PanelPowerSnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelLightingSnapshot {
    #[serde(rename = "Keyboard", deserialize_with = "required_option")]
    pub keyboard: Option<PanelKeyboardSnapshot>,
    #[serde(rename = "Zones")]
    pub zones: Vec<PanelZoneSnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelKeyboardSnapshot {
    #[serde(rename = "Kind")]
    pub kind: String,
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "CanSetRgb")]
    pub can_set_rgb: bool,
    #[serde(rename = "CanUndoRgb")]
    pub can_undo_rgb: bool,
    #[serde(rename = "CommandOnly")]
    pub command_only: bool,
    #[serde(rename = "ConfirmedRgb", deserialize_with = "required_option")]
    pub confirmed_rgb: Option<PanelSetKeyboardRgb>,
    #[serde(rename = "MonochromeLevels")]
    pub monochrome_levels: Vec<i32>,
    #[serde(rename = "MonochromeReadback", deserialize_with = "required_option")]
    pub monochrome_readback: Option<i32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelZoneSnapshot {
    #[serde(rename = "SavedCommand")]
    pub saved_command: PanelSetLightingZone,
    #[serde(rename = "CanSet")]
    pub can_set: bool,
    #[serde(rename = "HasSpeed")]
    pub has_speed: bool,
    #[serde(rename = "Effects")]
    pub effects: Vec<i32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelDesktopChoice {
    #[serde(rename = "Id")]
    pub id: String,
    #[serde(rename = "Name")]
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelColorPreset {
    #[serde(rename = "Id")]
    pub id: String,
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "Values", deserialize_with = "required_option")]
    pub values: Option<PanelColorValues>,
    #[serde(rename = "FactoryAvailable")]
    pub factory_available: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelIccSnapshot {
    #[serde(rename = "Device")]
    pub device: String,
    #[serde(rename = "ActiveProfile")]
    pub active_profile: String,
    #[serde(rename = "Enabled")]
    pub enabled: bool,
    #[serde(rename = "HdrActive")]
    pub hdr_active: bool,
    #[serde(rename = "Profiles")]
    pub profiles: Vec<PanelDesktopChoice>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelColorSnapshot {
    #[serde(rename = "RuntimeEnabled", deserialize_with = "required_option")]
    pub runtime_enabled: Option<bool>,
    #[serde(rename = "SavedEnabled")]
    pub saved_enabled: bool,
    #[serde(rename = "GammaApplied", deserialize_with = "required_option")]
    pub gamma_applied: Option<bool>,
    #[serde(rename = "ActivePreset", deserialize_with = "required_option")]
    pub active_preset: Option<PanelColorPreset>,
    #[serde(rename = "Presets")]
    pub presets: Vec<PanelColorPreset>,
    #[serde(rename = "Icc", deserialize_with = "required_option")]
    pub icc: Option<PanelIccSnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelPowerPolicy {
    #[serde(rename = "Key")]
    pub key: String,
    #[serde(rename = "Supported")]
    pub supported: bool,
    #[serde(rename = "Enabled", deserialize_with = "required_option")]
    pub enabled: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelPowerPlan {
    #[serde(rename = "Id")]
    pub id: TransportGuid,
    #[serde(rename = "Name")]
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelPowerSnapshot {
    #[serde(rename = "Plans")]
    pub plans: Vec<PanelPowerPlan>,
    #[serde(rename = "ActivePlan", deserialize_with = "required_option")]
    pub active_plan: Option<TransportGuid>,
    #[serde(rename = "Policies")]
    pub policies: Vec<PanelPowerPolicy>,
    #[serde(rename = "LowRefreshOnBattery")]
    pub low_refresh_on_battery: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelClockOffsets {
    #[serde(rename = "CoreMhz")]
    pub core_mhz: i32,
    #[serde(rename = "MemoryMhz")]
    pub memory_mhz: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelTuningProfile {
    #[serde(rename = "Pl1")]
    pub pl1: i32,
    #[serde(rename = "Pl2")]
    pub pl2: i32,
    #[serde(rename = "Pl4")]
    pub pl4: i32,
    #[serde(rename = "TemperatureEnabled")]
    pub temperature_enabled: bool,
    #[serde(rename = "TemperatureC")]
    pub temperature_c: i32,
    #[serde(rename = "GpuSuperPerformance")]
    pub gpu_super_performance: bool,
    #[serde(rename = "GpuBoostEnabled")]
    pub gpu_boost_enabled: bool,
    #[serde(rename = "GpuBoostWatts")]
    pub gpu_boost_watts: i32,
    #[serde(rename = "GpuBaseWatts")]
    pub gpu_base_watts: i32,
    #[serde(rename = "Offsets", deserialize_with = "required_option")]
    pub offsets: Option<PanelClockOffsets>,
    #[serde(rename = "CustomFans")]
    pub custom_fans: bool,
    #[serde(rename = "CpuCurve")]
    pub cpu_curve: Vec<PanelFanPoint>,
    #[serde(rename = "GpuCurve")]
    pub gpu_curve: Vec<PanelFanPoint>,
    #[serde(rename = "SmoothFans")]
    pub smooth_fans: bool,
    #[serde(rename = "FanStepMs")]
    pub fan_step_ms: i32,
}

impl PanelTuningProfile {
    pub fn valid(&self) -> bool { fan_curve_shape(Some(self.cpu_curve.as_slice())) && fan_curve_shape(Some(self.gpu_curve.as_slice())) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelTuningPresetEdit {
    #[serde(rename = "PresetId", deserialize_with = "required_option")]
    pub preset_id: Option<String>,
    #[serde(rename = "Profile")]
    pub profile: PanelTuningProfile,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelCpuCeiling {
    #[serde(rename = "Minimum")]
    pub minimum: i32,
    #[serde(rename = "Value")]
    pub value: i32,
    #[serde(rename = "Maximum")]
    pub maximum: i32,
    #[serde(rename = "Default")]
    pub default: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelCpuTuning {
    #[serde(rename = "Pl1Max")]
    pub pl1_max: i32,
    #[serde(rename = "Pl2Max")]
    pub pl2_max: i32,
    #[serde(rename = "Pl4Max")]
    pub pl4_max: i32,
    #[serde(rename = "Pl1")]
    pub pl1: PanelCpuCeiling,
    #[serde(rename = "Pl2")]
    pub pl2: PanelCpuCeiling,
    #[serde(rename = "Pl4")]
    pub pl4: PanelCpuCeiling,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelGpuTuning {
    #[serde(rename = "Supported")]
    pub supported: bool,
    #[serde(rename = "ConfigurableBase")]
    pub configurable_base: bool,
    #[serde(rename = "FloorWatts")]
    pub floor_watts: i32,
    #[serde(rename = "BaseMaxWatts")]
    pub base_max_watts: i32,
    #[serde(rename = "BoostMaxWatts")]
    pub boost_max_watts: i32,
    #[serde(rename = "CoreOffsetMax")]
    pub core_offset_max: i32,
    #[serde(rename = "MemoryOffsetMax")]
    pub memory_offset_max: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelTuningPreset {
    #[serde(rename = "Id")]
    pub id: String,
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "BuiltIn")]
    pub built_in: bool,
    #[serde(rename = "Profile")]
    pub profile: PanelTuningProfile,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelTuningClassic {
    #[serde(rename = "Current")]
    pub current: PanelTuningProfile,
    #[serde(rename = "Cpu", deserialize_with = "required_option")]
    pub cpu: Option<PanelCpuTuning>,
    #[serde(rename = "Gpu")]
    pub gpu: PanelGpuTuning,
    #[serde(rename = "Presets")]
    pub presets: Vec<PanelTuningPreset>,
    #[serde(rename = "CanCreatePreset")]
    pub can_create_preset: bool,
    #[serde(rename = "SelectedPreset", deserialize_with = "required_option")]
    pub selected_preset: Option<String>,
    #[serde(rename = "Directory")]
    pub directory: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelTuningDeclared {
    #[serde(rename = "Model")]
    pub model: String,
    #[serde(rename = "Pl1Min")]
    pub pl1_min: i32,
    #[serde(rename = "Pl1Max")]
    pub pl1_max: i32,
    #[serde(rename = "Pl2Min")]
    pub pl2_min: i32,
    #[serde(rename = "Pl2Max")]
    pub pl2_max: i32,
    #[serde(rename = "FanCurve")]
    pub fan_curve: bool,
    #[serde(rename = "Saved", deserialize_with = "required_option")]
    pub saved: Option<PanelDeclaredProfile>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelFactoryPower {
    #[serde(rename = "Pl1")]
    pub pl1: u8,
    #[serde(rename = "Pl2")]
    pub pl2: u8,
    #[serde(rename = "Pl4")]
    pub pl4: u8,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelTuningFactory {
    #[serde(rename = "Office")]
    pub office: PanelFactoryPower,
    #[serde(rename = "Balance")]
    pub balance: PanelFactoryPower,
    #[serde(rename = "Turbo")]
    pub turbo: PanelFactoryPower,
    #[serde(rename = "Presets")]
    pub presets: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelTuningSnapshot {
    #[serde(rename = "Baseline")]
    pub baseline: TransportGuid,
    #[serde(rename = "Classic", default)]
    pub classic: Option<PanelTuningClassic>,
    #[serde(rename = "Declared", default)]
    pub declared: Option<PanelTuningDeclared>,
    #[serde(rename = "Unverified", default)]
    pub unverified: Option<PanelTuningFactory>,
    #[serde(rename = "Export", default)]
    pub export: Option<String>,
    #[serde(rename = "ExportName", default)]
    pub export_name: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelTuningRequest {
    #[serde(rename = "Action")]
    pub action: PanelTuningAction,
    #[serde(rename = "Baseline", default)]
    pub baseline: TransportGuid,
    #[serde(rename = "PresetId", default)]
    pub preset_id: Option<String>,
    #[serde(rename = "Name", default)]
    pub name: Option<String>,
    #[serde(rename = "Profile", default)]
    pub profile: Option<PanelTuningProfile>,
    #[serde(rename = "Declared", default)]
    pub declared: Option<PanelDeclaredProfile>,
    #[serde(rename = "Limit", default)]
    pub limit: Option<PanelCpuLimit>,
    #[serde(rename = "Watts", default)]
    pub watts: Option<i32>,
    #[serde(rename = "Bytes", default)]
    pub bytes: Option<i32>,
}

impl PanelTuningRequest {
    pub fn valid(&self) -> bool { (matches!(self.action.0, 1) == (!!self.baseline.empty())) && preset_identifier(self.preset_id.as_deref()) && tuning_name(self.name.as_deref()) && (self.profile.is_none() || self.profile.as_ref().is_some_and(|item| item.valid())) && (self.declared.is_none() || self.declared.as_ref().is_some_and(|item| item.valid())) && ((!self.limit.is_none()) == (!self.watts.is_none())) && ((!self.limit.is_none()) == matches!(self.action.0, 3)) && ((!self.bytes.is_none()) == matches!(self.action.0, 9)) && (match self.action.0 { 1 | 14 => self.preset_id.is_none() && self.name.is_none() && self.profile.is_none() && self.declared.is_none(), 2 => self.preset_id.is_none() && self.name.is_none() && (!self.profile.is_none()) && self.declared.is_none(), 3 => self.limit.is_some_and(|item| item.is_defined()) && self.watts.is_some_and(|item| item >= 1 && item <= 255) && (self.preset_id.is_none() && self.name.is_none() && self.profile.is_none() && self.declared.is_none()), 4 | 7 | 11 => (!self.preset_id.is_none()) && (self.name.is_none() && self.profile.is_none() && self.declared.is_none()), 5 => self.preset_id.is_none() && (!self.name.is_none()) && (self.profile.is_none() && self.declared.is_none()), 6 => (self.preset_id.is_none() == (!self.name.is_none())) && (!self.profile.is_none()) && self.declared.is_none(), 8 => (!self.preset_id.is_none()) && (!self.name.is_none()) && (!self.profile.is_none()) && self.declared.is_none(), 9 => (self.preset_id.is_none() && self.name.is_none() && self.profile.is_none() && self.declared.is_none()) && self.bytes.is_some_and(|item| item >= 1 && item <= MAXIMUM_TUNING_PRESET_BYTES), 10 => self.name.is_none() && (!self.profile.is_none()) && self.declared.is_none(), 12 | 13 => (self.preset_id.is_none() && self.name.is_none() && self.profile.is_none()) && (!self.declared.is_none()), _ => false }) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelTuningEditorDraft {
    #[serde(rename = "SelectedPreset", deserialize_with = "required_option")]
    pub selected_preset: Option<String>,
    #[serde(rename = "Classic")]
    pub classic: Vec<PanelTuningPresetEdit>,
    #[serde(rename = "Declared", deserialize_with = "required_option")]
    pub declared: Option<PanelDeclaredProfile>,
    #[serde(rename = "DeclaredModel", deserialize_with = "required_option")]
    pub declared_model: Option<String>,
    #[serde(rename = "Open")]
    pub open: bool,
    #[serde(rename = "HasClassicSelection")]
    pub has_classic_selection: bool,
}

impl PanelTuningEditorDraft {
    pub fn valid(&self) -> bool { preset_identifier(self.selected_preset.as_deref()) && self.classic.iter().all(|item| item.profile.valid() && preset_identifier(item.preset_id.as_deref())) && self.classic.iter().map(|item| &item.preset_id).collect::<std::collections::HashSet<_>>().len() == self.classic.iter().map(|item| &item.preset_id).count() && (self.declared.is_none() || self.declared.as_ref().is_some_and(|item| item.valid())) && (if self.declared.is_none() { self.declared_model.is_none() } else { self.declared_model.as_ref().is_some_and(|text| (1..=256).contains(&text.encode_utf16().count())) }) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelMaintenanceRequest {
    #[serde(rename = "Action")]
    pub action: PanelMaintenanceAction,
    #[serde(rename = "Destination", default)]
    pub destination: Option<String>,
    #[serde(rename = "Confirmed", default)]
    pub confirmed: bool,
    #[serde(rename = "Compact", default)]
    pub compact: Option<bool>,
    #[serde(rename = "LogLevel", default)]
    pub log_level: Option<i32>,
    #[serde(rename = "LogFilter", default)]
    pub log_filter: Option<String>,
}

impl PanelMaintenanceRequest {
    pub fn valid(&self) -> bool { if matches!(self.action.0, 8) { self.destination.is_none() && (!self.confirmed) && self.compact.is_none() && self.log_level.is_some_and(|item| item >= 0 && item <= 2) && logging_filter(self.log_filter.as_deref()) } else { self.log_level.is_none() && self.log_filter.is_none() && (match self.action.0 { 1 | 2 | 3 | 4 | 7 => self.destination.is_none() && (!self.confirmed) && self.compact.is_none(), 5 => self.confirmed && (!self.compact.is_none()) && self.destination.as_ref().is_some_and(|text| (1..=1024).contains(&text.encode_utf16().count())) && self.destination.as_ref().is_some_and(|text| !text.chars().any(char::is_control)), 6 => self.confirmed && self.destination.is_none() && self.compact.is_none(), _ => false }) } }
    pub fn valid_filter(filter: Option<&str>) -> bool { logging_filter(filter) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelMaintenanceSnapshot {
    #[serde(rename = "DataDirectory")]
    pub data_directory: String,
    #[serde(rename = "DiagnosticsDirectory")]
    pub diagnostics_directory: String,
    #[serde(rename = "MigrationRoot")]
    pub migration_root: String,
    #[serde(rename = "DebugAvailable")]
    pub debug_available: bool,
    #[serde(rename = "LogLevel")]
    pub log_level: i32,
    #[serde(rename = "LogFilter")]
    pub log_filter: String,
    #[serde(rename = "AllowLocalDestinations", default)]
    pub allow_local_destinations: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelMaintenanceReply {
    #[serde(rename = "Settings", default)]
    pub settings: Option<PanelMaintenanceSnapshot>,
    #[serde(rename = "Directory", default)]
    pub directory: Option<String>,
    #[serde(rename = "Report", default)]
    pub report: Option<String>,
    #[serde(rename = "ExitRequired", default)]
    pub exit_required: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelApplicationRequest {
    #[serde(rename = "Action")]
    pub action: PanelApplicationAction,
    #[serde(rename = "Enabled", default)]
    pub enabled: Option<bool>,
    #[serde(rename = "ReleaseTag", default)]
    pub release_tag: Option<String>,
}

impl PanelApplicationRequest {
    pub fn valid(&self) -> bool { self.action.is_defined() && (matches!(self.action.0, 6 | 9) == (!self.enabled.is_none())) && (if matches!(self.action.0, 10) { self.release_tag.as_ref().is_some_and(|text| (1..=128).contains(&text.encode_utf16().count())) && self.release_tag.as_ref().is_some_and(|text| !text.chars().any(char::is_control)) } else { self.release_tag.is_none() }) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelUpdateSnapshot {
    #[serde(rename = "CurrentVersion")]
    pub current_version: String,
    #[serde(rename = "CanInstall")]
    pub can_install: bool,
    #[serde(rename = "Phase")]
    pub phase: PanelUpdatePhase,
    #[serde(rename = "AvailableVersion", default)]
    pub available_version: Option<String>,
    #[serde(rename = "Size", default)]
    pub size: Option<i64>,
    #[serde(rename = "Percent", default)]
    pub percent: Option<i32>,
    #[serde(rename = "Message", default)]
    pub message: Option<String>,
    #[serde(rename = "ReleaseTag", default)]
    pub release_tag: Option<String>,
    #[serde(rename = "ReleaseNotes", default)]
    pub release_notes: Option<String>,
}

impl PanelUpdateSnapshot {
    pub fn busy(&self) -> bool { matches!(self.phase.0, 1 | 4 | 5) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelUpdatePreferences {
    #[serde(rename = "AutoCheck")]
    pub auto_check: bool,
    #[serde(rename = "LastChecked", default)]
    pub last_checked: Option<String>,
    #[serde(rename = "LastShownTag", default)]
    pub last_shown_tag: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelApplicationReply {
    #[serde(rename = "Directory", default)]
    pub directory: Option<String>,
    #[serde(rename = "StartupAvailable", default)]
    pub startup_available: bool,
    #[serde(rename = "StartupEnabled", default)]
    pub startup_enabled: Option<bool>,
    #[serde(rename = "UpdatePreferences", default)]
    pub update_preferences: Option<PanelUpdatePreferences>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelLayoutEdit {
    #[serde(rename = "Overview", default)]
    pub overview: Option<Vec<String>>,
    #[serde(rename = "Mini", default)]
    pub mini: Option<PanelMiniLayout>,
    #[serde(rename = "ReplaceUnrecognized", default)]
    pub replace_unrecognized: bool,
}

impl PanelLayoutEdit {
    pub fn valid(&self) -> bool { if self.overview.is_none() { self.mini.as_ref().is_some_and(|item| item.valid()) } else { self.mini.is_none() && (!self.replace_unrecognized) && overview_items(self.overview.as_deref()) } }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelDeviceInfo {
    #[serde(rename = "Board")]
    pub board: String,
    #[serde(rename = "Product")]
    pub product: String,
    #[serde(rename = "Processor")]
    pub processor: String,
    #[serde(rename = "Declared")]
    pub declared: bool,
    #[serde(rename = "IntegratedOnly")]
    pub integrated_only: bool,
    #[serde(rename = "SupportsCustomTuning")]
    pub supports_custom_tuning: bool,
    #[serde(rename = "SupportsFnLock")]
    pub supports_fn_lock: bool,
    #[serde(rename = "CanSendFnLock")]
    pub can_send_fn_lock: bool,
    #[serde(rename = "SupportsTouchpad", default)]
    pub supports_touchpad: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelPreferenceRequest {
    #[serde(rename = "Kind")]
    pub kind: PanelPreferenceKind,
    #[serde(rename = "Number", default)]
    pub number: Option<i32>,
    #[serde(rename = "Text", default)]
    pub text: Option<String>,
    #[serde(rename = "Enabled", default)]
    pub enabled: Option<bool>,
    #[serde(rename = "Confirmed", default)]
    pub confirmed: bool,
}

impl PanelPreferenceRequest {
    pub fn valid(&self) -> bool { match self.kind.0 { 1 => self.number.is_some_and(|item| item >= 0 && item <= 2) && self.text.is_none() && self.enabled.is_none() && (!self.confirmed), 2 => self.number.is_some_and(|item| matches!(item, 2 | 5 | 10)) && self.text.is_none() && self.enabled.is_none() && (!self.confirmed), 3 => matches!(self.text.as_deref(), Some("remember") | Some("mini") | Some("full")) && self.number.is_none() && self.enabled.is_none() && (!self.confirmed), 4 | 6 => (!self.enabled.is_none()) && self.number.is_none() && self.text.is_none() && (!self.confirmed), 7 => tray_contents(self.text.as_deref()) && self.number.is_none() && self.enabled.is_none() && (!self.confirmed), 5 => (!self.enabled.is_none()) && self.number.is_none() && self.text.is_none() && (self.confirmed == self.enabled.is_some_and(|item| item)), _ => false } }
}

fn default_panel_preference_snapshot_tray_contents() -> String { TRAY_DEFAULT.to_owned() }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelPreferenceSnapshot {
    #[serde(rename = "Theme")]
    pub theme: i32,
    #[serde(rename = "SampleSeconds")]
    pub sample_seconds: i32,
    #[serde(rename = "WakeMode")]
    pub wake_mode: String,
    #[serde(rename = "MiniAutoHide")]
    pub mini_auto_hide: bool,
    #[serde(rename = "BatteryOverride")]
    pub battery_override: bool,
    #[serde(rename = "TrayTelemetry", default)]
    pub tray_telemetry: bool,
    #[serde(rename = "TrayContents", default = "default_panel_preference_snapshot_tray_contents")]
    pub tray_contents: String,
}

impl PanelPreferenceSnapshot {
    pub fn valid(&self) -> bool { tray_contents(Some(self.tray_contents.as_str())) && (self.theme >= 0 && self.theme <= 2) && matches!(self.sample_seconds, 2 | 5 | 10) && matches!(self.wake_mode.as_str(), "remember" | "mini" | "full") }
    pub const DEFAULT_TRAY_CONTENTS: &'static str = TRAY_DEFAULT;
    pub const TRAY_GROUPS: &'static [&'static str] = TRAY_IDS;
    pub fn valid_tray_contents(value: Option<&str>) -> bool { tray_contents(value) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelSystemSummary {
    #[serde(rename = "SampledAt")]
    pub sampled_at: String,
    #[serde(rename = "CpuPercent", deserialize_with = "required_option")]
    pub cpu_percent: Option<f64>,
    #[serde(rename = "UsedMemoryGiB", deserialize_with = "required_option")]
    pub used_memory_gi_b: Option<f64>,
    #[serde(rename = "TotalMemoryGiB", deserialize_with = "required_option")]
    pub total_memory_gi_b: Option<f64>,
    #[serde(rename = "BatteryPercent", deserialize_with = "required_option")]
    pub battery_percent: Option<i32>,
    #[serde(rename = "OnAc", deserialize_with = "required_option")]
    pub on_ac: Option<bool>,
    #[serde(rename = "Charging", deserialize_with = "required_option")]
    pub charging: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelPluginRequest {
    #[serde(rename = "Operation")]
    pub operation: PanelPluginOperation,
    #[serde(rename = "Target", default)]
    pub target: Option<PanelPluginKey>,
    #[serde(rename = "Grants", default)]
    pub grants: Option<Vec<String>>,
    #[serde(rename = "ControlId", default)]
    pub control_id: Option<String>,
    #[serde(rename = "Value", default)]
    pub value: Option<String>,
}

impl PanelPluginRequest {
    pub fn valid(&self) -> bool { (if matches!(self.operation.0, 6) { plugin_id(self.control_id.as_deref()) && (self.value.is_none() || plugin_id(self.value.as_deref())) } else { self.control_id.is_none() && self.value.is_none() }) && (self.grants.is_none() || (matches!(self.operation.0, 2) && self.grants.as_ref().is_some_and(|items| items.len() <= 16) && self.grants.as_ref().is_some_and(|items| items.iter().all(|item| grant(Some(item.as_str())))) && self.grants.as_ref().is_some_and(|items| items.iter().collect::<std::collections::HashSet<_>>().len() == items.iter().count()))) && (match self.operation.0 { 1 | 7 | 8 | 9 | 10 => self.target.is_none(), 2 | 3 | 4 | 5 | 6 => self.target.as_ref().is_some_and(|item| item.valid()), _ => false }) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelPluginSnapshot {
    #[serde(rename = "Entries", default)]
    pub entries: Option<Vec<PanelPluginEntry>>,
    #[serde(rename = "Errors", default)]
    pub errors: Option<Vec<String>>,
    #[serde(rename = "Page", default)]
    pub page: Option<PanelPluginPage>,
    #[serde(rename = "Directory", default)]
    pub directory: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelPluginEntry {
    #[serde(rename = "Key")]
    pub key: PanelPluginKey,
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "Version")]
    pub version: String,
    #[serde(rename = "Description", deserialize_with = "required_option")]
    pub description: Option<String>,
    #[serde(rename = "Author", deserialize_with = "required_option")]
    pub author: Option<String>,
    #[serde(rename = "Requested")]
    pub requested: Vec<String>,
    #[serde(rename = "Granted", deserialize_with = "required_option")]
    pub granted: Option<Vec<String>>,
    #[serde(rename = "Background")]
    pub background: bool,
    #[serde(rename = "Supported")]
    pub supported: bool,
    #[serde(rename = "Enabled")]
    pub enabled: bool,
    #[serde(rename = "Running")]
    pub running: bool,
    #[serde(rename = "Fault", deserialize_with = "required_option")]
    pub fault: Option<String>,
    #[serde(rename = "Folder", default)]
    pub folder: String,
    #[serde(rename = "Theme", default)]
    pub theme: bool,
    #[serde(rename = "HasView", default)]
    pub has_view: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelPluginPage {
    #[serde(rename = "Key")]
    pub key: PanelPluginKey,
    #[serde(rename = "Running")]
    pub running: bool,
    #[serde(rename = "Fault", deserialize_with = "required_option")]
    pub fault: Option<String>,
    #[serde(rename = "Title", deserialize_with = "required_option")]
    pub title: Option<String>,
    #[serde(rename = "Controls")]
    pub controls: Vec<PanelPluginControl>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelPluginControl {
    #[serde(rename = "Id")]
    pub id: String,
    #[serde(rename = "Kind")]
    pub kind: String,
    #[serde(rename = "Label")]
    pub label: String,
    #[serde(rename = "Value", deserialize_with = "required_option")]
    pub value: Option<String>,
    #[serde(rename = "Enabled")]
    pub enabled: bool,
    #[serde(rename = "Choices", deserialize_with = "required_option")]
    pub choices: Option<Vec<PanelPluginChoice>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelPluginChoice {
    #[serde(rename = "Value")]
    pub value: String,
    #[serde(rename = "Label")]
    pub label: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelThemeColor {
    #[serde(rename = "Surface")]
    pub surface: String,
    #[serde(rename = "Mode")]
    pub mode: String,
    #[serde(rename = "Token")]
    pub token: String,
    #[serde(rename = "Value")]
    pub value: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelThemeSnapshot {
    #[serde(rename = "Revision")]
    pub revision: i64,
    #[serde(rename = "Colors")]
    pub colors: Vec<PanelThemeColor>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelDetailedTelemetry {
    #[serde(rename = "Ec", deserialize_with = "required_option")]
    pub ec: Option<PanelEcTelemetry>,
    #[serde(rename = "Temperature", deserialize_with = "required_option")]
    pub temperature: Option<PanelThermalTelemetry>,
    #[serde(rename = "Overview", deserialize_with = "required_option")]
    pub overview: Option<PanelOverviewTelemetry>,
    #[serde(rename = "Power", deserialize_with = "required_option")]
    pub power: Option<PanelOverviewPower>,
    #[serde(rename = "Sampling", default)]
    pub sampling: Option<PanelSensorPlan>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelSensorPlan {
    #[serde(rename = "At")]
    pub at: String,
    #[serde(rename = "Demand")]
    pub demand: PanelPresentationDemand,
    #[serde(rename = "Generation")]
    pub generation: u64,
    #[serde(rename = "AllowGpu")]
    pub allow_gpu: bool,
    #[serde(rename = "SampleGpu")]
    pub sample_gpu: bool,
    #[serde(rename = "Discrete", deserialize_with = "required_option")]
    pub discrete: Option<bool>,
    #[serde(rename = "CoreCpu", deserialize_with = "required_option")]
    pub core_cpu: Option<i32>,
    #[serde(rename = "ProbeCaps")]
    pub probe_caps: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelEcTelemetry {
    #[serde(rename = "CpuFan", deserialize_with = "required_option")]
    pub cpu_fan: Option<i32>,
    #[serde(rename = "GpuFan", deserialize_with = "required_option")]
    pub gpu_fan: Option<i32>,
    #[serde(rename = "BatteryLimit", deserialize_with = "required_option")]
    pub battery_limit: Option<i32>,
    #[serde(rename = "FanBoost", deserialize_with = "required_option")]
    pub fan_boost: Option<bool>,
    #[serde(rename = "Status")]
    pub status: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelThermalTelemetry {
    #[serde(rename = "Cpu", deserialize_with = "required_option")]
    pub cpu: Option<i32>,
    #[serde(rename = "Gpu", deserialize_with = "required_option")]
    pub gpu: Option<i32>,
    #[serde(rename = "CpuSource")]
    pub cpu_source: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelOverviewTelemetry {
    #[serde(rename = "At")]
    pub at: String,
    #[serde(rename = "Fresh")]
    pub fresh: bool,
    #[serde(rename = "Reading")]
    pub reading: bool,
    #[serde(rename = "Cpu")]
    pub cpu: PanelOverviewCpu,
    #[serde(rename = "Gpu", deserialize_with = "required_option")]
    pub gpu: Option<PanelOverviewGpu>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelOverviewCpu {
    #[serde(rename = "Mhz", deserialize_with = "required_option")]
    pub mhz: Option<i32>,
    #[serde(rename = "Usage", deserialize_with = "required_option")]
    pub usage: Option<i32>,
    #[serde(rename = "PowerW", deserialize_with = "required_option")]
    pub power_w: Option<f64>,
    #[serde(rename = "PowerEstimated")]
    pub power_estimated: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelOverviewGpu {
    #[serde(rename = "Temperature", deserialize_with = "required_option")]
    pub temperature: Option<i32>,
    #[serde(rename = "CoreMhz", deserialize_with = "required_option")]
    pub core_mhz: Option<i32>,
    #[serde(rename = "MemoryMhz", deserialize_with = "required_option")]
    pub memory_mhz: Option<i32>,
    #[serde(rename = "Usage", deserialize_with = "required_option")]
    pub usage: Option<i32>,
    #[serde(rename = "MemoryTotalBytes", deserialize_with = "required_option")]
    pub memory_total_bytes: Option<u64>,
    #[serde(rename = "MemoryUsedBytes", deserialize_with = "required_option")]
    pub memory_used_bytes: Option<u64>,
    #[serde(rename = "PowerW", deserialize_with = "required_option")]
    pub power_w: Option<f64>,
    #[serde(rename = "AdapterName", deserialize_with = "required_option")]
    pub adapter_name: Option<String>,
    #[serde(rename = "AdapterKind", deserialize_with = "required_option")]
    pub adapter_kind: Option<String>,
    #[serde(rename = "SharedLimitBytes", deserialize_with = "required_option")]
    pub shared_limit_bytes: Option<u64>,
    #[serde(rename = "SharedUsedBytes", deserialize_with = "required_option")]
    pub shared_used_bytes: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelOverviewPower {
    #[serde(rename = "Mode")]
    pub mode: i32,
    #[serde(rename = "Pl1Watts", deserialize_with = "required_option")]
    pub pl1_watts: Option<i32>,
    #[serde(rename = "TgpWatts", deserialize_with = "required_option")]
    pub tgp_watts: Option<i32>,
    #[serde(rename = "BaseTgpWatts", deserialize_with = "required_option")]
    pub base_tgp_watts: Option<i32>,
    #[serde(rename = "MaximumBoostWatts", deserialize_with = "required_option")]
    pub maximum_boost_watts: Option<i32>,
    #[serde(rename = "Detail")]
    pub detail: String,
    #[serde(rename = "At")]
    pub at: String,
    #[serde(rename = "GpuTarget", default)]
    pub gpu_target: Option<PanelGpuTarget>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelGpuTarget {
    #[serde(rename = "BaseOffset", deserialize_with = "required_option")]
    pub base_offset: Option<i32>,
    #[serde(rename = "BoostOn", deserialize_with = "required_option")]
    pub boost_on: Option<bool>,
    #[serde(rename = "BoostWatts", deserialize_with = "required_option")]
    pub boost_watts: Option<i32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelViewDraft {
    #[serde(rename = "Page")]
    pub page: String,
    #[serde(rename = "LightingZone")]
    pub lighting_zone: String,
    #[serde(rename = "TuningReturnPage")]
    pub tuning_return_page: String,
    #[serde(rename = "TuningReturnMini")]
    pub tuning_return_mini: bool,
}

impl PanelViewDraft {
    pub fn valid(&self) -> bool { matches!(self.page.as_str(), "overview" | "display" | "power" | "devices" | "plugins" | "settings" | "minicustomization" | "sleep" | "lightingzone" | "tuning" | "color" | "osdsettings" | "storage" | "diagnostics" | "updates") && matches!(self.lighting_zone.as_str(), "keyboard" | "front" | "hinge" | "logo") && matches!(self.tuning_return_page.as_str(), "overview" | "display") }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelDraft {
    #[serde(rename = "Compact", default)]
    pub compact: bool,
    #[serde(rename = "BatteryLimit", default)]
    pub battery_limit: Option<i32>,
    #[serde(rename = "Keyboard", default)]
    pub keyboard: Option<PanelSetKeyboardRgb>,
    #[serde(rename = "Zones", default)]
    pub zones: Option<Vec<PanelSetLightingZone>>,
    #[serde(rename = "Color", default)]
    pub color: Option<PanelSetColor>,
    #[serde(rename = "Brightness", default)]
    pub brightness: Option<i32>,
    #[serde(rename = "Refresh", default)]
    pub refresh: Option<i32>,
    #[serde(rename = "Monochrome", default)]
    pub monochrome: Option<i32>,
    #[serde(rename = "Icc", default)]
    pub icc: Option<PanelApplyIcc>,
    #[serde(rename = "PowerPlan", default)]
    pub power_plan: Option<TransportGuid>,
    #[serde(rename = "OverviewDraft", default)]
    pub overview_draft: Option<Vec<String>>,
    #[serde(rename = "MiniDraft", default)]
    pub mini_draft: Option<PanelMiniLayout>,
    #[serde(rename = "ReplaceMiniLayout", default)]
    pub replace_mini_layout: bool,
    #[serde(rename = "Tuning", default)]
    pub tuning: Option<PanelTuningEditorDraft>,
    #[serde(rename = "View", default)]
    pub view: Option<PanelViewDraft>,
}

impl PanelDraft {
    pub fn valid(&self) -> bool { (self.battery_limit.is_none() || battery_limit(self.battery_limit)) && (self.keyboard.is_none() || self.keyboard.as_ref().is_some_and(|item| item.valid())) && (self.zones.is_none() || (self.zones.as_ref().is_some_and(|items| items.len() <= 3) && self.zones.as_ref().is_some_and(|items| items.iter().all(|item| item.valid())) && self.zones.as_ref().is_some_and(|items| items.iter().map(|item| &item.zone).collect::<std::collections::HashSet<_>>().len() == items.iter().map(|item| &item.zone).count()))) && (self.color.is_none() || (self.color.as_ref().is_some_and(|item| item.valid()) && self.color.as_ref().is_some_and(|item| !item.factory))) && (self.brightness.is_none() || self.brightness.is_some_and(|item| item >= 10 && item <= 100)) && (self.refresh.is_none() || self.refresh.is_some_and(|item| item > 1)) && (self.monochrome.is_none() || self.monochrome.is_some_and(|item| item >= 0 && item <= 255)) && (self.icc.is_none() || self.icc.as_ref().is_some_and(|item| item.valid())) && (self.power_plan.is_none() || self.power_plan.as_ref().is_some_and(|item| !item.empty())) && (self.overview_draft.is_none() || overview_items(self.overview_draft.as_deref())) && (if self.mini_draft.is_none() { !self.replace_mini_layout } else { self.mini_draft.as_ref().is_some_and(|item| item.valid()) }) && (self.tuning.is_none() || self.tuning.as_ref().is_some_and(|item| item.valid())) && (self.view.is_none() || self.view.as_ref().is_some_and(|item| item.valid())) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelSnapshot {
    #[serde(rename = "Revision")]
    pub revision: i64,
    #[serde(rename = "Ready")]
    pub ready: bool,
    #[serde(rename = "Active")]
    pub active: bool,
    #[serde(rename = "Mode", deserialize_with = "required_option")]
    pub mode: Option<i32>,
    #[serde(rename = "CanSelectMode")]
    pub can_select_mode: bool,
    #[serde(rename = "CanSetBatteryLimit")]
    pub can_set_battery_limit: bool,
    #[serde(rename = "CanToggleFanBoost")]
    pub can_toggle_fan_boost: bool,
    #[serde(rename = "BatteryLimit", deserialize_with = "required_option")]
    pub battery_limit: Option<i32>,
    #[serde(rename = "FanBoost", deserialize_with = "required_option")]
    pub fan_boost: Option<bool>,
    #[serde(rename = "RequestedFanBoost", deserialize_with = "required_option")]
    pub requested_fan_boost: Option<bool>,
    #[serde(rename = "KeepAwake")]
    pub keep_awake: bool,
    #[serde(rename = "WaitingForTakeover")]
    pub waiting_for_takeover: bool,
    #[serde(rename = "Gpu")]
    pub gpu: PanelGpuSnapshot,
    #[serde(rename = "Switches")]
    pub switches: PanelSwitchSnapshot,
    #[serde(rename = "Display")]
    pub display: PanelDisplaySnapshot,
    #[serde(rename = "RunningBackgroundPlugins")]
    pub running_background_plugins: i32,
    #[serde(rename = "Osd")]
    pub osd: PanelOsdSnapshot,
    #[serde(rename = "PluginRevision")]
    pub plugin_revision: i64,
    #[serde(rename = "Preferences")]
    pub preferences: PanelPreferenceSnapshot,
    #[serde(rename = "Layouts")]
    pub layouts: PanelLayouts,
    #[serde(rename = "LowRefreshOnBattery")]
    pub low_refresh_on_battery: bool,
    #[serde(rename = "SystemSummary", default)]
    pub system_summary: Option<PanelSystemSummary>,
    #[serde(rename = "Device", default)]
    pub device: Option<PanelDeviceInfo>,
    #[serde(rename = "Details", default)]
    pub details: Option<PanelDetailedTelemetry>,
    #[serde(rename = "Theme", default)]
    pub theme: Option<PanelThemeSnapshot>,
    #[serde(rename = "PluginCatalogRevision", default)]
    pub plugin_catalog_revision: i64,
    #[serde(rename = "Update", default)]
    pub update: Option<PanelUpdateSnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelGpuSnapshot {
    #[serde(rename = "Fresh")]
    pub fresh: bool,
    #[serde(rename = "Declared")]
    pub declared: bool,
    #[serde(rename = "FirmwareMode")]
    pub firmware_mode: i32,
    #[serde(rename = "RuntimeMode")]
    pub runtime_mode: i32,
    #[serde(rename = "RestartPending")]
    pub restart_pending: bool,
    #[serde(rename = "Integrated")]
    pub integrated: bool,
    #[serde(rename = "Hybrid")]
    pub hybrid: bool,
    #[serde(rename = "Discrete")]
    pub discrete: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelSwitchSnapshot {
    #[serde(rename = "Camera", deserialize_with = "required_option")]
    pub camera: Option<bool>,
    #[serde(rename = "Microphone", deserialize_with = "required_option")]
    pub microphone: Option<bool>,
    #[serde(rename = "WinLock", deserialize_with = "required_option")]
    pub win_lock: Option<bool>,
    #[serde(rename = "Wifi", deserialize_with = "required_option")]
    pub wifi: Option<bool>,
    #[serde(rename = "Bluetooth", deserialize_with = "required_option")]
    pub bluetooth: Option<bool>,
    #[serde(rename = "Touchpad", deserialize_with = "required_option")]
    pub touchpad: Option<bool>,
    #[serde(rename = "FnLock", deserialize_with = "required_option")]
    pub fn_lock: Option<bool>,
    #[serde(rename = "CameraAvailable", default)]
    pub camera_available: bool,
    #[serde(rename = "MonochromeLevel", default)]
    pub monochrome_level: Option<i32>,
    #[serde(rename = "MonochromeAt", default)]
    pub monochrome_at: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelDisplaySnapshot {
    #[serde(rename = "Hertz", deserialize_with = "required_option")]
    pub hertz: Option<i32>,
    #[serde(rename = "Rates")]
    pub rates: Vec<i32>,
    #[serde(rename = "Brightness", deserialize_with = "required_option")]
    pub brightness: Option<i32>,
    #[serde(rename = "Active")]
    pub active: bool,
    #[serde(rename = "Width")]
    pub width: i32,
    #[serde(rename = "Height")]
    pub height: i32,
    #[serde(rename = "Device", deserialize_with = "required_option")]
    pub device: Option<String>,
    #[serde(rename = "Panel", deserialize_with = "required_option")]
    pub panel: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelRefreshTrial {
    #[serde(rename = "Id")]
    pub id: TransportGuid,
    #[serde(rename = "Target")]
    pub target: i32,
    #[serde(rename = "Deadline")]
    pub deadline: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelOsdSnapshot {
    #[serde(rename = "Enabled")]
    pub enabled: bool,
    #[serde(rename = "Appearance")]
    pub appearance: PanelOsdAppearance,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelOsdAppearance {
    #[serde(rename = "Theme")]
    pub theme: String,
    #[serde(rename = "Scale")]
    pub scale: i32,
    #[serde(rename = "Position")]
    pub position: String,
    #[serde(rename = "Motion")]
    pub motion: String,
}

impl PanelOsdAppearance {
    pub fn valid(&self) -> bool { matches!(self.theme.as_str(), "cinema" | "fade" | "pill") && matches!(self.scale, 80 | 100 | 120 | 140) && matches!(self.position.as_str(), "top-left" | "bottom-center" | "center") && matches!(self.motion.as_str(), "fast" | "normal" | "slow" | "off") }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelRequest {
    #[serde(rename = "Version")]
    pub version: i32,
    #[serde(rename = "Id")]
    pub id: i64,
    #[serde(rename = "Operation")]
    pub operation: PanelOperation,
    #[serde(rename = "Value", default)]
    pub value: Option<i32>,
    #[serde(rename = "Draft", default)]
    pub draft: Option<PanelDraft>,
    #[serde(rename = "Expected", default)]
    pub expected: Option<i32>,
    #[serde(rename = "TrialId", default)]
    pub trial_id: Option<TransportGuid>,
    #[serde(rename = "ObservedWake", default)]
    pub observed_wake: Option<i64>,
    #[serde(rename = "OsdAppearance", default)]
    pub osd_appearance: Option<PanelOsdAppearance>,
    #[serde(rename = "Desktop", default)]
    pub desktop: Option<PanelDesktopRequest>,
    #[serde(rename = "Plugin", default)]
    pub plugin: Option<PanelPluginRequest>,
    #[serde(rename = "Preference", default)]
    pub preference: Option<PanelPreferenceRequest>,
    #[serde(rename = "Layout", default)]
    pub layout: Option<PanelLayoutEdit>,
    #[serde(rename = "Demand", default)]
    pub demand: Option<PanelPresentationDemand>,
    #[serde(rename = "Tuning", default)]
    pub tuning: Option<PanelTuningRequest>,
    #[serde(rename = "Maintenance", default)]
    pub maintenance: Option<PanelMaintenanceRequest>,
    #[serde(rename = "Application", default)]
    pub application: Option<PanelApplicationRequest>,
    #[serde(rename = "FrontendLease", default)]
    pub frontend_lease: Option<i64>,
    #[serde(rename = "Frontend", default)]
    pub frontend: Option<PanelFrontendRequest>,
}

impl PanelRequest {
    pub fn valid(&self) -> bool { self.arguments() && self.valid_details() }
    pub fn valid_details(&self) -> bool { (self.trial_id.is_none() || self.trial_id.as_ref().is_some_and(|item| !item.empty())) && (self.draft.is_none() || self.draft.as_ref().is_some_and(|item| item.valid())) && (self.frontend.is_none() || self.frontend.as_ref().is_some_and(|item| item.valid())) && (self.tuning.is_none() || self.tuning.as_ref().is_some_and(|item| item.valid())) && (self.maintenance.is_none() || self.maintenance.as_ref().is_some_and(|item| item.valid())) && (self.application.is_none() || self.application.as_ref().is_some_and(|item| item.valid())) && (self.layout.is_none() || self.layout.as_ref().is_some_and(|item| item.valid())) && (self.preference.is_none() || self.preference.as_ref().is_some_and(|item| item.valid())) && (self.plugin.is_none() || self.plugin.as_ref().is_some_and(|item| item.valid())) && (self.desktop.is_none() || self.desktop.as_ref().is_some_and(|item| item.valid())) && (self.osd_appearance.is_none() || self.osd_appearance.as_ref().is_some_and(|item| item.valid())) }
    fn arguments(&self) -> bool { (self.version == REVISION) && (self.id > 0) && (if matches!(self.operation.0, 37) { self.frontend_arguments() } else { self.frontend.is_none() && self.frontend_lease.is_some_and(|item| item > 0) }) && (if matches!(self.operation.0, 33) { self.demand.is_some_and(|item| item.is_defined()) } else { self.demand.is_none() }) && (matches!(self.operation.0, 34) == (!self.tuning.is_none())) && (matches!(self.operation.0, 35) == (!self.maintenance.is_none())) && (matches!(self.operation.0, 36) == (!self.application.is_none())) && (matches!(self.operation.0, 30) == (!self.layout.is_none())) && (matches!(self.operation.0, 29) == (!self.preference.is_none())) && (matches!(self.operation.0, 28) == (!self.plugin.is_none())) && (matches!(self.operation.0, 27) == (!self.desktop.is_none())) && (matches!(self.operation.0, 26) == (!self.osd_appearance.is_none())) && (if matches!(self.operation.0, 7) { self.observed_wake.is_some_and(|item| item >= 0) } else { self.observed_wake.is_none() }) && ((!self.trial_id.is_none()) == matches!(self.operation.0, 21 | 22)) && (match self.operation.0 { 3 => self.value.is_some_and(|item| matches!(item, 1 | 2 | 3 | 4)) && self.draft.is_none() && self.expected.is_none(), 9 => self.value.is_some_and(|item| matches!(item, 1 | 2 | 3)) && self.draft.is_none() && self.expected.is_some_and(|item| matches!(item, 1 | 2 | 3)), 4 => battery_limit(self.value) && self.draft.is_none() && self.expected.is_none(), 19 => self.value.is_some_and(|item| item >= 10 && item <= 100) && self.draft.is_none() && self.expected.is_none(), 25 | 32 => self.value.is_some_and(|item| matches!(item, 0 | 1)) && self.draft.is_none() && self.expected.is_none(), 20 => self.value.is_some_and(|item| item > 1) && self.expected.is_some_and(|item| item > 1) && (!(self.value == self.expected)) && self.draft.is_none(), 21 | 22 => self.value.is_none() && self.draft.is_none() && self.expected.is_none(), 7 => self.value.is_none() && self.expected.is_none() && (!self.draft.is_none()), 37 => true, 1 | 2 | 5 | 6 | 8 | 10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 18 | 23 | 24 | 26 | 27 | 28 | 29 | 30 | 31 | 33 | 34 | 35 | 36 => self.value.is_none() && self.draft.is_none() && self.expected.is_none(), _ => false }) }
    fn frontend_arguments(&self) -> bool { self.frontend.as_ref().is_some_and(|item| item.valid()) && self.value.is_none() && self.expected.is_none() && self.trial_id.is_none() && self.observed_wake.is_none() && self.demand.is_none() && self.osd_appearance.is_none() && self.desktop.is_none() && self.plugin.is_none() && self.preference.is_none() && self.layout.is_none() && self.tuning.is_none() && self.maintenance.is_none() && self.application.is_none() && (if self.frontend.as_ref().is_some_and(|item| matches!(item.action.0, 3)) { self.frontend_lease.is_some_and(|item| item > 0) } else { self.frontend_lease.is_none() }) && (if self.frontend.as_ref().is_some_and(|item| matches!(item.action.0, 2)) { self.draft.as_ref().is_some_and(|item| item.valid()) } else { self.draft.is_none() }) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelFrame {
    #[serde(rename = "Version")]
    pub version: i32,
    #[serde(rename = "Kind")]
    pub kind: PanelFrameKind,
    #[serde(rename = "RequestId", default)]
    pub request_id: i64,
    #[serde(rename = "Snapshot", default)]
    pub snapshot: Option<PanelSnapshot>,
    #[serde(rename = "Outcome", default)]
    pub outcome: Option<PanelOutcome>,
    #[serde(rename = "Message", default)]
    pub message: Option<String>,
    #[serde(rename = "Draft", default)]
    pub draft: Option<PanelDraft>,
    #[serde(rename = "Trial", default)]
    pub trial: Option<PanelRefreshTrial>,
    #[serde(rename = "Wake", default)]
    pub wake: Option<i64>,
    #[serde(rename = "Desktop", default)]
    pub desktop: Option<PanelDesktopSnapshot>,
    #[serde(rename = "Plugins", default)]
    pub plugins: Option<PanelPluginSnapshot>,
    #[serde(rename = "WakeTarget", default)]
    pub wake_target: PanelWakeTarget,
    #[serde(rename = "Tuning", default)]
    pub tuning: Option<PanelTuningSnapshot>,
    #[serde(rename = "Destination", default)]
    pub destination: Option<PanelPluginDestination>,
    #[serde(rename = "Maintenance", default)]
    pub maintenance: Option<PanelMaintenanceReply>,
    #[serde(rename = "Application", default)]
    pub application: Option<PanelApplicationReply>,
    #[serde(rename = "Presentation", default)]
    pub presentation: Option<PanelFrontendState>,
    #[serde(rename = "ResultFacts", default)]
    pub result_facts: Option<PanelResultFacts>,
}

impl PanelFrame {
    pub fn valid(&self) -> bool { (self.version == REVISION) && (if matches!(self.kind.0, 1 | 7) { self.presentation.as_ref().is_some_and(|item| item.valid()) } else { self.presentation.is_none() }) && ((self.desktop.is_none() && self.plugins.is_none()) || (matches!(self.kind.0, 4) && (self.desktop.is_none() || self.plugins.is_none()))) && (self.tuning.is_none() || (matches!(self.kind.0, 4) && self.desktop.is_none() && self.plugins.is_none())) && (self.maintenance.is_none() || (matches!(self.kind.0, 4) && self.desktop.is_none() && self.plugins.is_none() && self.tuning.is_none())) && (self.application.is_none() || (matches!(self.kind.0, 4) && self.desktop.is_none() && self.plugins.is_none() && self.tuning.is_none() && self.maintenance.is_none())) && (if matches!(self.kind.0, 5) { self.destination.is_some_and(|item| item.is_defined()) } else { self.destination.is_none() }) && self.wake_target.is_defined() && (matches!(self.wake_target.0, 0) || matches!(self.kind.0, 1 | 3)) && (self.snapshot.is_none() || self.snapshot.as_ref().is_some_and(|item| item.osd.appearance.valid() && item.preferences.valid() && (item.layouts.mini.valid() && overview_items(Some(item.layouts.overview.as_slice()))))) && (self.outcome.is_some_and(|item| matches!(item.0, 8)) == (!self.trial.is_none())) && (match self.kind.0 { 1 => (self.request_id == 0) && (!self.snapshot.is_none()) && self.draft.as_ref().is_some_and(|item| item.valid()) && self.outcome.is_none() && self.wake.is_some_and(|item| item >= 0), 2 => (self.request_id == 0) && (!self.snapshot.is_none()) && self.draft.is_none() && self.outcome.is_none() && self.wake.is_none(), 3 => (self.request_id == 0) && self.snapshot.is_none() && self.draft.is_none() && self.outcome.is_none() && self.wake.is_some_and(|item| item > 0), 5 => (self.request_id == 0) && self.snapshot.is_none() && self.draft.is_none() && self.outcome.is_none() && self.wake.is_none(), 6 => ((self.request_id == 0) && self.snapshot.is_none() && self.draft.is_none() && self.outcome.is_none() && self.wake.is_none()) && self.message.as_ref().is_some_and(|text| (1..=4096).contains(&text.encode_utf16().count())), 4 => (self.request_id > 0) && self.outcome.is_some_and(|item| item.is_defined()) && self.draft.is_none() && self.wake.is_none(), 7 => (self.request_id == 0) && self.outcome.is_none() && self.wake.is_none() && (self.draft.is_none() || self.draft.as_ref().is_some_and(|item| item.valid())), _ => false }) && (self.result_facts.is_none() || (matches!(self.kind.0, 4) && self.result_facts.as_ref().is_some_and(|item| item.valid()))) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelPersistenceFact {
    #[serde(rename = "State")]
    pub state: PanelPersistenceState,
    #[serde(rename = "Target", default)]
    pub target: Option<PanelPersistenceTarget>,
    #[serde(rename = "WriteAttempted", default)]
    pub write_attempted: Option<bool>,
}

impl PanelPersistenceFact {
    pub fn valid(&self) -> bool { self.state.is_defined() && (match self.state.0 { 1 | 2 | 5 => self.target.is_none() && self.write_attempted.is_none(), 3 => self.target.is_some_and(|item| item.is_defined()) && self.write_attempted.is_none(), 4 => self.target.is_some_and(|item| item.is_defined()) && (!self.write_attempted.is_none()), _ => false }) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelResultFacts {
    #[serde(rename = "Settlement")]
    pub settlement: PanelRequestSettlement,
    #[serde(rename = "Device")]
    pub device: PanelDeviceExecution,
    #[serde(rename = "Persistence")]
    pub persistence: PanelPersistenceFact,
    #[serde(rename = "ReadbackObserved", default)]
    pub readback_observed: Option<i32>,
    #[serde(rename = "GpuReadback", default)]
    pub gpu_readback: Option<PanelGpuReadbackStage>,
    #[serde(rename = "Error", default)]
    pub error: Option<String>,
    #[serde(rename = "Warning", default)]
    pub warning: Option<String>,
}

impl PanelResultFacts {
    pub fn valid(&self) -> bool { self.settlement.is_defined() && self.device.is_defined() && self.persistence.valid() && (match self.settlement.0 { 1 => matches!(self.device.0, 2 | 3 | 4 | 5 | 6) && matches!(self.persistence.state.0, 1 | 2 | 3 | 4), 2 | 3 | 4 | 8 | 9 => matches!(self.device.0, 1) && matches!(self.persistence.state.0, 2) && self.readback_observed.is_none() && self.gpu_readback.is_none(), 5 | 6 | 7 => matches!(self.device.0, 6) && matches!(self.persistence.state.0, 5) && self.readback_observed.is_none() && self.gpu_readback.is_none(), _ => false }) && (self.readback_observed.is_none() || (matches!(self.device.0, 3) && self.readback_observed.is_some_and(|item| item >= 0 && item <= 255))) && (self.gpu_readback.is_none() || (self.gpu_readback.is_some_and(|item| item.is_defined()) && matches!(self.settlement.0, 1) && matches!(self.device.0, 4 | 6))) && (self.error.is_none() || (self.error.as_ref().is_some_and(|text| (1..=1024).contains(&text.encode_utf16().count())) && self.error.as_deref().is_some_and(|text| !text.contains('\0')) && self.error.is_some())) && (self.warning.is_none() || (self.warning.as_ref().is_some_and(|text| (1..=1024).contains(&text.encode_utf16().count())) && self.warning.as_deref().is_some_and(|text| !text.contains('\0')) && self.warning.is_some())) }
}

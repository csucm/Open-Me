// Generated VisualBoundary1; DO NOT EDIT.
use serde::{Deserialize, Serialize};
use super::panel_models::*;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct VisualAction(pub i32);
impl VisualAction { pub fn is_defined(self)->bool { matches!(self.0, 1 | 2 | 3 | 4 | 5 | 6) } }
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct VisualMode(pub i32);
impl VisualMode { pub fn is_defined(self)->bool { matches!(self.0, 1 | 2 | 3 | 4) } }
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WindowStatus(pub i32);
impl WindowStatus { pub fn is_defined(self)->bool { matches!(self.0, 0 | 1 | 2 | 3) } }
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RetireMode(pub i32);
impl RetireMode { pub fn is_defined(self)->bool { matches!(self.0, 0 | 1 | 2) } }
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Reason(pub i32);
impl Reason { pub fn is_defined(self)->bool { matches!(self.0, 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 18) } }
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Endpoint(pub i32);
impl Endpoint { pub fn is_defined(self)->bool { matches!(self.0, 0 | 1) } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rect {
#[serde(rename="X")]
pub x: i32,
#[serde(rename="Y")]
pub y: i32,
#[serde(rename="Width")]
pub width: i32,
#[serde(rename="Height")]
pub height: i32,
}
impl Rect { pub fn valid(&self)->bool { (self.width > 0) && (self.height > 0) && ((self.x as i64)+(self.width as i64)<=i32::MAX as i64 && (self.y as i64)+(self.height as i64)<=i32::MAX as i64) } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Geometry {
#[serde(rename="GeometrySeq")]
pub geometry_seq: i64,
#[serde(rename="Outer")]
pub outer: Rect,
#[serde(rename="Content")]
pub content: Rect,
#[serde(rename="Dpi")]
pub dpi: u32,
#[serde(rename="Zoom")]
pub zoom: bool,
#[serde(rename="Iconic")]
pub iconic: bool,
#[serde(rename="Visible")]
pub visible: bool,
}
impl Geometry { pub fn valid(&self)->bool { (self.geometry_seq > 0) && self.outer.valid() && self.content.valid() && (self.dpi > 0) } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Participant {
#[serde(rename="ConnectionGeneration")]
pub connection_generation: i64,
#[serde(rename="RegistrationId")]
pub registration_id: i64,
#[serde(rename="GeometrySeq")]
pub geometry_seq: i64,
#[serde(rename="ContextSeq")]
pub context_seq: i64,
#[serde(rename="Outer")]
pub outer: Rect,
#[serde(rename="Content")]
pub content: Rect,
#[serde(rename="Dpi")]
pub dpi: u32,
#[serde(rename="Zoom")]
pub zoom: bool,
}
impl Participant { pub fn valid(&self)->bool { (self.connection_generation > 0) && (self.registration_id > 0) && (self.geometry_seq > 0) && (self.context_seq > 0) && self.outer.valid() && self.content.valid() && (self.dpi > 0) } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegisterWindowBody {
#[serde(rename="WindowBits")]
pub window_bits: u64,
#[serde(rename="ThreadId")]
pub thread_id: u32,
#[serde(rename="ProcessCreationFileTime")]
pub process_creation_file_time: u64,
#[serde(rename="AdapterGeneration")]
pub adapter_generation: i64,
#[serde(rename="QpcFrequency")]
pub qpc_frequency: i64,
#[serde(rename="Geometry")]
pub geometry: Geometry,
#[serde(rename="MotionEnabled")]
pub motion_enabled: bool,
}
impl RegisterWindowBody { pub fn valid(&self)->bool { (self.window_bits > 0) && (self.thread_id > 0) && (self.adapter_generation == 1) && (self.qpc_frequency > 0) && self.geometry.valid() && self.geometry.geometry_seq == 1 } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeometryBody {
#[serde(rename="RegistrationId")]
pub registration_id: i64,
#[serde(rename="Geometry")]
pub geometry: Geometry,
#[serde(rename="MotionEnabled")]
pub motion_enabled: bool,
}
impl GeometryBody { pub fn valid(&self)->bool { (self.registration_id > 0) && self.geometry.valid() } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentPreparedBody {
#[serde(rename="RegistrationId")]
pub registration_id: i64,
#[serde(rename="GeometrySeq")]
pub geometry_seq: i64,
#[serde(rename="ContextSeq")]
pub context_seq: i64,
#[serde(rename="MotionEnabled")]
pub motion_enabled: bool,
}
impl ContentPreparedBody { pub fn valid(&self)->bool { (self.registration_id > 0) && (self.geometry_seq > 0) && (self.context_seq > 0) } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReverseIntentBody {
#[serde(rename="RegistrationId")]
pub registration_id: i64,
#[serde(rename="RenderSequence")]
pub render_sequence: i64,
#[serde(rename="TargetMini")]
pub target_mini: bool,
}
impl ReverseIntentBody { pub fn valid(&self)->bool { (self.registration_id > 0) && (self.render_sequence > 0) } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EndBody {
#[serde(rename="RegistrationId")]
pub registration_id: i64,
#[serde(rename="RenderSequence")]
pub render_sequence: i64,
#[serde(rename="Hidden")]
pub hidden: bool,
#[serde(rename="Reason")]
pub reason: Reason,
}
impl EndBody { pub fn valid(&self)->bool { (self.registration_id > 0) && (self.render_sequence > 0) && (self.reason.0 == 3) } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AbortBody {
#[serde(rename="RegistrationId")]
pub registration_id: i64,
#[serde(rename="RenderSequence")]
pub render_sequence: i64,
#[serde(rename="Hidden")]
pub hidden: bool,
#[serde(rename="Reason")]
pub reason: Reason,
}
impl AbortBody { pub fn valid(&self)->bool { (self.registration_id >= 0) && (self.render_sequence >= 0) && self.reason.is_defined() && ((self.render_sequence>0 && self.registration_id>0) || (self.render_sequence==0 && matches!(self.reason.0,7|16|17))) } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegisterWindowControl {
#[serde(rename="VisualContract")]
pub visual_contract: i32,
#[serde(rename="ConnectionGeneration")]
pub connection_generation: i64,
#[serde(rename="ControlSeq")]
pub control_seq: i64,
#[serde(rename="Epoch")]
pub epoch: i64,
#[serde(rename="Action")]
pub action: VisualAction,
#[serde(rename="ObservedQpc")]
pub observed_qpc: i64,
#[serde(rename="Body")]
pub body: RegisterWindowBody,
}
impl RegisterWindowControl { pub fn valid(&self)->bool { (self.visual_contract == 1) && (self.connection_generation > 0) && (self.control_seq > 0) && (self.epoch > 0) && (self.action.0 == 1) && (self.observed_qpc >= 0) && self.body.valid() } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeometryControl {
#[serde(rename="VisualContract")]
pub visual_contract: i32,
#[serde(rename="ConnectionGeneration")]
pub connection_generation: i64,
#[serde(rename="ControlSeq")]
pub control_seq: i64,
#[serde(rename="Epoch")]
pub epoch: i64,
#[serde(rename="Action")]
pub action: VisualAction,
#[serde(rename="ObservedQpc")]
pub observed_qpc: i64,
#[serde(rename="Body")]
pub body: GeometryBody,
}
impl GeometryControl { pub fn valid(&self)->bool { (self.visual_contract == 1) && (self.connection_generation > 0) && (self.control_seq > 0) && (self.epoch > 0) && (self.action.0 == 2) && (self.observed_qpc >= 0) && self.body.valid() } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentPreparedControl {
#[serde(rename="VisualContract")]
pub visual_contract: i32,
#[serde(rename="ConnectionGeneration")]
pub connection_generation: i64,
#[serde(rename="ControlSeq")]
pub control_seq: i64,
#[serde(rename="Epoch")]
pub epoch: i64,
#[serde(rename="Action")]
pub action: VisualAction,
#[serde(rename="ObservedQpc")]
pub observed_qpc: i64,
#[serde(rename="Body")]
pub body: ContentPreparedBody,
}
impl ContentPreparedControl { pub fn valid(&self)->bool { (self.visual_contract == 1) && (self.connection_generation > 0) && (self.control_seq > 0) && (self.epoch > 0) && (self.action.0 == 3) && (self.observed_qpc >= 0) && self.body.valid() } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReverseIntentControl {
#[serde(rename="VisualContract")]
pub visual_contract: i32,
#[serde(rename="ConnectionGeneration")]
pub connection_generation: i64,
#[serde(rename="ControlSeq")]
pub control_seq: i64,
#[serde(rename="Epoch")]
pub epoch: i64,
#[serde(rename="Action")]
pub action: VisualAction,
#[serde(rename="ObservedQpc")]
pub observed_qpc: i64,
#[serde(rename="Body")]
pub body: ReverseIntentBody,
}
impl ReverseIntentControl { pub fn valid(&self)->bool { (self.visual_contract == 1) && (self.connection_generation > 0) && (self.control_seq > 0) && (self.epoch > 0) && (self.action.0 == 4) && (self.observed_qpc >= 0) && self.body.valid() } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EndControl {
#[serde(rename="VisualContract")]
pub visual_contract: i32,
#[serde(rename="ConnectionGeneration")]
pub connection_generation: i64,
#[serde(rename="ControlSeq")]
pub control_seq: i64,
#[serde(rename="Epoch")]
pub epoch: i64,
#[serde(rename="Action")]
pub action: VisualAction,
#[serde(rename="ObservedQpc")]
pub observed_qpc: i64,
#[serde(rename="Body")]
pub body: EndBody,
}
impl EndControl { pub fn valid(&self)->bool { (self.visual_contract == 1) && (self.connection_generation > 0) && (self.control_seq > 0) && (self.epoch > 0) && (self.action.0 == 5) && (self.observed_qpc >= 0) && self.body.valid() } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AbortControl {
#[serde(rename="VisualContract")]
pub visual_contract: i32,
#[serde(rename="ConnectionGeneration")]
pub connection_generation: i64,
#[serde(rename="ControlSeq")]
pub control_seq: i64,
#[serde(rename="Epoch")]
pub epoch: i64,
#[serde(rename="Action")]
pub action: VisualAction,
#[serde(rename="ObservedQpc")]
pub observed_qpc: i64,
#[serde(rename="Body")]
pub body: AbortBody,
}
impl AbortControl { pub fn valid(&self)->bool { (self.visual_contract == 1) && (self.connection_generation > 0) && (self.control_seq > 0) && (self.epoch > 0) && (self.action.0 == 6) && (self.observed_qpc >= 0) && self.body.valid() } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BeginEdge {
#[serde(rename="Mode")]
pub mode: VisualMode,
#[serde(rename="RenderSequence")]
pub render_sequence: i64,
#[serde(rename="StartProgress")]
pub start_progress: f64,
#[serde(rename="TargetMini")]
pub target_mini: bool,
#[serde(rename="QpcStart")]
pub qpc_start: i64,
#[serde(rename="QpcFrequency")]
pub qpc_frequency: i64,
#[serde(rename="DeadlineQpc")]
pub deadline_qpc: i64,
#[serde(rename="Rate")]
pub rate: f64,
#[serde(rename="SourceDpi")]
pub source_dpi: u32,
#[serde(rename="Full")]
pub full: Participant,
#[serde(rename="Mini")]
pub mini: Participant,
}
impl BeginEdge { pub fn valid(&self)->bool { (self.mode.0 == 1) && (self.render_sequence > 0) && (self.start_progress >= 0.0 && self.start_progress <= 1.0) && (self.qpc_frequency > 0) && (self.qpc_start >= 0) && (self.deadline_qpc > 0) && (self.rate == 1.5 || self.rate == 1.0 || self.rate == 0.625) && (self.source_dpi > 0) && self.full.valid() && self.mini.valid() && self.deadline_qpc>=self.qpc_start && self.full.connection_generation!=self.mini.connection_generation } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoldEdge {
#[serde(rename="Mode")]
pub mode: VisualMode,
#[serde(rename="RenderSequence")]
pub render_sequence: i64,
#[serde(rename="StartProgress")]
pub start_progress: f64,
#[serde(rename="TargetMini")]
pub target_mini: bool,
#[serde(rename="QpcStart")]
pub qpc_start: i64,
#[serde(rename="QpcFrequency")]
pub qpc_frequency: i64,
#[serde(rename="DeadlineQpc")]
pub deadline_qpc: i64,
#[serde(rename="Rate")]
pub rate: f64,
#[serde(rename="SourceDpi")]
pub source_dpi: u32,
#[serde(rename="Full")]
pub full: Participant,
#[serde(rename="Mini")]
pub mini: Participant,
#[serde(rename="Reason")]
pub reason: Reason,
}
impl HoldEdge { pub fn valid(&self)->bool { (self.mode.0 == 2) && (self.render_sequence > 0) && (self.start_progress >= 0.0 && self.start_progress <= 1.0) && (self.qpc_frequency > 0) && (self.qpc_start >= 0) && (self.deadline_qpc > 0) && (self.rate == 1.5 || self.rate == 1.0 || self.rate == 0.625) && (self.source_dpi > 0) && self.full.valid() && self.mini.valid() && self.deadline_qpc>=self.qpc_start && self.full.connection_generation!=self.mini.connection_generation && self.reason.is_defined() } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoMotionEdge {
#[serde(rename="Mode")]
pub mode: VisualMode,
#[serde(rename="RenderSequence")]
pub render_sequence: i64,
#[serde(rename="Endpoint")]
pub endpoint: Endpoint,
#[serde(rename="Reason")]
pub reason: Reason,
}
impl NoMotionEdge { pub fn valid(&self)->bool { (self.mode.0 == 3) && (self.render_sequence > 0) && (self.endpoint.0 >= 0 && self.endpoint.0 <= 1) && self.reason.is_defined() } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AbortEdge {
#[serde(rename="Mode")]
pub mode: VisualMode,
#[serde(rename="RenderSequence")]
pub render_sequence: i64,
#[serde(rename="Endpoint")]
pub endpoint: Endpoint,
#[serde(rename="Reason")]
pub reason: Reason,
}
impl AbortEdge { pub fn valid(&self)->bool { (self.mode.0 == 4) && (self.render_sequence > 0) && (self.endpoint.0 >= 0 && self.endpoint.0 <= 1) && self.reason.is_defined() } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresentationAtomic {
#[serde(rename="Version")]
pub version: i32,
#[serde(rename="Kind")]
pub kind: i32,
#[serde(rename="StateSeq")]
pub state_seq: i64,
#[serde(rename="ConnectionGeneration")]
pub connection_generation: i64,
#[serde(rename="Presentation")]
pub presentation: PanelFrontendState,
#[serde(rename="WindowStatus")]
pub window_status: WindowStatus,
#[serde(rename="RegistrationId")]
pub registration_id: i64,
#[serde(rename="GeometrySeq")]
pub geometry_seq: i64,
#[serde(rename="PreparedContextSeq")]
pub prepared_context_seq: i64,
#[serde(rename="RetireMode")]
pub retire_mode: RetireMode,
#[serde(rename="Visual")]
pub visual: VisualEdge,
#[serde(rename="TailDeadlineQpc", default, skip_serializing_if="Option::is_none")]
pub tail_deadline_qpc: Option<i64>,
}
impl PresentationAtomic { pub fn valid(&self)->bool { (self.version == 15) && (self.kind == 7) && (self.state_seq > 0) && (self.connection_generation > 0) && self.presentation.valid() && self.window_status.is_defined() && self.retire_mode.is_defined() && self.visual.valid() && valid_atomic(self) } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresentationContext {
#[serde(rename="Version")]
pub version: i32,
#[serde(rename="Kind")]
pub kind: i32,
#[serde(rename="ConnectionGeneration")]
pub connection_generation: i64,
#[serde(rename="Epoch")]
pub epoch: i64,
#[serde(rename="ContextSeq")]
pub context_seq: i64,
#[serde(rename="Snapshot")]
pub snapshot: PanelSnapshot,
#[serde(rename="Draft")]
pub draft: PanelDraft,
}
impl PresentationContext { pub fn valid(&self)->bool { (self.version == 15) && (self.kind == 8) && (self.connection_generation > 0) && (self.epoch > 0) && (self.context_seq > 0) && (self.snapshot.osd.appearance.valid() && self.snapshot.preferences.valid() && (self.snapshot.layouts.mini.valid() && overview_items(Some(self.snapshot.layouts.overview.as_slice())))) && self.draft.valid() } }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualAttached {
#[serde(rename="Version")]
pub version: i32,
#[serde(rename="Kind")]
pub kind: i32,
#[serde(rename="Snapshot")]
pub snapshot: PanelSnapshot,
#[serde(rename="Draft")]
pub draft: PanelDraft,
#[serde(rename="Wake")]
pub wake: i64,
#[serde(rename="WakeTarget")]
pub wake_target: PanelWakeTarget,
#[serde(rename="Presentation")]
pub presentation: PanelFrontendState,
#[serde(rename="Profile")]
pub profile: String,
#[serde(rename="VisualContract")]
pub visual_contract: i32,
#[serde(rename="ConnectionGeneration")]
pub connection_generation: i64,
#[serde(rename="ProcessCreationFileTime")]
pub process_creation_file_time: u64,
#[serde(rename="ContextSeq")]
pub context_seq: i64,
#[serde(rename="Visual")]
pub visual: VisualEdge,
#[serde(rename="QpcFrequency")]
pub qpc_frequency: i64,
}
impl VisualAttached { pub fn valid(&self)->bool { (self.version == 15) && (self.kind == 1) && (self.snapshot.osd.appearance.valid() && self.snapshot.preferences.valid() && (self.snapshot.layouts.mini.valid() && overview_items(Some(self.snapshot.layouts.overview.as_slice())))) && self.draft.valid() && (self.wake >= 0) && self.wake_target.is_defined() && self.presentation.valid() && (self.profile == "V15VisualBoundary1") && (self.visual_contract == 1) && (self.connection_generation > 0) && (self.context_seq == 1) && (self.qpc_frequency > 0) && matches!(&self.visual, VisualEdge::NoMotionEdge(v) if v.valid()) } }
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum VisualControl {
RegisterWindowControl(RegisterWindowControl),
GeometryControl(GeometryControl),
ContentPreparedControl(ContentPreparedControl),
ReverseIntentControl(ReverseIntentControl),
EndControl(EndControl),
AbortControl(AbortControl),
}
impl<'de> Deserialize<'de> for VisualControl { fn deserialize<D: serde::Deserializer<'de>>(d:D)->Result<Self,D::Error> { let v=serde_json::Value::deserialize(d)?; let tag=v.get("Action").and_then(|x|x.as_i64()).ok_or_else(||serde::de::Error::custom("Missing tag"))?; match tag {
1 => serde_json::from_value(v).map(VisualControl::RegisterWindowControl).map_err(serde::de::Error::custom),
2 => serde_json::from_value(v).map(VisualControl::GeometryControl).map_err(serde::de::Error::custom),
3 => serde_json::from_value(v).map(VisualControl::ContentPreparedControl).map_err(serde::de::Error::custom),
4 => serde_json::from_value(v).map(VisualControl::ReverseIntentControl).map_err(serde::de::Error::custom),
5 => serde_json::from_value(v).map(VisualControl::EndControl).map_err(serde::de::Error::custom),
6 => serde_json::from_value(v).map(VisualControl::AbortControl).map_err(serde::de::Error::custom),
_=>Err(serde::de::Error::custom("Unknown tag")) } } }
impl VisualControl { pub fn valid(&self)->bool { match self {
Self::RegisterWindowControl(x)=>x.valid(),
Self::GeometryControl(x)=>x.valid(),
Self::ContentPreparedControl(x)=>x.valid(),
Self::ReverseIntentControl(x)=>x.valid(),
Self::EndControl(x)=>x.valid(),
Self::AbortControl(x)=>x.valid(),
} } }
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum VisualEdge {
BeginEdge(BeginEdge),
HoldEdge(HoldEdge),
NoMotionEdge(NoMotionEdge),
AbortEdge(AbortEdge),
}
impl<'de> Deserialize<'de> for VisualEdge { fn deserialize<D: serde::Deserializer<'de>>(d:D)->Result<Self,D::Error> { let v=serde_json::Value::deserialize(d)?; let tag=v.get("Mode").and_then(|x|x.as_i64()).ok_or_else(||serde::de::Error::custom("Missing tag"))?; match tag {
1 => serde_json::from_value(v).map(VisualEdge::BeginEdge).map_err(serde::de::Error::custom),
2 => serde_json::from_value(v).map(VisualEdge::HoldEdge).map_err(serde::de::Error::custom),
3 => serde_json::from_value(v).map(VisualEdge::NoMotionEdge).map_err(serde::de::Error::custom),
4 => serde_json::from_value(v).map(VisualEdge::AbortEdge).map_err(serde::de::Error::custom),
_=>Err(serde::de::Error::custom("Unknown tag")) } } }
impl VisualEdge { pub fn valid(&self)->bool { match self {
Self::BeginEdge(x)=>x.valid(),
Self::HoldEdge(x)=>x.valid(),
Self::NoMotionEdge(x)=>x.valid(),
Self::AbortEdge(x)=>x.valid(),
} } }

pub fn valid_atomic(x:&PresentationAtomic)->bool {
    let registered=matches!(x.window_status.0,1|2);
    if if registered { x.registration_id<=0||x.geometry_seq<=0 } else { x.registration_id!=0||x.geometry_seq!=0 } {return false;}
    if (x.window_status.0==2)!=(x.prepared_context_seq>0)||x.prepared_context_seq<0{return false;}
    let retiring=x.presentation.phase.0==5;
    if if retiring {x.retire_mode.0==0} else {x.retire_mode.0!=0}{return false;}
    let deadline=match &x.visual {VisualEdge::BeginEdge(v)=>Some(v.deadline_qpc),VisualEdge::HoldEdge(v)=>Some(v.deadline_qpc),_=>None};
    let tail=deadline.is_some()&&(x.presentation.phase.0==4||x.retire_mode.0==2);
    if tail!=x.tail_deadline_qpc.is_some(){return false;}
    if let Some(t)=x.tail_deadline_qpc {if t<0||Some(t)>deadline{return false;}}
    x.retire_mode.0!=2 || (x.presentation.role.0==1&&deadline.is_some())
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Admission { Reject, IgnoreStale, Register, Geometry, PreparingReady, ReadonlyPrepared, Reverse, Terminal }
pub fn classify_control(c:&VisualControl, phase:i32, epoch:i64, authenticated:bool, registered:bool, known_terminal:bool)->Admission {
    if !c.valid()||!authenticated||!(1..=5).contains(&phase){return Admission::Reject;}
    let (ce,action,seq)=match c {
        VisualControl::RegisterWindowControl(v)=>(v.epoch,1,0),VisualControl::GeometryControl(v)=>(v.epoch,2,0),
        VisualControl::ContentPreparedControl(v)=>(v.epoch,3,0),VisualControl::ReverseIntentControl(v)=>(v.epoch,4,0),
        VisualControl::EndControl(v)=>(v.epoch,5,v.body.render_sequence),VisualControl::AbortControl(v)=>(v.epoch,6,v.body.render_sequence)
    };
    let registration_failure=action==6&&seq==0;
    if action!=1&&!registration_failure&&!registered{return Admission::Reject;}
    if registration_failure&&phase!=1{return Admission::Reject;}
    if ce<epoch {return if registered&&matches!(action,5|6){Admission::Terminal}else{Admission::IgnoreStale};}
    if ce!=epoch{return Admission::Reject;}
    if action==4&&known_terminal&&registered{return Admission::IgnoreStale;}
    match action {
        1 if phase==1=>Admission::Register,
        2 if registered&&phase!=5=>Admission::Geometry,
        3 if registered&&phase==1=>Admission::PreparingReady,
        3 if registered&&matches!(phase,2|3)=>Admission::ReadonlyPrepared,
        4 if registered&&matches!(phase,2|3)=>Admission::Reverse,
        5|6 if registered=>Admission::Terminal,
        6 if seq==0&&phase==1=>Admission::Terminal,
        _=>Admission::Reject
    }
}

#[derive(Debug)] pub enum CodecError { Invalid }
#[derive(Clone,Debug)] pub enum Ingress { Business(PanelRequest), Visual(VisualControl) }
#[derive(Clone,Debug)] pub enum WireFrame { Business(PanelFrame), Attached(VisualAttached), Atomic(PresentationAtomic), Context(PresentationContext) }

// Closed preflight retains number domains and rejects repeated keys before tag dispatch.
struct StrictValue(serde_json::Value);
impl<'de> Deserialize<'de> for StrictValue {
    fn deserialize<D:serde::Deserializer<'de>>(d:D)->Result<Self,D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value=StrictValue;
            fn expecting(&self,f:&mut std::fmt::Formatter)->std::fmt::Result{f.write_str("strict JSON")}
            fn visit_bool<E:serde::de::Error>(self,v:bool)->Result<Self::Value,E>{Ok(StrictValue(v.into()))}
            fn visit_i64<E:serde::de::Error>(self,v:i64)->Result<Self::Value,E>{Ok(StrictValue(v.into()))}
            fn visit_u64<E:serde::de::Error>(self,v:u64)->Result<Self::Value,E>{Ok(StrictValue(v.into()))}
            fn visit_f64<E:serde::de::Error>(self,v:f64)->Result<Self::Value,E>{serde_json::Number::from_f64(v).map(|n|StrictValue(n.into())).ok_or_else(||E::custom("nonfinite"))}
            fn visit_str<E:serde::de::Error>(self,v:&str)->Result<Self::Value,E>{Ok(StrictValue(v.into()))}
            fn visit_string<E:serde::de::Error>(self,v:String)->Result<Self::Value,E>{Ok(StrictValue(v.into()))}
            fn visit_unit<E:serde::de::Error>(self)->Result<Self::Value,E>{Ok(StrictValue(serde_json::Value::Null))}
            fn visit_seq<A:serde::de::SeqAccess<'de>>(self,mut a:A)->Result<Self::Value,A::Error>{let mut v=Vec::new();while let Some(StrictValue(x))=a.next_element()?{v.push(x);}Ok(StrictValue(v.into()))}
            fn visit_map<A:serde::de::MapAccess<'de>>(self,mut a:A)->Result<Self::Value,A::Error>{let mut v=serde_json::Map::new();while let Some(k)=a.next_key::<String>()? {if v.contains_key(&k){return Err(serde::de::Error::custom("duplicate key"));}let StrictValue(x)=a.next_value()?;v.insert(k,x);}Ok(StrictValue(v.into()))}
        }
        d.deserialize_any(V)
    }
}
fn strict(bytes:&[u8],limit:usize)->Result<serde_json::Value,CodecError>{
    if bytes.is_empty()||bytes.len()>limit{return Err(CodecError::Invalid);}
    let StrictValue(v)=serde_json::from_slice(bytes).map_err(|_|CodecError::Invalid)?;
    fn depth(v:&serde_json::Value,n:usize)->bool{if n>12{return false;}match v {serde_json::Value::Object(o)=>o.values().all(|x|depth(x,n+1)),serde_json::Value::Array(a)=>a.iter().all(|x|depth(x,n+1)),_=>true}}
    if !v.is_object()||!depth(&v,0){return Err(CodecError::Invalid);}Ok(v)
}
fn typed<T:serde::de::DeserializeOwned>(v:serde_json::Value)->Result<T,CodecError>{serde_json::from_value(v).map_err(|_|CodecError::Invalid)}
#[derive(Deserialize)] #[serde(deny_unknown_fields)] struct Envelope {#[serde(rename="Version")]version:i32,#[serde(rename="Visual")]visual:VisualControl}
fn draft_limit(d:&PanelDraft)->usize{if d.tuning.as_ref().is_some_and(|x|x.valid()){1024*1024}else{32*1024}}
fn request_limit(r:&PanelRequest)->usize{if (r.operation.0==7 || r.operation.0==37&&r.frontend.as_ref().is_some_and(|x|x.action.0==2)) && r.draft.as_ref().and_then(|d|d.tuning.as_ref()).is_some_and(|x|x.valid()){1024*1024}else{32*1024}}
fn business_limit(f:&PanelFrame)->usize{if f.kind.0==4&&f.maintenance.as_ref().and_then(|x|x.report.as_ref()).is_some_and(|x|!x.is_empty()){8*1024*1024}else if f.kind.0==4&&(f.desktop.is_some()||f.plugins.is_some()||f.tuning.is_some()){1024*1024}else{32*1024}}
pub fn decode_ingress(bytes:&[u8])->Result<Ingress,CodecError>{
    let v=strict(bytes,1024*1024)?;
    if v.get("Visual").is_some(){if bytes.len()>2048{return Err(CodecError::Invalid);}let x:Envelope=typed(v)?;if x.version!=15||!x.visual.valid(){return Err(CodecError::Invalid);}Ok(Ingress::Visual(x.visual))}
    else{let x:PanelRequest=typed(v)?;if !x.valid()||bytes.len()>request_limit(&x){return Err(CodecError::Invalid);}Ok(Ingress::Business(x))}
}
pub fn decode_frame(bytes:&[u8])->Result<WireFrame,CodecError>{
    let v=strict(bytes,8*1024*1024)?;
    match v.get("Kind").and_then(|x|x.as_i64()) {
        Some(1)=>{let x:VisualAttached=typed(v)?;if !x.valid()||bytes.len()>draft_limit(&x.draft){return Err(CodecError::Invalid);}Ok(WireFrame::Attached(x))},
        Some(7)=>{if bytes.len()>2048||v.get("TailDeadlineQpc").is_some_and(|x|x.is_null()){return Err(CodecError::Invalid);}let x:PresentationAtomic=typed(v)?;if !x.valid(){return Err(CodecError::Invalid);}Ok(WireFrame::Atomic(x))},
        Some(8)=>{let x:PresentationContext=typed(v)?;if !x.valid()||bytes.len()>draft_limit(&x.draft){return Err(CodecError::Invalid);}Ok(WireFrame::Context(x))},
        Some(2..=6)=>{let x:PanelFrame=typed(v)?;if !x.valid()||bytes.len()>business_limit(&x){return Err(CodecError::Invalid);}Ok(WireFrame::Business(x))},
        _=>Err(CodecError::Invalid)
    }
}


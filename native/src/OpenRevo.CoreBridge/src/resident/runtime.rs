//! Central scheduling owns admission, ordering and shutdown, not each business rule.
//! The actor exclusively holds mutable owners; HAL locks still protect protocol
//! transactions. See native/OWNERSHIP.md (RC-110) for producers and failure semantics.
use super::{
    hardware::{DeviceExecution, HardwareSession, Outcome, Receipt, RequestSettlement, SettlementFacts},
    policy::{DeclaredRestore, Policies},
    queue::{Admission, Denied, Ticket},
};
use crate::transport_contract::{PanelDesktopRequest, PanelMaintenanceAction, PanelMaintenanceRequest};
use openrevo_core::{
    driver::wmi_event_listener::{listen_mode_keys, ModeKeyEvent},
    system::{
        app_preferences::AppPreferences, native_services,
        resident_request::MAX_PRESENTATION_DEMAND, session_power::SessionPower,
        system_preferences::SystemPreferences,
    },
};
use serde_json::{json, Value};
use super::state_snapshot::*;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender, SyncSender},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

// Maintenance stays with the actor that owns its storage-exit transaction.
pub(crate) enum MaintenanceCommand {
    Read,
    OpenData,
    OpenDiagnostics,
    PrepareMigration,
    Migrate { destination: String, compact: bool },
    Reset,
    ReadReport,
    SetLogging { level: i32, filter: String },
}
impl MaintenanceCommand {
    fn code(&self) -> i32 {
        match self {
            Self::Read => 1,
            Self::OpenData => 2,
            Self::OpenDiagnostics => 3,
            Self::PrepareMigration => 4,
            Self::Migrate { .. } => 5,
            Self::Reset => 6,
            Self::ReadReport => 7,
            Self::SetLogging { .. } => 8,
        }
    }
    fn to_tools_request(&self) -> PanelMaintenanceRequest {
        let mut request = PanelMaintenanceRequest {
            action: PanelMaintenanceAction(self.code()),
            destination: None, confirmed: false, compact: None,
            log_level: None, log_filter: None,
        };
        match self {
            Self::Migrate { destination, compact } => {
                request.destination = Some(destination.clone());
                request.confirmed = true;
                request.compact = Some(*compact);
            }
            Self::Reset => request.confirmed = true,
            Self::SetLogging { level, filter } => {
                request.log_level = Some(*level);
                request.log_filter = Some(filter.clone());
            }
            Self::Read | Self::OpenData | Self::OpenDiagnostics
            | Self::PrepareMigration | Self::ReadReport => {}
        }
        request
    }
}

// Tools owns the reply until this boundary; the actor retains only Maintenance.
// Transfer its potentially large report without serializing another Value copy.
fn maintenance_payload(mut response: Value) -> Value {
    let maintenance = response.get_mut("Maintenance").map(Value::take).unwrap_or(Value::Null);
    let mut payload = serde_json::Map::new();
    payload.insert("Maintenance".into(), maintenance);
    Value::Object(payload)
}
pub(super) fn maintenance_command(request: &PanelMaintenanceRequest) -> Option<MaintenanceCommand> {
    if !request.valid() { return None; }
    Some(match request.action.0 {
        1 => MaintenanceCommand::Read,
        2 => MaintenanceCommand::OpenData,
        3 => MaintenanceCommand::OpenDiagnostics,
        4 => MaintenanceCommand::PrepareMigration,
        5 => MaintenanceCommand::Migrate {
            destination: request.destination.as_ref()?.clone(), compact: request.compact?,
        },
        6 => MaintenanceCommand::Reset,
        7 => MaintenanceCommand::ReadReport,
        8 => MaintenanceCommand::SetLogging {
            level: request.log_level?, filter: request.log_filter.as_ref()?.clone(),
        },
        _ => return None,
    })
}

pub enum Command {
    PluginAction {
        lease: Arc<super::plugins::Lease>,
        action: super::plugins::Action,
    },
    Plugins(super::plugins::PluginCommand),
    Maintenance(MaintenanceCommand),
    Application(super::updates::ApplicationCommand),
    FinishPanelDetach(Option<bool>),
    LoadBackgroundPlugins,
    StopBackgroundPlugins,
    Takeover,
    Release,
    Factory {
        mode: u8,
        dc_confirmed: bool,
    },
    Battery(u8),
    KeyboardWhite(u8),
    #[expect(dead_code, reason = "Retained command branch; current producers use ToggleBoost")]
    Boost(bool),
    ToggleBoost,
    ToggleAwake,
    Suspension(bool),
    PowerStatusChanged,
    PhysicalKey(ModeKeyPress),
    #[expect(dead_code, reason = "Retained command branch; current producers use Desktop policy actions")]
    DesktopPolicy {
        link: bool,
        enabled: bool,
    },
    #[expect(dead_code, reason = "Retained command branch; current producers use TuningEditor")]
    DeclaredTuning(Value),
    #[expect(dead_code, reason = "Retained command branch; current producers use TuningEditor")]
    ReadTuning,
    TuningEditor {
        request: super::hardware::TuningCommand,
        upload: Option<Vec<u8>>,
    },
    #[expect(dead_code, reason = "Retained command branch; current producers use TuningEditor")]
    ApplyTuning {
        baseline: String,
        profile: super::hardware::TuningProfile,
    },
    #[expect(dead_code, reason = "Retained command branch; current producers use CommitPanelPreference")]
    BatteryPermission(bool),
    #[expect(dead_code, reason = "Retained command branch; current readers use Client::raw_read")]
    ReadState,
    Desktop {
        request: PanelDesktopRequest,
        upload: Option<Vec<u8>>,
    },
    ReadSwitches,
    ToggleMicrophone,
    ToggleCamera,
    ToggleWinLock,
    ToggleOverviewSwitch(u32),
    DeclaredFnLock(bool),
    ReadGpu,
    SelectGpu {
        target: i32,
        expected: i32,
    },
    CommitPanelPreference(super::panel_settings::PreferenceEdit),
    CommitPanelLayout(super::panel_settings::LayoutEdit),
    PresentationDemand(u8),
    SetOsdEnabled(bool),
    SetOsdAppearance {
        theme: String,
        scale: i32,
        position: String,
        motion: String,
    },
    ReadDisplay,
    Brightness(u8),
    BeginRefresh {
        expected: u32,
        target: u32,
    },
    FinishRefresh {
        id: String,
        keep: bool,
    },
    #[expect(dead_code, reason = "Retained command branch; current producers use Desktop low-refresh actions")]
    LowRefresh(bool),
    DisplayTopologyChanged,
}
impl Command {
    fn diagnostic(&self) -> (&'static str, Value, bool) {
        match self {
            Self::KeyboardWhite(level) => ("desktop", json!({"command":"keyboard-white","level":level,"rgb":null,"zone":null,"key":null}), false),
            Self::Desktop { request, .. } => {
                let (details, read_only) = request.desktop_diagnostic();
                ("desktop", details, read_only)
            },
            Self::Factory { mode, .. } => ("performance", json!({"mode":mode}), false),
            Self::Battery(value) => ("battery", json!({"percent":value}), false),
            Self::Boost(value) => ("fan-boost", json!({"enabled":value}), false),
            Self::ToggleBoost => ("toggle-fan-boost", Value::Null, false),
            Self::Takeover => ("takeover", Value::Null, false),
            Self::Release => ("release", Value::Null, false),
            Self::SelectGpu { target, expected } => ("gpu", json!({"target":target,"expected":expected}), false),
            Self::Brightness(value) => ("brightness", json!({"value":value}), false),
            Self::ToggleCamera => ("camera", Value::Null, false),
            Self::ToggleMicrophone => ("microphone", Value::Null, false),
            Self::ToggleWinLock => ("win-lock", Value::Null, false),
            Self::ToggleOverviewSwitch(id) => ("switch", json!({"id":id}), false),
            Self::DeclaredFnLock(value) => ("fn-lock", json!({"enabled":value}), false),
            Self::ToggleAwake => ("keep-awake", Value::Null, false),
            Self::DesktopPolicy { link, enabled } => ("desktop-policy", json!({"link":link,"enabled":enabled}), false),
            Self::Suspension(value) => ("suspension", json!({"sleeping":value}), false),
            Self::BeginRefresh { expected, target } => ("refresh-trial", json!({"target":target,"expected":expected}), false),
            Self::FinishRefresh { keep, .. } => ("refresh-confirm", json!({"keep":keep}), false),
            Self::LowRefresh(value) => ("low-refresh", json!({"enabled":value}), false),
            Self::Maintenance(request) => ("maintenance", json!({"action":request.code()}), false),
            Self::Application(action) => ("application", json!({"action":action.code()}), false),
            Self::Plugins(_) => ("plugins", json!({"action":Value::Null}), false),
            Self::TuningEditor { request, .. } => ("tuning-editor", json!({"action":request.action_code()}), false),
            Self::ApplyTuning { .. } | Self::DeclaredTuning(_) => ("apply-tuning", Value::Null, false),
            Self::PhysicalKey(_) => ("physical-key", Value::Null, false),
            Self::PluginAction { .. } => ("plugin-action", Value::Null, false),
            Self::CommitPanelPreference(_) => ("preference", Value::Null, false),
            Self::CommitPanelLayout(_) => ("layout", Value::Null, false),
            Self::BatteryPermission(value) => ("battery-permission", json!({"enabled":value}), false),
            Self::SetOsdEnabled(value) => ("osd", json!({"enabled":value}), false),
            Self::SetOsdAppearance { .. } => ("osd-appearance", Value::Null, false),
            Self::FinishPanelDetach(_) => ("panel-detach", Value::Null, false),
            Self::LoadBackgroundPlugins => ("plugins-load", Value::Null, false),
            Self::StopBackgroundPlugins => ("plugins-stop", Value::Null, false),
            Self::ReadState | Self::ReadSwitches | Self::ReadTuning | Self::ReadGpu | Self::ReadDisplay
                | Self::PresentationDemand(_) | Self::DisplayTopologyChanged | Self::PowerStatusChanged => ("read-state", Value::Null, true),
        }
    }
}
struct Request {
    id: u64,
    queued_at: Instant,
    ticket: Ticket,
    command: Command,
    reply: Sender<Receipt>,
}
enum ActorMessage {
    Request(Request),
    Wake,
    KeyListenerFailed,
}

#[derive(Clone)]
pub struct Client {
    directory: Arc<PathBuf>,
    sender: SyncSender<ActorMessage>,
    admission: Admission,
    snapshot: Arc<Mutex<Arc<PublishedCoreState>>>,
    stop: Arc<AtomicBool>,
    panel_sampling_stopped: Arc<AtomicBool>,
    tray_hover: Arc<AtomicBool>,
    generation: Arc<AtomicU64>,
    pub plugins: Arc<super::plugins::Shared>,
    updates: Arc<super::updates::Shared>,
}
pub struct Pending {
    reply: Receiver<Receipt>,
    cancellation: Arc<AtomicBool>,
}

/// The actor supplies admitted capabilities and its cached identity. This pure
/// projection neither discovers a device nor grants permission to issue commands.
#[cfg(test)]
pub(super) fn project_device_info(a: &Value, identity: (&str,&str,&str), declared: bool, supports_fn: bool, supports_custom_tuning: bool) -> Value {
    json!(super::projection::build_device_info(a, identity, declared, supports_fn, supports_custom_tuning))
}
#[cfg(test)]
pub(super) fn fixture_client(directory: PathBuf, state: Value) -> Client {
    let changed: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
    Client {
        directory: Arc::new(directory),
        sender: mpsc::sync_channel(64).0,
        admission: Admission::default(),
        snapshot: Arc::new(Mutex::new(Arc::new(PublishedCoreState::from_fixture_value(state)))),
        stop: Arc::new(AtomicBool::new(false)),
        panel_sampling_stopped: Arc::new(AtomicBool::new(true)),
        tray_hover: Arc::new(AtomicBool::new(false)),
        generation: Arc::new(AtomicU64::new(0)),
        plugins: Arc::new(super::plugins::Shared::new(changed.clone())),
        updates: Arc::new(super::updates::Shared::new(false, changed)),
    }
}
impl Pending {
    // Candidate reader may cancel only BEFORE the existing actor admission.
    // Sharing this flag never shortens wait() or cancels an accepted transaction.
    #[cfg(feature = "visual-boundary1")]
    pub(super) fn cancellation_handle(&self) -> Arc<AtomicBool> {
        self.cancellation.clone()
    }
    pub fn wait(self) -> Receipt {
        self.reply
            .recv()
            .unwrap_or_else(|_| Receipt::from_facts_error(SettlementFacts::waiting(RequestSettlement::WaitChannelDisconnected), "原生运行线程已结束"))
    }
    pub fn wait_active(self, active: &AtomicBool, timeout: Duration) -> Receipt {
        // This bounds the caller's wait. Once admitted, a transaction still settles
        // even if this returns Cancelled; callers must not infer it is safe to replay.
        let started = Instant::now();
        loop {
            if !active.load(Ordering::Acquire) || started.elapsed() >= timeout {
                self.cancel_before_admission();
                return Receipt::from_facts(SettlementFacts::waiting(RequestSettlement::WaitCancelledOrTimedOut));
            }
            match self.reply.recv_timeout(Duration::from_millis(50)) {
                Ok(r) => return r,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Receipt::from_facts(SettlementFacts::waiting(RequestSettlement::WaitChannelClosing)),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
    pub fn cancel_before_admission(&self) {
        self.cancellation.store(true, Ordering::Release);
    }
}
fn denied(reason: Denied) -> Receipt {
    Receipt::from_facts(SettlementFacts::denied(match reason {
        Denied::Busy => RequestSettlement::DeniedBusy,
        Denied::Closing => RequestSettlement::DeniedClosing,
        Denied::Cancelled => RequestSettlement::DeniedCancelled,
    }))
}
impl Client {
    pub fn panel_event(&self, operation: &str, value: Value) {
        let _ = HardwareSession::audit_at(&self.directory, operation, value);
    }
    pub fn submit(&self, command: Command, wait: bool) -> Result<Pending, Receipt> {
        let ticket = self.admission.reserve(wait).map_err(denied)?;
        let cancellation = ticket.cancellation();
        let (reply, receiver) = mpsc::channel();
        static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);
        match self.sender.try_send(ActorMessage::Request(Request {
            id: NEXT_REQUEST.fetch_add(1, Ordering::Relaxed),
            queued_at: Instant::now(),
            ticket,
            command,
            reply,
        })) {
            Ok(()) => Ok(Pending {
                reply: receiver,
                cancellation,
            }),
            Err(error) => {
                self.admission.abandon();
                Err(Receipt::from_facts_error(SettlementFacts::denied(RequestSettlement::DeniedBusy), error.to_string()))
            }
        }
    }
    pub fn read(&self) -> Value {
        let state = self.raw_read();
        let plugins = self.plugins.projection();
        let update = self.updates.snapshot();
        let revision = self.updates.revision.load(Ordering::Acquire);
        super::projection::project_diagnostic_snapshot(&state, plugins, revision, update)
    }
    pub fn update_revision(&self) -> u64 {
        self.updates.revision.load(Ordering::Acquire)
    }
    pub fn update_snapshot(&self) -> Value {
        self.updates.snapshot()
    }
    #[cfg(test)]
    pub(super) fn set_fixture_update(&self, state: Value) {
        *self.updates.state.lock().unwrap_or_else(|e| e.into_inner()) = state;
    }
    pub fn snapshot_revision(&self) -> u64 {
        self.raw_read().revision
            .wrapping_add(self.plugins.revision.load(Ordering::Acquire))
            .wrapping_add(self.update_revision())
    }
    pub(super) fn raw_read(&self) -> Arc<PublishedCoreState> {
        self.snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub fn request_tray_sample(&self) {
        if self.raw_read().preferences.tray_telemetry == true
            && !self.tray_hover.swap(true, Ordering::AcqRel)
        {
            let _ = self.sender.try_send(ActorMessage::Wake);
        }
    }
    pub fn stop_panel_sampling(&self) {
        self.panel_sampling_stopped.store(true, Ordering::Release);
    }
    pub(super) fn graceful_update_exit(&self) -> bool {
        self.updates.graceful_exit.load(Ordering::Acquire)
    }
    pub fn stop_accepting(&self) {
        self.plugins.stop();
        self.admission.stop();
        self.stop.store(true, Ordering::Release);
        // A full queue already guarantees the sleeping owner will be woken.
        let _ = self.sender.try_send(ActorMessage::Wake);
    }
}
pub struct Runtime {
    pub client: Client,
    worker: Option<JoinHandle<Result<Option<super::updates::InstallerHandoff>, String>>>,
}
impl Runtime {
    pub fn start(
        directory: PathBuf,
        installed: bool,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String> {
        // Fail startup before creating a live tray if the committed configuration
        // cannot be loaded. This setup does not create a hardware session.
        crate::or_native_abi_version();
        native_services::set_data_root(directory.to_str().ok_or("数据路径不是有效 Unicode")?)?;
        let sys = SystemPreferences::load(&directory);
        openrevo_core::system::logger::set_log_filter(if sys.log_filter.is_empty() { None } else { Some(&sys.log_filter) });
        openrevo_core::system::logger::set_log_level(sys.log_level as u8);
        let app = read_preferences(&directory)?;
        let layouts = super::panel_settings::layouts(&directory);
        let initial_panel = PublishedCoreState {
            preferences: panel_preferences(&app, &sys), last_mini: Some(sys.last_mini), layouts: layouts.clone(),
            osd: osd_preferences(&app, &sys),
            display: DisplayFacts { low_refresh_on_battery: app["LowRefreshOnBattery"] == true, ..DisplayFacts::default() },
            ..PublishedCoreState::default()
        };
        let changed: Arc<dyn Fn() + Send + Sync> = Arc::new(changed);
        let plugins = Arc::new(super::plugins::Shared::new(changed.clone()));
        let updates = Arc::new(super::updates::Shared::new(installed, changed.clone()));
        let (sender, receiver) = mpsc::sync_channel(64);
        let client = Client {
            directory: Arc::new(directory.clone()),
            plugins: plugins.clone(),
            updates: updates.clone(),
            sender,
            admission: Admission::default(),
            snapshot: Arc::new(Mutex::new(Arc::new(initial_panel))),
            stop: Arc::new(AtomicBool::new(false)),
            panel_sampling_stopped: Arc::new(AtomicBool::new(true)),
            tray_hover: Arc::new(AtomicBool::new(false)),
            generation: Arc::new(AtomicU64::new(0)),
        };
        let background = client.clone();
        let worker = thread::Builder::new()
            .name("OpenRevo.Native.Owner".into())
            .spawn(move || {
                let mut actor = Actor {
                    installed,
                    updates: super::updates::Updates::new(updates, installed),
                    storage_exit_required: false,
                    install_on_exit: false,
                    hardware: HardwareSession::new(directory.clone(), sys.unlock_battery_limit),
                    policies: Policies::load(&directory),
                    power: SessionPower::default(),
                    display: super::display::Display::new(app["LowRefreshOnBattery"] == true),
                    plugins: super::plugins::Manager::new(
                        directory.clone(),
                        background.clone(),
                        plugins,
                    ),
                    client: background,
                    layouts,
                    presentation_demand: 0,
                    telemetry: super::telemetry::Telemetry::default(),
                    next_sample: Instant::now(),
                    switches: json!({}),
                    next_switch_poll: Instant::now(),
                    device_identity: None,
                    camera: super::hardware::Camera::default(),
                    desktop: super::hardware::DesktopState::default(),
                    editor: super::hardware::TuningEditor::new(directory.clone()),
                    gpu: super::hardware::GpuControl::new(directory.clone()),
                    osd_notice: None,
                    osd_sequence: 0,
                    directory,
                    preferences: app,
                    settings: sys,
                    listener: None,
                    key_recovery_used: false,
                    last_key: None,
                    automatic_pending: false,
                    automatic_attempts: 0,
                    last_automatic: None,
                    revision: 0,
                    changed,
                };
                actor.run(receiver)
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            client,
            worker: Some(worker),
        })
    }
    pub(super) fn finish(&mut self) -> Result<Option<super::updates::InstallerHandoff>, String> {
        self.client.stop_accepting();
        self.worker
            .take()
            .map(|w| {
                w.join()
                    .map_err(|_| "原生运行线程异常终止".to_string())
                    .and_then(|v| v)
            })
            .unwrap_or(Ok(None))
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        if let Ok(Some(update)) = self.finish() {
            let _ = update.finish(false);
        }
    }
}
fn panel_preferences(app: &Value, sys: &SystemPreferences) -> PanelPreferencesFacts {
    PanelPreferencesFacts { theme:app["Theme"].clone(), sample_seconds:app["SampleSeconds"].clone(), wake_mode:json!(sys.wake_mode),
        mini_auto_hide:json!(sys.mini_auto_hide), battery_override:json!(sys.unlock_battery_limit), tray_telemetry:json!(sys.tray_telemetry), tray_contents:json!(sys.tray_contents) }
}

fn osd_preferences(app: &Value, sys: &SystemPreferences) -> OsdPreferencesFacts {
    OsdPreferencesFacts { enabled:app["OsdEnabled"].clone(), theme:json!(sys.osd_theme), scale:json!(sys.osd_scale), position:json!(sys.osd_position), motion:json!(sys.motion_speed) }
}

fn read_preferences(directory: &std::path::Path) -> Result<Value, String> {
    let bytes = AppPreferences::load_snapshot(directory, false).map_err(|_| "应用设置读取失败")?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}
struct Listener {
    status: Arc<Mutex<Value>>,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}
pub struct ModeKeyPress {
    generation: u64,
    code: u32,
    pressed: Instant,
    queued: Arc<AtomicBool>,
}
impl Drop for ModeKeyPress {
    fn drop(&mut self) {
        self.queued.store(false, Ordering::Release);
    }
}

struct Actor {
    hardware: HardwareSession,
    policies: Policies,
    power: SessionPower,
    display: super::display::Display,
    client: Client,
    directory: PathBuf,
    preferences: Value,
    settings: SystemPreferences,
    layouts: Value,
    presentation_demand: u8,
    telemetry: super::telemetry::Telemetry,
    next_sample: Instant,
    switches: Value,
    next_switch_poll: Instant,
    device_identity: Option<(String, String, String)>,
    camera: super::hardware::Camera,
    desktop: super::hardware::DesktopState,
    editor: super::hardware::TuningEditor,
    gpu: super::hardware::GpuControl,
    osd_notice: Option<OsdNoticeFacts>,
    osd_sequence: u64,
    listener: Option<Listener>,
    key_recovery_used: bool,
    last_key: Option<Instant>,
    automatic_pending: bool,
    automatic_attempts: u8,
    last_automatic: Option<Instant>,
    revision: u64,
    changed: Arc<dyn Fn() + Send + Sync>,
    plugins: super::plugins::Manager,
    installed: bool,
    updates: super::updates::Updates,
    storage_exit_required: bool,
    install_on_exit: bool,
}
impl Actor {
    fn run(&mut self, receiver: Receiver<ActorMessage>) -> Result<Option<super::updates::InstallerHandoff>, String> {
        if let Ok(ticket) = self.client.admission.reserve(true) {
            if let Ok(accepted) = self.client.admission.enter(ticket) {
                self.automatic_takeover();
                if let Err(error) = self.hardware.adopt_saved_color() {
                    let _ = self
                        .hardware
                        .audit("resident.saved-color.failed", json!({"error":error}));
                }
                drop(accepted);
            }
        }
        self.publish();
        let _ = self.plugins.load_background();
        self.publish();
        let mut next_policy = Instant::now() + Duration::from_secs(3);
        let mut last_tray_hover: Option<Instant> = None;
        while !self.client.stop.load(Ordering::Acquire) {
            if self.display.poll_brightness() {
                self.publish();
            }
            self.plugins.reap();
            self.updates.reap(&self.client.directory);
            if self.updates.verified() && !self.client.stop.load(Ordering::Acquire) {
                self.updates.shared.graceful_exit.store(true, Ordering::Release);
                match super::window::request_exit() {
                    Ok(()) => {
                        self.install_on_exit = true;
                        self.client.admission.stop();
                        break;
                    }
                    Err(error) => {
                        self.updates.shared.graceful_exit.store(false, Ordering::Release);
                        self.updates.reject_handoff(error);
                    }
                }
            }
            if self.display.expire() {
                self.publish();
            }
            let now = Instant::now();
            let mut deadline = if self.client.admission.accepting() {
                let sample = next_policy.min(self.next_sample);
                if self.presentation_demand >= 2
                    && !self.client.panel_sampling_stopped.load(Ordering::Acquire)
                {
                    sample.min(self.next_switch_poll)
                } else {
                    sample
                }
            } else {
                now + Duration::from_secs(3)
            };
            if let Some(trial) = self.display.trial_deadline() {
                deadline = deadline.min(trial);
            }
            if self.plugins.has_sessions() || self.updates.has_worker() {
                deadline = deadline.min(now + Duration::from_millis(100));
            }
            match receiver.recv_timeout(deadline.saturating_duration_since(now)) {
                Ok(ActorMessage::Request(request)) => {
                    match self.client.admission.enter(request.ticket) {
                        Ok(accepted) => {
                            // The mutable session is owned here until the entire transaction settles.
                            // Closing a UI or dropping a reply never cancels this branch midway.
                            let (operation, target, quiet) = request.command.diagnostic();
                            let queue_ms = request.queued_at.elapsed().as_millis();
                            let executing = Instant::now();
                            if !quiet {
                                let _ = self.hardware.audit("resident.command.started", json!({"request":request.id,"operation":operation,"target":target,"queueMs":queue_ms}));
                            }
                            let result = self.execute(request.id, request.command);
                            if !quiet || !matches!(result.outcome, Outcome::Applied | Outcome::ReadbackConfirmed | Outcome::Skipped) {
                                let _ = self.hardware.audit("resident.command", json!({"request":request.id,"operation":operation,
                                    "queueMs":queue_ms,"executeMs":executing.elapsed().as_millis(),"outcome":result.outcome,
                                    "message":result.message,"warning":result.warning}));
                            }
                            drop(accepted);
                            self.synchronize_keys();
                            self.publish();
                            let _ = request.reply.send(result);
                        }
                        Err(reason) => {
                            let result = denied(reason);
                            let (operation, target, _) = request.command.diagnostic();
                            let _ = self.hardware.audit("resident.command.rejected", json!({"request":request.id,
                                "operation":operation,"target":target,"stage":"admission","outcome":result.outcome}));
                            let _ = request.reply.send(result);
                        }
                    }
                }
                Ok(ActorMessage::Wake) => {
                    if self.client.stop.load(Ordering::Acquire) {
                        continue;
                    }
                    let panel_hidden = self.presentation_demand == 0
                        || self.client.panel_sampling_stopped.load(Ordering::Acquire);
                    if panel_hidden
                        && self.settings.tray_telemetry
                        && self.client.tray_hover.load(Ordering::Acquire)
                        && last_tray_hover.is_none_or(|at| at.elapsed() >= Duration::from_secs(3))
                    {
                        self.next_sample = Instant::now();
                    }
                }
                Ok(ActorMessage::KeyListenerFailed) => {
                    self.synchronize_keys();
                    self.publish();
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            let mut sampled = false;
            if Instant::now() >= self.next_sample && self.client.admission.accepting() {
                let tray_enabled = self.settings.tray_telemetry;
                let panel_stopped = &self.client.panel_sampling_stopped;
                let demand = if panel_stopped.load(Ordering::Acquire) {
                    0
                } else {
                    self.presentation_demand
                };

                if demand != 0 || tray_enabled || self.client.plugins.has_summary() {
                    if let Ok(ticket) = self.client.admission.reserve(false) {
                        if let Ok(accepted) = self.client.admission.enter(ticket) {
                            let tray_hover = self.client.tray_hover.swap(false, Ordering::AcqRel)
                                && tray_enabled;
                            self.telemetry.sample(
                                demand,
                                tray_enabled,
                                &mut self.hardware,
                                tray_hover,
                            );
                            if tray_hover {
                                last_tray_hover = Some(Instant::now());
                            }
                            self.client
                                .plugins
                                .publish_summary(self.telemetry.latest_system.as_ref());
                            if self.panel_needs_display(demand)
                                && !self.client.panel_sampling_stopped.load(Ordering::Acquire)
                            {
                                self.display.refresh_visible();
                            }
                            drop(accepted);
                            sampled = true;
                        }
                    }
                } else {
                    self.telemetry.idle();
                }
                let seconds = if demand != 0 {
                    self.preferences["SampleSeconds"].as_u64().unwrap_or(2)
                } else {
                    3
                };
                self.next_sample = Instant::now() + Duration::from_secs(seconds);
            }
            if self.presentation_demand >= 2
                && !self.client.panel_sampling_stopped.load(Ordering::Acquire)
                && self.client.admission.accepting()
                && Instant::now() >= self.next_switch_poll
            {
                self.next_switch_poll = Instant::now() + Duration::from_secs(6);
                if let Ok(ticket) = self.client.admission.reserve(false) {
                    if let Ok(accepted) = self.client.admission.enter(ticket) {
                        self.read_visible_switches(self.presentation_demand);
                        drop(accepted);
                        sampled = true;
                    }
                } else {
                    self.next_switch_poll = Instant::now() + Duration::from_millis(100);
                }
            }
            if Instant::now() >= next_policy && self.client.admission.accepting() {
                // Timer work enters the same admission gate; there is no second hardware queue.
                if let Ok(ticket) = self.client.admission.reserve(true) {
                    if let Ok(accepted) = self.client.admission.enter(ticket) {
                        self.evaluate();
                        drop(accepted);
                        self.synchronize_keys();
                        sampled = true;
                    }
                }
                next_policy = Instant::now() + Duration::from_secs(3);
            }
            if sampled {
                self.publish();
            }
        }
        self.client.admission.stop();
        while let Ok(message) = receiver.try_recv() {
            if let ActorMessage::Request(request) = message {
                self.client.admission.abandon();
                let _ = request.reply.send(Receipt::from_facts(SettlementFacts::denied(RequestSettlement::DeniedClosing)));
            }
        }
        self.telemetry.idle();
        openrevo_core::driver::nvapi::release_session();
        self.stop_keys();
        let plugins = self.plugins.stop_all();
        // Every accepted command has completed before any hardware resource is released.
        let display = self.display.shutdown();
        let desktop = crate::native_services::or_native_services_shutdown();
        let power = self.power.shutdown().map_err(|e| e.to_string());
        self.hardware.release();
        self.publish();
        let desktop = if desktop == 0 { Ok(()) } else { Err(format!("桌面服务清理失败 ({desktop})")) };
        let settled = display.and(desktop).and(power).and(plugins);
        let update = self
            .updates
            .finish(self.install_on_exit && settled.is_ok() && !self.storage_exit_required);
        settled.and(update)
    }
    fn maintenance(&mut self, request: MaintenanceCommand) -> Receipt {
        if !self.installed && !matches!(&request, MaintenanceCommand::Read
            | MaintenanceCommand::OpenDiagnostics | MaintenanceCommand::ReadReport
            | MaintenanceCommand::SetLogging { .. }) {
            return Receipt::error(Outcome::Rejected, "存储维护须从有效安装入口运行");
        }
        let mutation = matches!(&request, MaintenanceCommand::Migrate { .. } | MaintenanceCommand::Reset);
        if mutation {
            if self.display.has_trial()
                || matches!(
                    self.updates.shared.snapshot()["Phase"].as_u64(),
                    Some(1 | 4 | 5)
                )
            {
                return Receipt::new(Outcome::Busy);
            }
            if let MaintenanceCommand::Migrate { compact, .. } = &request {
                if let Err(_) = SystemPreferences::apply_edit(
                    &self.directory,
                    openrevo_core::system::system_preferences::SystemPreferenceEdit::LastMini {
                        value: *compact,
                    },
                ) {
                    return Receipt::error(Outcome::ConfigurationSaveFailed, "关闭形态保存失败");
                }
            }
            self.client.admission.stop();
            self.storage_exit_required = true;
            self.stop_keys();
            self.telemetry.idle();
            if let Err(e) = self.plugins.stop_all() {
                return Receipt::error(Outcome::Unknown, e);
            }
            if let Err(e) = self.display.shutdown() {
                return Receipt::error(Outcome::Unknown, e);
            }
            if crate::native_services::or_native_services_shutdown() != 0 {
                return Receipt::error(Outcome::Unknown, "桌面服务尚未确认释放");
            }
            if let Err(e) = self.power.shutdown() {
                return Receipt::error(Outcome::Unknown, e.to_string());
            }
            self.hardware.release();
        }
        let mut snapshot = self.client.read();
        if matches!(&request, MaintenanceCommand::ReadReport) {
            snapshot["Detection"] = json!({"Bios":super::platform::bios_string("BIOSVersion"),
                "CapabilitySource":if self.hardware.classic(){"classic-EC-support-and-manifest"}else{"matched-manifest-actions-and-live-readback"},
                "HardwareQueriesDuringExport":0});
        }
        let response = super::tools::call(
            if self.installed { "maintenance" } else { "candidate-maintenance" },
            if self.installed {
                json!({"Request":request.to_tools_request(),"Snapshot":snapshot})
            } else {
                json!({"Request":request.to_tools_request(),"Snapshot":snapshot,"CandidateDataDirectory":self.directory})
            },
            if mutation {
                None
            } else {
                Some(Duration::from_secs(30))
            },
            None,
            |_| {},
        );
        let mut receipt = match response {
            Ok(v) => {
                if matches!(&request, MaintenanceCommand::SetLogging { .. }) {
                    self.settings = SystemPreferences::load(&self.directory);
                    openrevo_core::system::logger::set_log_filter(if self.settings.log_filter.is_empty() { None } else { Some(&self.settings.log_filter) });
                    openrevo_core::system::logger::set_log_level(self.settings.log_level as u8);
                }
                let mut r = Receipt::new(if mutation || matches!(&request, MaintenanceCommand::SetLogging { .. }) {
                    Outcome::ConfigurationSaved
                } else {
                    Outcome::Applied
                });
                r.payload = Some(maintenance_payload(v));
                r
            }
            Err(e) => {
                let mut r = Receipt::error(
                    if mutation || matches!(&request, MaintenanceCommand::SetLogging { .. }) {
                        Outcome::ConfigurationSaveFailed
                    } else {
                        Outcome::Rejected
                    },
                    e,
                );
                if mutation {
                    r.payload = Some(json!({"Maintenance":{"ExitRequired":true}}));
                }
                r
            }
        };
        if mutation {
            if let Some(v) = receipt.payload.as_mut() {
                v["Maintenance"]["ExitRequired"] = json!(true);
            }
        }
        receipt
    }
    fn execute(&mut self, request_id: u64, command: Command) -> Receipt {
        match command {
            Command::Application(request) => self.updates.execute(request, &self.client.directory),
            Command::FinishPanelDetach(compact) => {
                self.execute(request_id, Command::PresentationDemand(0));
                let mut views = desktop_result(self.plugins.close_views(), Outcome::Applied);
                if let Some(value) = compact.filter(|value| *value != self.settings.last_mini) {
                    let shape = super::panel_settings::commit_system(
                        &self.directory,
                        &mut self.settings,
                        openrevo_core::system::system_preferences::SystemPreferenceEdit::LastMini {
                            value,
                        },
                    );
                    if matches!(shape.outcome, Outcome::ConfigurationSaveFailed) {
                        views = shape;
                    }
                }
                let _ = self.hardware.audit("resident.panel-detach.completed", json!(views));
                views
            }
            Command::Maintenance(request) => {
                let mut receipt = self.maintenance(request);
                if self.storage_exit_required {
                    if receipt.payload.is_none() {
                        receipt.payload = Some(json!({}));
                    }
                    if let Some(v) = receipt.payload.as_mut() {
                        v["Maintenance"]["ExitRequired"] = json!(true);
                    }
                }
                receipt
            }
            Command::Plugins(request) => self.plugins.execute(request),
            Command::LoadBackgroundPlugins => self.plugins.load_background(),
            Command::StopBackgroundPlugins => {
                desktop_result(self.plugins.stop_all(), Outcome::Applied)
            }
            Command::PluginAction { lease, action } => {
                let permission = action.permission(false);
                if permission.is_none_or(|p| !lease.allows(p)) {
                    return Receipt::new(Outcome::Cancelled);
                }
                self.hardware.plugin_action(lease.active.clone(), &action)
            }
            Command::Takeover => {
                self.stop_keys();
                self.automatic_pending = false;
                self.last_automatic = None;
                self.policies.reset_session();
                self.desktop = super::hardware::DesktopState::default();
                self.editor.reset();
                self.hardware.takeover()
            }
            Command::Release => {
                self.automatic_pending = false;
                self.stop_keys();
                self.hardware.release();
                self.desktop = super::hardware::DesktopState::default();
                self.editor.reset();
                self.policies.reset_session();
                Receipt::new(Outcome::Applied)
            }
            Command::Factory { mode, dc_confirmed } => {
                if mode == 4 {
                    self.hardware
                        .select_saved_custom(&mut self.editor, &mut self.preferences)
                } else {
                    self.hardware.select_factory(mode, dc_confirmed)
                }
            }
            Command::Battery(percent) => self.hardware.battery(percent),
            Command::KeyboardWhite(level) => self.keyboard_white_command(level),
            Command::Boost(enabled) => self.hardware.boost(enabled),
            Command::ToggleBoost => {
                let enabled = self
                    .hardware
                    .state
                    .as_ref()
                    .map(|s| s.fan_clamp & 64 != 0)
                    .or(self.hardware.requested_boost)
                    != Some(true);
                self.hardware.boost(enabled)
            }
            Command::ToggleAwake => match self.power.toggle_keep_awake() {
                Ok(_) => Receipt::new(Outcome::ReadbackConfirmed),
                Err(e) => Receipt::error(Outcome::Unknown, e.to_string()),
            },
            Command::PowerStatusChanged => {
                self.client.plugins.publish_power();
                self.evaluate();
                Receipt::new(Outcome::Applied)
            }
            Command::Suspension(sleeping) => {
                if !sleeping {
                    self.key_recovery_used = false;
                }
                let restored = (!sleeping).then(|| self.hardware.restore_battery_on_resume());
                let policy = self.policies.observe_sleep(&mut self.hardware, sleeping);
                if let Some(receipt) = restored.filter(|r| !matches!(r.outcome, Outcome::Skipped)) {
                    let _ = self.hardware.audit("resident.battery-resume", json!(receipt));
                    if matches!(policy.outcome, Outcome::Rejected | Outcome::Unknown | Outcome::ConfigurationSaveFailed) {
                        policy
                    } else { receipt }
                } else { policy }
            }
            Command::PhysicalKey(key) => {
                let (generation, code, pressed) = (key.generation, key.code, key.pressed);
                if generation != self.client.generation.load(Ordering::Acquire)
                    || !self.hardware.active()
                    || !self.hardware.classic()
                {
                    return Receipt::new(Outcome::Skipped);
                }
                if pressed.elapsed() >= Duration::from_secs(2) {
                    let _ = self.hardware.audit("modekey.expired", json!({"code":code}));
                    return Receipt::new(Outcome::Skipped);
                }
                if self.last_key.is_some_and(|at| {
                    pressed.saturating_duration_since(at) < Duration::from_millis(500)
                }) {
                    return Receipt::new(Outcome::Skipped);
                }
                self.last_key = Some(pressed);
                self.key_recovery_used = false;
                drop(key);
                let receipt = self.hardware.cycle_factory(code);
                if matches!(receipt.outcome, Outcome::ReadbackConfirmed) {
                    if let Some(mode) = receipt.mode {
                        self.notify_osd("performance_mode", mode);
                    }
                }
                let _ = self.hardware.audit("modekey.result", json!(receipt));
                receipt
            }
            Command::DesktopPolicy { link, enabled } => {
                self.policies
                    .edit(&mut self.hardware, &self.directory, link, enabled)
            }
            Command::TuningEditor { request, upload } => self.hardware.tuning_editor_command(
                &mut self.editor,
                &request,
                upload.as_deref(),
                &mut self.preferences,
            ),
            Command::DeclaredTuning(preset) => self.hardware.apply_declared(&preset),
            Command::ReadTuning => match self.hardware.probe_tuning() {
                Ok(_) => Receipt::new(Outcome::ReadbackConfirmed),
                Err(error) => Receipt::error(Outcome::Rejected, error),
            },
            Command::ApplyTuning { baseline, profile } => {
                self.hardware.apply_tuning(&baseline, profile)
            }
            Command::BatteryPermission(enabled) => {
                use openrevo_core::system::system_preferences::{
                    SystemPreferenceEdit, SystemPreferences,
                };
                match SystemPreferences::apply_edit(
                    &self.directory,
                    SystemPreferenceEdit::UnlockBatteryLimit { value: enabled },
                ) {
                    Ok(_) => {
                        self.hardware.allow_battery = enabled;
                        Receipt::new(Outcome::ConfigurationSaved)
                    }
                    Err(_) => Receipt::error(Outcome::ConfigurationSaveFailed, "离电设置保存失败"),
                }
            }
            Command::ReadState => Receipt::new(Outcome::Skipped),
            Command::Desktop { request, upload } => {
                self.desktop_command(request_id, &request, upload.as_deref())
            }
            Command::ReadSwitches => {
                self.read_switches();
                Receipt::new(Outcome::ReadbackConfirmed)
            }
            Command::ToggleCamera => {
                let result = self.hardware.toggle_camera(&mut self.camera);
                self.read_camera_switch();
                if matches!(result.outcome, Outcome::ReadbackConfirmed) {
                    if let Some(enabled) = self.switches["Camera"].as_bool() {
                        self.notify_osd("camera", enabled);
                    }
                }
                result
            }
            Command::ToggleMicrophone => {
                let code = crate::or_native_microphone_toggle();
                if matches!(code, 0 | 1) {
                    self.switches["Microphone"] = json!(code == 1);
                    self.notify_osd("mic", code == 1);
                    Receipt::new(Outcome::ReadbackConfirmed)
                } else {
                    self.switches["Microphone"] = Value::Null;
                    Receipt::error(Outcome::Unknown, format!("麦克风回读未确认 ({code})"))
                }
            }
            Command::ToggleWinLock => {
                let code = crate::native_admission::or_native_win_lock(2);
                if matches!(code, 0 | 1) {
                    self.switches["WinLock"] = json!(code == 1);
                    self.notify_osd("win_key", code == 1);
                    Receipt::new(Outcome::ReadbackConfirmed)
                } else {
                    self.switches["WinLock"] = Value::Null;
                    Receipt::error(Outcome::Unknown, format!("Win键软件锁未确认 ({code})"))
                }
            }
            Command::ToggleOverviewSwitch(id) => {
                let (key, feature) = match id {
                    1 => ("Wifi", "wifi"),
                    2 => ("Bluetooth", "bluetooth"),
                    3 => ("Touchpad", "touchpad"),
                    4 => ("FnLock", "fn_lock"),
                    _ => return Receipt::error(Outcome::Rejected, "无效开关"),
                };
                self.read_overview_switch(id, key);
                let Some(before) = self.switches[key].as_bool() else {
                    return Receipt::error(Outcome::Rejected, "设备当前状态未知");
                };
                let target = !before;
                let receipt = if id <= 2 {
                    let code = crate::native_overview::or_native_switch_set(
                        id,
                        u32::from(before),
                        u32::from(target),
                    );
                    if code == 0 {
                        Receipt::new(Outcome::ReadbackConfirmed)
                    } else {
                        Receipt::error(Outcome::Unknown, format!("设备回读未确认 ({code})"))
                    }
                } else {
                    self.hardware.overview_switch(id, before, target)
                };
                if matches!(receipt.outcome, Outcome::ReadbackConfirmed) {
                    self.switches[key] = json!(target);
                    self.notify_osd(feature, target);
                } else if matches!(receipt.outcome, Outcome::Unknown) {
                    self.switches[key] = Value::Null;
                }
                receipt
            }
            Command::DeclaredFnLock(enabled) => self.hardware.declared_fn_lock(enabled),
            Command::ReadGpu => self.gpu.refresh(&self.hardware, &mut self.preferences),
            Command::SelectGpu { target, expected } => {
                self.hardware
                    .select_gpu(&mut self.gpu, target, expected, &mut self.preferences)
            }
            Command::PresentationDemand(value) if i32::from(value) <= MAX_PRESENTATION_DEMAND => {
                if self.presentation_demand != value {
                    self.telemetry.stop_sampling();
                    self.next_sample = Instant::now();
                    self.next_switch_poll = self.next_sample;
                }
                if value == 0 {
                    openrevo_core::driver::nvapi::release_session();
                }
                self.presentation_demand = value;
                self.client
                    .panel_sampling_stopped
                    .store(value == 0, Ordering::Release);
                Receipt::new(Outcome::Applied)
            }
            Command::PresentationDemand(_) => Receipt::error(Outcome::Rejected, "无效显示需求"),
            Command::CommitPanelPreference(edit) => {
                let tray_was_enabled = self.settings.tray_telemetry;
                let outcome = super::panel_settings::commit_preference(
                    &self.directory,
                    &mut self.preferences,
                    &mut self.settings,
                    edit,
                );
                if matches!(outcome.outcome, Outcome::ConfigurationSaved) {
                    self.hardware.allow_battery = self.settings.unlock_battery_limit;
                    if tray_was_enabled != self.settings.tray_telemetry {
                        self.next_sample = Instant::now();
                        if !self.settings.tray_telemetry {
                            self.client.tray_hover.store(false, Ordering::Release);
                            self.telemetry.clear_tray();
                        }
                    }
                    if self.presentation_demand <= 1 && !self.settings.tray_telemetry {
                        self.telemetry.stop_sampling();
                    }
                }
                outcome
            }
            Command::CommitPanelLayout(edit) => {
                match super::panel_settings::commit_layout_edit(&self.directory, &edit) {
                    Ok(layouts) => {
                        self.layouts = layouts;
                        self.next_switch_poll = Instant::now();
                        Receipt::new(Outcome::ConfigurationSaved)
                    }
                    Err(error) => Receipt::error(Outcome::ConfigurationSaveFailed, error),
                }
            }
            Command::SetOsdEnabled(enabled) => {
                use openrevo_core::system::app_preferences::AppPreferenceEdit;
                match AppPreferences::apply_edit(
                    &self.directory,
                    AppPreferenceEdit::OsdEnabled { value: enabled },
                ) {
                    Ok(bytes) => match serde_json::from_slice(&bytes) {
                        Ok(settings) => {
                            self.preferences = settings;
                            Receipt::new(Outcome::ConfigurationSaved)
                        }
                        Err(error) => {
                            Receipt::error(Outcome::ConfigurationSaveFailed, error.to_string())
                        }
                    },
                    Err(_) => Receipt::error(Outcome::ConfigurationSaveFailed, "OSD 设置提交失败"),
                }
            }
            Command::SetOsdAppearance {
                theme,
                scale,
                position,
                motion,
            } => {
                use openrevo_core::system::system_preferences::SystemPreferenceEdit;
                match SystemPreferences::apply_edit(
                    &self.directory,
                    SystemPreferenceEdit::OsdAppearance {
                        theme,
                        scale,
                        position,
                        motion,
                    },
                ) {
                    Ok((settings, _)) => {
                        self.settings = settings;
                        Receipt::new(Outcome::ConfigurationSaved)
                    }
                    Err(_) => {
                        Receipt::error(Outcome::ConfigurationSaveFailed, "OSD 外观设置提交失败")
                    }
                }
            }
            Command::ReadDisplay => {
                desktop_result(self.display.read_for_panel(), Outcome::ReadbackConfirmed)
            }
            Command::Brightness(level) => {
                let result = self.display.set_brightness(level);
                if result.is_ok() {
                    self.notify_osd("brightness", level);
                }
                desktop_result(result, Outcome::ReadbackConfirmed)
            }
            Command::BeginRefresh { expected, target } => desktop_result(
                self.display.begin_trial(expected, target).map(|_| ()),
                Outcome::ReadbackConfirmed,
            ),
            Command::FinishRefresh { id, keep } => desktop_result(
                self.display.finish_trial(&id, keep),
                Outcome::ReadbackConfirmed,
            ),
            Command::LowRefresh(enabled) => desktop_result(
                self.display.set_policy(&self.directory, enabled),
                Outcome::ConfigurationSaved,
            ),
            Command::DisplayTopologyChanged => {
                self.display.invalidate();
                self.telemetry.invalidate();
                self.next_sample = Instant::now();
                Receipt::new(Outcome::Applied)
            }
        }
    }
    fn keyboard_white_command(&mut self, level: u8) -> Receipt {
        self.desktop.clear_monochrome_observation();
        let receipt = self.hardware.set_keyboard_white(&mut self.desktop, u64::from(level));
        self.desktop.apply_monochrome_observation(&mut self.switches,
            matches!(receipt.facts().map(|f| f.device), Some(DeviceExecution::Unknown)));
        receipt
    }
    fn desktop_command(&mut self, request_id: u64, request: &PanelDesktopRequest, upload: Option<&[u8]>) -> Receipt {
        self.desktop.clear_monochrome_observation();
        use PanelDesktopRequest::*;
        let group = match request {
            PanelReadDesktop(value) => value.group.0,
            PanelSetKeyboardRgb(_) | PanelUndoKeyboardRgb(_) | PanelSetMonochrome(_)
            | PanelSetLightingZone(_) => 1,
            PanelSetColor(_) | PanelApplyIcc(_) | PanelImportIcc(_) => 2,
            PanelSetPowerPolicy(_) | PanelSelectPowerPlan(_) | PanelRecoverPowerPlans(_)
            | PanelSetLowRefresh(_) => 3,
            PanelScreenOff(_) => 0,
        };
        let mut receipt = match request {
            PanelSetPowerPolicy(value) if matches!(value.key.as_str(), "office" | "link") => {
                self.policies.edit(
                    &mut self.hardware,
                    &self.directory,
                    value.key == "link",
                    value.enabled,
                )
            }
            PanelSetLowRefresh(value) => desktop_result(
                self.display.set_policy(&self.directory, value.enabled),
                Outcome::ConfigurationSaved,
            ),
            PanelScreenOff(_) => self.screen_off(),
            _ => self
                .hardware
                .execute_desktop(&mut self.desktop, request_id, request, upload, &self.directory),
        };
        if group != 0 && receipt.payload.is_none() {
            let low = self.display.low_on_battery();
            receipt.payload = Some(
                json!({"Desktop":self.hardware.desktop_snapshot(&mut self.desktop,group,&self.policies.settings,low)}),
            );
        }
        self.desktop.apply_monochrome_observation(&mut self.switches,
            matches!(request, PanelSetMonochrome(_)) && matches!(receipt.outcome, Outcome::Unknown));
        receipt
    }
    fn screen_off(&mut self) -> Receipt {
        // SessionPower owns request/input restoration. Its existing 350ms delay
        // remains inside this actor turn; queueMs and executeMs distinguish it
        // from waiting for admission. CommandSent is not screen-state readback.
        let result = (|| -> Result<(), String> {
            let delay = self.power.begin_screen_off();
            if delay == 0 {
                return Err("息屏请求正在执行".into());
            }
            self.power.prepare_screen_off().map_err(|e| e.to_string())?;
            thread::sleep(Duration::from_millis(u64::from(delay)));
            self.power
                .capture_screen_off_input()
                .map_err(|e| e.to_string())?;
            super::window::request_screen_off()?;
            self.power.finish_screen_off();
            Ok(())
        })();
        if result.is_err() {
            let _ = self.power.cancel_screen_off();
        }
        desktop_result(result, Outcome::CommandSent)
    }
    fn read_camera_switch(&mut self) {
        let (camera, available) = self.camera.read(&self.hardware);
        self.switches["Camera"] = json!(camera);
        self.switches["CameraAvailable"] = json!(available);
    }
    fn read_overview_switch(&mut self, id: u32, key: &str) {
        self.switches[key] = json!(if id <= 2 || self.hardware.active() {
            crate::native_overview::switch_read(id)
        } else {
            None
        });
    }
    fn read_monochrome_switch(&mut self) {
        self.desktop.read_monochrome_switch(&mut self.switches);
    }
    fn read_shortcut_switch(&mut self, shortcut: &str) {
        match shortcut {
            "camera" => self.read_camera_switch(),
            "mic" => self.switches["Microphone"] = json!(crate::microphone_read()),
            "win" => {
                let win = crate::native_admission::or_native_win_lock(-1);
                self.switches["WinLock"] = json!(matches!(win, 0 | 1).then_some(win == 1));
            }
            "wifi" => self.read_overview_switch(1, "Wifi"),
            "bluetooth" => self.read_overview_switch(2, "Bluetooth"),
            "touchpad" => self.read_overview_switch(3, "Touchpad"),
            "fn" => self.read_overview_switch(4, "FnLock"),
            _ => {}
        }
    }
    fn panel_needs_display(&self, demand: u8) -> bool {
        let has = |list: &Value, names: &[&str]| {
            list.as_array().is_some_and(|items| {
                items.iter().filter_map(Value::as_str).any(|item| names.contains(&item))
            })
        };
        match demand {
            2 => has(&self.layouts["Overview"], &["display"]),
            3 | 4 => has(&self.layouts["Mini"]["Top"], &["refresh", "brightness"]),
            _ => false,
        }
    }
    fn read_visible_switches(&mut self, demand: u8) {
        match demand {
            2 => {
                for shortcut in [
                    "camera",
                    "mic",
                    "win",
                    "wifi",
                    "bluetooth",
                    "touchpad",
                    "fn",
                ] {
                    self.read_shortcut_switch(shortcut);
                }
            }
            3 | 4 => {
                let mini = &self.layouts["Mini"];
                let quick = mini["Quick"].as_array().cloned().unwrap_or_default();
                let keyboard = mini["Top"]
                    .as_array()
                    .is_some_and(|tiles| tiles.iter().any(|tile| tile == "keyboard"));
                for shortcut in quick.iter().filter_map(Value::as_str) {
                    self.read_shortcut_switch(shortcut);
                }
                if keyboard {
                    self.read_monochrome_switch();
                }
            }
            5 => self.read_monochrome_switch(),
            _ => {}
        }
    }
    fn read_switches(&mut self) {
        self.read_visible_switches(2);
        self.read_monochrome_switch();
    }
    fn notify_osd(&mut self, feature: &str, value: impl Into<Value>) {
        self.osd_sequence = self.osd_sequence.wrapping_add(1);
        let value: Value = value.into();
        self.osd_notice =
            Some(OsdNoticeFacts { sequence:self.osd_sequence, feature:feature.into(), value });
    }
    fn automatic_takeover(&mut self) {
        self.last_automatic = Some(Instant::now());
        self.automatic_attempts = self.automatic_attempts.saturating_add(1);
        let receipt = self.hardware.takeover_at_startup();
        self.automatic_pending = receipt
            .message
            .as_deref()
            .is_some_and(|m| {
                m.starts_with("请先正常退出其他硬件控制程序：")
                    || self.automatic_attempts < 3
                        && (m.starts_with("硬件读取失败")
                            || m.starts_with("EC 控制快照暂不可用")
                            || m == "Core驱动尚未就绪")
            });
        let _ = self.hardware.audit("resident.takeover", json!(receipt));
        if self.installed && matches!(receipt.outcome, Outcome::ReadbackConfirmed) {
            if let Some(restore) = self.hardware.restore_factory_mode() {
                let _ = self.hardware.audit("resident.factory-mode-restore", json!(restore));
            }
        }
        self.synchronize_keys();
    }
    fn evaluate(&mut self) {
        if self.automatic_pending
            && self
                .last_automatic
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(6))
        {
            self.automatic_takeover();
        }
        if let Err(error) = self.power.restore_on_input() {
            let _ = self.hardware.audit(
                "resident.power-request.failed",
                json!({"error":error.to_string()}),
            );
        }
        if self.hardware.active() {
            if let Err(error) = self.display.evaluate() {
                let _ = self
                    .hardware
                    .audit("resident.display-policy.failed", json!({"error":error}));
            }
        }
        self.policies
            .evaluate(&mut self.hardware, DeclaredRestore::from_preferences(&self.preferences));
    }
    fn synchronize_keys(&mut self) {
        if !self.hardware.active()
            || !self.hardware.classic()
            || !self.hardware.supports("performance")
            || !self.client.admission.accepting()
        {
            self.stop_keys();
            return;
        }
        if let Some(listener) = &self.listener {
            if self.key_recovery_used {
                return;
            }
            let failure = listener.status.lock().unwrap_or_else(|e| e.into_inner())["Failure"]
                .as_str()
                .map(str::to_owned);
            let Some(failure) = failure else {
                return;
            };
            let _ = self
                .hardware
                .audit("modekey.listener.failed", json!(failure));
            self.stop_keys();
            self.key_recovery_used = true;
        }
        let generation = self
            .client
            .generation
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_listener = stop.clone();
        let client = self.client.clone();
        let status = Arc::new(Mutex::new(
            json!({"Attempted":true,"Subscribed":false,"Failure":null}),
        ));
        let observed = status.clone();
        let thread = thread::spawn(move || {
            let queued = Arc::new(AtomicBool::new(false));
            let result = listen_mode_keys(|event| {
                if stop_listener.load(Ordering::Acquire)
                    || client.stop.load(Ordering::Acquire)
                    || client.generation.load(Ordering::Acquire) != generation
                {
                    return false;
                }
                if matches!(event, ModeKeyEvent::Subscribed) {
                    observed.lock().unwrap_or_else(|e| e.into_inner())["Subscribed"] = json!(true);
                }
                if let ModeKeyEvent::Pressed(code) = event {
                    let input = if queued.swap(true, Ordering::AcqRel) {
                        "Coalesced".into()
                    } else {
                        let key = ModeKeyPress {
                            generation,
                            code,
                            pressed: Instant::now(),
                            queued: queued.clone(),
                        };
                        match client.submit(Command::PhysicalKey(key), true) {
                            Ok(_) => "Queued".into(),
                            Err(receipt) => json!(receipt.outcome),
                        }
                    };
                    observed.lock().unwrap_or_else(|e| e.into_inner())["LastInput"] = input;
                }
                true
            });
            if let Err(error) = result {
                {
                    let mut status = observed.lock().unwrap_or_else(|e| e.into_inner());
                    status["Subscribed"] = json!(false);
                    status["Failure"] = json!(error.to_string());
                }
                let _ = client.sender.try_send(ActorMessage::KeyListenerFailed);
            }
        });
        self.listener = Some(Listener {
            stop,
            thread,
            status,
        });
    }
    fn stop_keys(&mut self) {
        self.last_key = None;
        self.key_recovery_used = false;
        if let Some(listener) = self.listener.take() {
            self.client.generation.fetch_add(1, Ordering::AcqRel);
            listener.stop.store(true, Ordering::Release);
            let _ = listener.thread.join();
        }
    }
    fn publish(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        // Capture at the original Actor publication points; no worker locks are merged.
        let ready = self.hardware.admission["ready"].clone();
        let preferences = panel_preferences(&self.preferences, &self.settings);
        let last_mini = Some(self.settings.last_mini);
        let layouts = self.layouts.clone();
        let active = self.hardware.active();
        let mode = json!(self.hardware.mode);
        let osd = osd_preferences(&self.preferences, &self.settings);
        let display = self.display.snapshot();
        let tuning = json!(self.hardware.tuning_baseline);
        let physical_mode = json!(self.listener.as_ref().map(|l|l.status.lock().unwrap_or_else(|e|e.into_inner()).clone()));
        let control = json!(self.hardware.state);
        let battery_limit = json!(self.hardware.battery_limit());
        let battery_writable = self.hardware.supports("battery");
        let admission = self.hardware.admission.clone();
        let faulted = self.hardware.faulted;
        let requested_fan_boost = json!(self.hardware.requested_boost);
        let keep_awake = Some(self.power.keep_awake_enabled());
        let waiting_for_takeover = self.automatic_pending;
        let physical_mode_attempted = self.listener.is_some();
        let switches = SwitchFacts::from_observed(&self.switches);
        let gpu = self.gpu.snapshot();
        let osd_notice = self.osd_notice.clone();
        let presentation_demand = self.presentation_demand;
        let accepting = self.client.admission.accepting();
        let telemetry = TelemetryFacts { summary:self.telemetry.summary.clone(), details:self.telemetry.details.clone(), tray:self.telemetry.tray.clone() };
        let a = &self.hardware.admission;
        let device = if a["ready"] == true {
            let (board, product, processor) = self.device_identity.get_or_insert_with(|| {
                (
                    super::platform::bios_string("BaseBoardProduct")
                        .unwrap_or_else(|| "未知".into()),
                    super::platform::bios_string("SystemProductName")
                        .unwrap_or_else(|| "未知".into()),
                    openrevo_core::driver::uefi_nvram::get_cpu_info().0,
                )
            });
            let declared = !self.hardware.classic();
            let supports_fn = declared && self.hardware.supports("fn_lock");
            Some(super::projection::build_device_info(a, (board, product, processor), declared, supports_fn,
                self.hardware.supports("custom_tuning")))
        } else {
            self.device_identity = None;
            None
        };
        let theme = self.plugins.theme();
        let snapshot = PublishedCoreState {
            published:true, revision:self.revision, initialized:true, preferences, last_mini, layouts, active, mode, osd, display,
            capabilities:CapabilityFacts::from_admission(&admission), fan_boost:control["FanClamp"].as_u64().map(|v|v&64!=0),
            battery_limit, battery_writable, faulted, requested_fan_boost, keep_awake, waiting_for_takeover,
            switches, gpu, osd_notice, presentation_demand, accepting, telemetry, device, theme,
            diagnostic:DiagnosticOpaque { ready, admission, tuning, physical_mode, control, physical_mode_attempted }
        };
        *self.client.snapshot.lock().unwrap_or_else(|e|e.into_inner()) = Arc::new(snapshot);
        (self.changed)();
    }
}

fn desktop_result(result: Result<(), String>, outcome: Outcome) -> Receipt {
    match result {
        Ok(()) => Receipt::new(outcome),
        Err(error) => Receipt::error(Outcome::Unknown, error),
    }
}

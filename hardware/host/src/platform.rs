//! Explicit candidate-only composition root. Verify both images before ownership.
use crate::{
    child::Child,
    cli::Entry,
    osd,
    pairing::{resident::ResidentGroup, Group},
    runtime::{Event, PanelError, Runtime, System},
    tray,
};
use hardware_adapter::{
    board::{Platform, Thermal},
    projection::{Facts, Limits},
    storage::Store,
    HardwareAdapter, HardwareCore,
};
use openme_core_domain::resident::PowerEvent;
use openme_ipc::{random, wait, Image, Namespace, Pipe, Result, CORE, UI};
use openme_protocol::{wire::Activation, *};
use openrevo_core::{
    driver::wmi_event_listener::{listen_mode_keys, ModeKeyEvent},
    hal,
    system::{
        hardware_probe::SystemInfoSnapshot, model_engine::ModelProfile, power_mode::FanTableData,
        resident_entry::ResidentKind,
    },
};
use std::{path::PathBuf, time::Instant};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
mod clocks;
mod color;
mod dc_power;
mod declared;
pub(crate) mod gpu;
pub mod helpers;
mod icc;
mod launcher;
pub(crate) mod lcd;
mod listener;
mod logon;
mod overlay;
mod probe;
mod rates;
mod recovery;
mod startup;
mod turbo_submode;
pub use startup::Stage;
mod switches;
mod updates;
use listener::Listener;
use openme_protocol::wire::Desktop as PanelEvent;
fn verified() -> Result<Group> {
    let path = std::env::current_exe()?;
    let group = Group::load(path.parent().ok_or("missing image root")?)?;
    let core = Image::sibling(CORE)?;
    core.authenticate(std::process::id(), None)?;
    core.verify_manifest(&Image::sibling(UI)?)?;
    Ok(group)
}
fn elevated() -> Result<bool> {
    use windows::Win32::{
        Foundation::HANDLE,
        Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    let mut raw = HANDLE::default();
    let mut token_info = TOKEN_ELEVATION::default();
    let mut size = 0;
    let expected = std::mem::size_of_val(&token_info) as u32;
    // SAFETY: query our own token into a fixed-size, aligned TOKEN_ELEVATION.
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw)?;
        let token = openme_ipc::Handle(raw);
        GetTokenInformation(
            token.0,
            TokenElevation,
            Some(std::ptr::addr_of_mut!(token_info).cast()),
            expected,
            &mut size,
        )?;
    }
    if size != expected {
        return Err("invalid token information length".into());
    }
    Ok(token_info.TokenIsElevated != 0)
}

const STOP_GUIDE:&str="UAC 拆分令牌可能导致会话不匹配。请在同一登录会话以与 Open-Me 相同的管理员权限执行 --candidate --stop，或从托盘退出";
fn preflight(entry: &Entry<'_>, query: impl FnOnce() -> Result<bool>) -> Result<()> {
    let guide = match entry {
        Entry::Candidate => "访问 UEFI/ACPI 硬件需要管理员权限，请以管理员身份运行 --candidate",
        Entry::Stop => STOP_GUIDE,
        Entry::Open | Entry::Logon => "请从已安装的 Open-Me 入口启动",
        _ => return Ok(()),
    };
    match query() {
        Ok(true) => Ok(()),
        Ok(false) => Err(guide.into()),
        Err(e) => Err(format!("无法核实管理员权限（{e}）。{guide}").into()),
    }
}
#[test]
fn token_gate_is_limited_to_live_entries() {
    for e in [Entry::Inspect("D:/payload")] {
        preflight(&e, || panic!("unexpected token query")).unwrap();
    }
    for e in [Entry::Candidate, Entry::Stop] {
        preflight(&e, || Ok(true)).unwrap();
        let msg = preflight(&e, || Ok(false)).unwrap_err().to_string();
        assert!(msg.contains("管理员") && msg.contains("--candidate"));
        if e == Entry::Stop {
            assert!(msg.contains("拆分令牌") && msg.contains("--stop") && msg.contains("托盘"));
        } else {
            assert!(msg.contains("UEFI/ACPI"));
        }
        assert!(preflight(&e, || Err("query error".into()))
            .unwrap_err()
            .to_string()
            .contains("无法核实"));
    }
}
pub fn execute(args: &[&str]) -> std::result::Result<(), (Stage, Box<dyn std::error::Error>)> {
    let mut stage = Stage::Entry;
    execute_inner(args, &mut stage).map_err(|e| (stage, e))
}
fn execute_inner(args: &[&str], stage: &mut Stage) -> Result<()> {
    let entry = crate::cli::parse(args)?;
    *stage = Stage::Token;
    preflight(&entry, elevated)?;
    *stage = Stage::Images;
    match entry {
        Entry::Candidate | Entry::Open | Entry::Logon => {
            let group = verified()?;
            let (_, open) = kind(entry)?;
            let installed = !matches!(args, ["--candidate"]);
            if installed != group.installed {
                return Err("resident location mismatch".into());
            }
            let startup = if installed {
                *stage = Stage::Login;
                let task = logon::validate(group.build(), open, stage)?;
                *stage = Stage::Wake;
                if open && logon::wake(group.build())? {
                    return Ok(());
                }
                Some(task)
            } else {
                None
            };
            Resident::start(args, group, startup, stage)?.run(open, stage)
        }
        Entry::Inspect(dir) => {
            let group = Group::load(std::path::Path::new(dir))?;
            println!(
                "build={} static_verified=true runtime_verified=false",
                group.build()
            );
            Ok(())
        }
        Entry::Stop => {
            let group = verified()?;
            if group.installed {
                return Err("not a candidate".into());
            }
            let mut c = Pipe::connect(&Namespace::paired(group.build())?, true)?;
            Image::sibling(CORE)?
                .authenticate(c.peer()?, None)
                .map_err(|e| format!("{e}。{STOP_GUIDE}"))?;
            c.write(&Activation::Stop.encode())?;
            wait_for_release(|ms| {
                wait(&[c.arm()?], ms)?;
                c.read()
            })?;
            c.write(b"received")?;
            Ok(())
        }
    }
}
const REPAIR_PENDING: &[u8] = b"repair-pending";
fn wait_for_release(mut receive: impl FnMut(u32) -> Result<Vec<u8>>) -> Result<()> {
    let mut response = receive(30_000)?;
    if response == REPAIR_PENDING {
        // At most 64 exports and restores at 20 s each, plus reset and OEM
        // operations. Only the authenticated owner can extend the wait, once.
        response = receive(3_600_000)?;
    }
    if response != b"released" {
        return Err("shutdown not confirmed".into());
    }
    Ok(())
}
fn authenticate_control(c: &mut Pipe, installed: bool) -> Result<Activation> {
    c.accept()?;
    Image::sibling(CORE)?.authenticate(c.peer()?, None)?;
    match (installed, Activation::decode(&c.read()?)?) {
        (true, Activation::Preferred) => Ok(Activation::Preferred),
        (false, Activation::Stop) => Ok(Activation::Stop),
        _ => Err("invalid resident control".into()),
    }
}
trait Actor {
    fn step(&mut self) -> Result<Vec<Activation>>;
    fn activate(&mut self, seq: WakeSequence, what: Activation) -> Result<()>;
    fn shutdown(&mut self) -> Result<()>;
    fn drained(&self) -> bool;
    fn awaiting_frame(&self) -> bool;
    fn started(&mut self, open: bool);
}
fn drive(actor: &mut impl Actor, open: bool, stage: &mut Stage) -> Result<()> {
    *stage = Stage::Panel;
    let mut seq = u64::from(open);
    if open {
        actor.activate(WakeSequence(seq), Activation::Preferred)?;
    }
    // A manual launch requires a visible frame, while silent logon has no panel.
    while !actor.drained() {
        if *stage == Stage::Panel && !actor.awaiting_frame() {
            actor.started(open);
            *stage = Stage::Runtime;
        }
        for event in actor.step()? {
            if event == Activation::Stop {
                actor.shutdown()?;
                break;
            }
            seq = seq.checked_add(1).ok_or("wake counter exhausted")?;
            actor.activate(WakeSequence(seq), event)?;
        }
    }
    Ok(())
}

fn status() -> Option<SYSTEM_POWER_STATUS> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.ok()?;
    Some(s)
}
pub(crate) fn cpu_times() -> Option<[u64; 3]> {
    use windows::Win32::{Foundation::FILETIME, System::Threading::GetSystemTimes};
    let (mut idle, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    Some(
        [idle, kernel, user]
            .map(|v| (u64::from(v.dwHighDateTime) << 32) | u64::from(v.dwLowDateTime)),
    )
}
pub(crate) fn online() -> Option<bool> {
    match status()?.ACLineStatus {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}
fn battery() -> Option<u16> {
    let p = status()?;
    (p.BatteryLifePercent <= 100 && p.BatteryFlag & 128 == 0).then_some(p.BatteryLifePercent.into())
}
fn stop_batch(events: &[tray::Event]) -> bool {
    events
        .iter()
        .any(|e| matches!(e, tray::Event::Open(Activation::Stop)))
}
#[test]
fn r34_stop_wins_both_sleep_orderings() {
    let sleep = tray::Event::Power(4, 0);
    let stop = tray::Event::Open(Activation::Stop);
    assert!(stop_batch(&[sleep, stop]) && stop_batch(&[stop, sleep]));
    assert!(!stop_batch(&[sleep, tray::Event::Power(18, 0)]));
}
fn power(code: usize, read: impl FnOnce() -> Option<bool>) -> Option<PowerEvent> {
    match code {
        7 | 18 => Some(PowerEvent::Resume), // user / automatic resume
        4 => Some(PowerEvent::Sleep),       // PBT_APMSUSPEND
        10 => read().map(|on| {
            if on {
                PowerEvent::Plug
            } else {
                PowerEvent::Unplug
            }
        }),
        _ => None,
    }
}
fn kind(entry: Entry<'_>) -> Checked<(ResidentKind, bool)> {
    match entry {
        Entry::Candidate => Ok((ResidentKind::Candidate, true)),
        Entry::Open => Ok((ResidentKind::Installed, true)),
        Entry::Logon => Ok((ResidentKind::Installed, false)),
        _ => Err("not a resident"),
    }
}

fn assemble(
    lease: OperationLease,
    owner: HardwareAdapter,
    root: PathBuf,
    slot: lcd::Shared,
    gpu: gpu::Shared,
    controls: switches::DesktopControls,
    startup: Option<hardware_adapter::board::LoginTask>,
    stage: &mut Stage,
) -> Checked<(HardwareCore, [bool; 3], crate::audit::Audit)> {
    // Group::load holds the build and all its ancestors against renames.
    let ensure = |d: &std::path::Path| -> Checked<std::fs::File> {
        if let Err(e) = std::fs::create_dir(d) {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err("candidate data directory unavailable");
            }
        }
        local_files::pin(d).map_err(|_| "untrusted candidate directory")
    };
    *stage = Stage::Store;
    let _pin = ensure(&root)?;
    let mut audit = crate::audit::Audit::new(&root);
    let result = (|| {
        for name in ["data", "maintenance"] {
            ensure(&root.join(name))?;
        }
        let mut store = Store::open(&root).map_err(|_| "unsafe or locked store")?;
        store.bind_dc_policy(dc_power::begin);
        store
            .initialize_clean()
            .map_err(|_| "cannot initialize candidate store")?;
        *stage = Stage::Ownership;
        let mut panel_route = ChargeRoute::Unsupported;
        let panel_id = probe::identity();
        let family = declared::classify(
            &panel_id,
            matches!(
                hardware_adapter::board::family::family(&panel_id),
                ChargeRoute::ExternalPlugin(_)
            ),
        );
        let native = owner.while_owned(|| {
            *stage = Stage::Hal;
            let id = &panel_id;
            let declared = !declared::native(id);
            let route = hardware_adapter::board::family::family(id);
            let external = matches!(
                route,
                ChargeRoute::ExternalPlugin(_) | ChargeRoute::Unsupported
            );
            if route == ChargeRoute::LegacyBlocked && declared {
                panel_route = route;
            }
            if external && !declared {
                let next = probe::identity();
                if [&id.board_model, &id.system_product, &id.bios_version]
                    .iter()
                    .any(|s| s.trim().is_empty())
                    || id.board_model != next.board_model
                    || id.system_product != next.system_product
                    || id.bios_version != next.bios_version
                {
                    return Err("unstable platform identity");
                }
                panel_route = route;
            }
            // On a non-Tongfang platform the Windows controls are independent
            // of an EC. Once native admission starts, propagate real errors.
            let panel_only =
                declared || external || !openrevo_core::hal::platform_probe::is_tongfang_family();
            probe::native_if_unmatched(panel_only, || {
                probe::collect(
                    slot.clone(),
                    gpu,
                    Box::new(controls.clone()),
                    &mut audit,
                    &store,
                    root.clone(),
                    stage,
                )
            })
        })?;
        *stage = Stage::Binding;
        let mut binding_error = |error| match error {
            hardware_adapter::board::AssemblyError::Configuration => {
                *stage = Stage::Store;
                "configuration load failed"
            }
            hardware_adapter::board::AssemblyError::Binding(reason) => reason,
        };
        let Some((base, mut platform, facts)) = native else {
            let (family, proof) = if family.bld() {
                use openme_protocol::DisplayTopology::*;
                let (topology, proof) = owner.while_owned(|| Ok(gpu::panel_proof()))?;
                if matches!(
                    (family, topology),
                    (PanelRoute::T140, Integrated) | (PanelRoute::Mrid6, Nvidia)
                ) && proof.is_some()
                {
                    (family, proof.map(std::rc::Rc::new))
                } else {
                    (PanelRoute::External, None)
                }
            } else {
                (family, None)
            };
            let mut basic = probe::basic_panel();
            basic.active_theme = store.persisted_active_theme();
            basic.charge = ChargeState::for_route(match (family, panel_route) {
                (_, ChargeRoute::LegacyBlocked) => ChargeRoute::LegacyBlocked,
                (PanelRoute::T140 | PanelRoute::Mrid6, _) => {
                    ChargeRoute::ExternalPlugin(PluginSlot::Baolongda)
                }
                (PanelRoute::P916, _) => ChargeRoute::ExternalPlugin(PluginSlot::Xingyao),
                (PanelRoute::Ip3, _) => ChargeRoute::ExternalPlugin(PluginSlot::Ip3),
                (_, r) => r,
            });
            let (rates, _) = owner.while_owned(|| Ok(rates::initial()))?;
            let busy = slot.clone();
            let read = slot.clone();
            let windows = hardware_adapter::board::WindowsPanel {
                switches: Box::new(controls.clone()),
                observe_brightness: Box::new(move || read.borrow_mut().initial()),
                brightness: Box::new(move |v| slot.borrow_mut().take(v)),
                busy: Box::new(move || busy.borrow().busy()),
                rates,
                icc: Box::new(icc::Controller::new(root.clone())),
                color: Box::new(color::ColorEngine::default()),
            };
            let keyboard = declared::keyboard(&panel_id, &mut audit.machine, proof.clone());
            use openme_protocol::diagnostics::ProfileMatch;
            audit.machine.profile_match = match family {
                PanelRoute::External => ProfileMatch::External,
                PanelRoute::Windows => ProfileMatch::Windows,
                _ => ProfileMatch::Manifest,
            };
            let channel = declared::Channel::new(panel_id, family, controls, proof);
            let actor = HardwareCore::assemble_channels(
                lease,
                owner,
                basic,
                store,
                startup,
                keyboard,
                Some(Box::new(channel)),
                Some(windows),
            )
            .map_err(&mut binding_error)?;
            return Ok((actor, [false; 3]));
        };
        platform.startup = startup;
        let supported = platform.native_modes;
        let unknown = base.mode_unknown();
        let (actor, _) = HardwareCore::assemble(lease, owner, base, store, platform, facts)
            .map_err(binding_error)?;
        let restricted = actor.current().mode_unknown();
        if unknown {
            use crate::audit::{Op, Status};
            let live =
                (!restricted && !actor.current().mode_pending).then_some(actor.current().mode);
            audit.record(
                Op::ModeRecovery { live },
                if live.is_none() {
                    Status::ReadOnly
                } else {
                    Status::Confirmed
                },
            );
        }
        Ok((actor, [supported; 3]))
    })();
    if result.is_err() {
        audit.record(
            crate::audit::Op::BootFailure(*stage as u8),
            crate::audit::Status::Fatal,
        );
    }
    result.map(|(actor, modes)| (actor, modes, audit))
}
struct Connection {
    frame_deadline: Instant,
    pipe: Pipe,
    child: Child,
}
fn machine(
    id: &SystemInfoSnapshot,
    matched: Option<&str>,
) -> openme_protocol::diagnostics::Machine {
    use openme_protocol::diagnostics::{descriptor, Machine};
    let cpu = id.cpu_name.split('@').next().unwrap_or("");
    let cpu = cpu.split(" w/ Radeon ").next().unwrap_or("");
    Machine {
        model: matched.and_then(descriptor),
        product: descriptor(&id.system_product),
        board: descriptor(&id.board_model),
        bios: descriptor(&id.bios_version),
        cpu: descriptor(cpu.trim()),
        os: descriptor(&id.os_caption),
        ..Default::default()
    }
}
pub struct Desktop {
    launcher: launcher::Manager,
    updates: updates::Manager,
    repair: recovery::Manager,
    controls: switches::DesktopControls,
    connection: Option<Connection>,
    overlay: Option<osd::Message>,
    helpers: helpers::Coordinator,
}
impl System for Desktop {
    fn ac_online(&self) -> Option<bool> {
        online()
    }
    fn screen_pending(&self) -> bool {
        self.controls.pending()
    }
    fn begin_open(&mut self, target: OpenTarget) -> bool {
        self.launcher.start(target)
    }
    fn poll_open(&mut self) -> Option<OpenResult> {
        self.launcher.poll()
    }
    fn query_startup(&mut self) -> Option<bool> {
        logon::task(None)
    }
    fn update_preparing(&self) -> bool {
        self.updates.phase() == CommunityPhase::Preparing
    }
    fn update_active(&self) -> bool {
        self.updates.active_job()
    }
    fn repair_active(&self) -> bool {
        self.repair.running()
    }
    fn join_repair(&mut self) -> Option<wire::RepairState> {
        self.repair.join()
    }
    fn repair(&mut self, request: Option<(Revision, PowerSnapshot)>) -> wire::RepairState {
        self.repair.request(request)
    }
    fn community(&mut self, op: openme_protocol::CommunityOp) -> openme_protocol::Community {
        self.updates.request(op)
    }
    fn discard_panel(&mut self) {
        // The private Job owns only the child launched for this connection.
        drop(self.connection.take());
    }
    fn send(&mut self, data: &[u8]) -> Checked<()> {
        self.connection
            .as_ref()
            .ok_or("no peer")?
            .pipe
            .write(data)
            .map_err(|_| "pipe failed")
    }
    fn event(&mut self, e: Event) {
        if matches!(e, Event::PanelClosed | Event::StopAccepting) {
            self.launcher.cancel();
        }
        match e {
            Event::Feature(name, on) => self.overlay = Some(osd::Message::feature(name, on)),
            Event::TestOsd => self.overlay = Some(osd::Message::feature("caps_lock", true)),
            Event::TurboOsd(variant) => {
                let mut message = osd::Message::mode(3);
                message.text = variant.label().into();
                self.overlay = Some(message);
            }
            Event::Osd(mode, _) => {
                let mut message = osd::Message::mode((mode + 1) as u8);
                if mode == 3 {
                    message.text = "自定义模式".into();
                }
                self.overlay = Some(message);
            }
            Event::PanelClosed => self.helpers.panel_closed(),
            Event::StopAccepting => {
                self.controls.stop();
                self.helpers.stop();
            }
            Event::Cleanup => self.helpers.cleanup(),
            _ => {}
        }
    }
    fn installer(&mut self) -> bool {
        self.helpers.install()
    }
}
pub struct Resident {
    installed: bool,
    tray: tray::Tray,
    listener: Option<Listener>,
    runtime: Runtime<HardwareAdapter, Desktop>,
    group: ResidentGroup,
    control: Pipe,
    external_stop: bool,
    open_deadline: Option<Instant>,
    deadline: Option<Instant>,
    available: [bool; 3],
    generation: u64,
}
pub(crate) fn report_quick(receipt: Receipt) {
    if !receipt.outcome.accepted() {
        eprintln!(
            "Resident command {:?}: {}",
            receipt.outcome,
            match receipt.message.as_deref() {
                Some("charge capability not confirmed") => "限充写入权限未确认，仅可查看",
                Some("charge pre-read unavailable") => "无法读取当前上限，未写入",
                Some("charge write unconfirmed") => "限充写入未确认，请检查当前上限",
                message => message.unwrap_or("not confirmed"),
            }
        );
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Signal {
    Tray,
    Listener,
    Control,
    Pipe,
    Exited,
    Lcd,
    Gpu,
}
struct WaitPlan {
    handles: Vec<HANDLE>,
    signals: Vec<Signal>,
}
impl WaitPlan {
    fn new(
        tray: HANDLE,
        listener: Option<HANDLE>,
        control: Option<HANDLE>,
        panel: Option<[HANDLE; 2]>,
        lcd: Option<HANDLE>,
        gpu: Option<HANDLE>,
    ) -> Self {
        // WaitForMultipleObjects selects the first ready handle. Keep the
        // previous relative order, including pipe before child exit.
        let slots = [
            Some((tray, Signal::Tray)),
            listener.map(|h| (h, Signal::Listener)),
            control.map(|h| (h, Signal::Control)),
            panel.map(|[h, _]| (h, Signal::Pipe)),
            panel.map(|[_, h]| (h, Signal::Exited)),
            lcd.map(|h| (h, Signal::Lcd)),
            gpu.map(|h| (h, Signal::Gpu)),
        ];
        let (handles, signals) = slots.into_iter().flatten().unzip();
        Self { handles, signals }
    }
    fn signal(&self, index: usize) -> Checked<Signal> {
        self.signals
            .get(index)
            .copied()
            .ok_or("unexpected resident wait index")
    }
}
fn wait_budget(
    now: Instant,
    runtime: Option<u32>,
    controls: u32,
    opening: Option<Instant>,
    drain: Option<Instant>,
) -> u32 {
    crate::runtime::earliest(now, runtime, [opening, drain])
        .unwrap_or(u32::MAX)
        .min(controls)
}

impl Actor for Resident {
    fn awaiting_frame(&self) -> bool {
        self.runtime.awaiting_frame()
    }
    fn started(&mut self, open: bool) {
        // A second wake may already be in flight. Its own control reply
        // waits for its frame, independent of the first successful reveal.
        let missing = open && (self.runtime.idle() || self.runtime.stopping());
        if missing {
            self.runtime.record(
                crate::audit::Op::Attach,
                crate::audit::Status::PeerDisconnect,
            );
        }
        if self.installed {
            startup::notify(missing);
        }
    }
    fn activate(&mut self, seq: WakeSequence, what: Activation) -> Result<()> {
        if !self.runtime.stopping() && !self.runtime.connecting() {
            if let Some(target) = what.target(self.runtime.current()?.options) {
                self.attach(seq, target)?
            }
        }
        Ok(())
    }
    fn shutdown(&mut self) -> Result<()> {
        self.deadline
            .get_or_insert_with(|| Instant::now() + std::time::Duration::from_secs(20));
        Ok(self.runtime.panel(Runtime::shutdown)?)
    }
    fn drained(&self) -> bool {
        self.runtime.ready_to_finish()
    }
    fn step(&mut self) -> Result<Vec<Activation>> {
        self.pump()
    }
}
impl Resident {
    fn run(mut self, open: bool, stage: &mut Stage) -> Result<()> {
        drive(&mut self, open, stage)?;
        drop(self.tray);
        drop(self.listener);
        self.runtime.finish()?;
        if !self.external_stop {
            self.runtime.sys.updates.commit()?;
        }
        if self.external_stop {
            self.control.write(b"released")?;
            if self.control.read()? != b"received" {
                return Err("shutdown ack missing".into());
            }
        }
        Ok(())
    }
    fn start(
        args: &[&str],
        group: Group,
        startup: Option<hardware_adapter::board::LoginTask>,
        stage: &mut Stage,
    ) -> Result<Self> {
        *stage = Stage::Images;
        let installed = group.installed;
        let root = if installed {
            openme_ipc::installation()?.join("state")
        } else {
            std::path::Path::new(r"D:\OpenMe\build-out")
                .join(group.build())
                .join("candidate-data")
        };
        let lease = OperationLease {
            generation: SessionGeneration(1),
            serial: random()?,
        };
        let controls = switches::DesktopControls::default();
        let sys = Desktop {
            launcher: launcher::Manager::new(root.clone()),
            updates: Default::default(),
            repair: recovery::Manager::new(root.clone()),
            controls: controls.clone(),
            connection: None,
            overlay: None,
            helpers: Default::default(),
        };
        let mut config = None;
        let display = lcd::Shared::default();
        let gpu = gpu::Shared::default();
        let mut runtime =
            Runtime::start(args, group.build(), &group.files(), lease, sys, |entry| {
                let (role, _) = kind(entry)?;
                let entry = role.enter(false).map_err(|e| e.code().0);
                *stage = Stage::owner(&entry);
                let owner = HardwareAdapter::from_entry(entry)?;
                let (actor, modes, audit) = assemble(
                    lease,
                    owner,
                    root,
                    display.clone(),
                    gpu.clone(),
                    controls,
                    startup,
                    stage,
                )?;
                config = Some((modes, audit));
                Ok(actor)
            })?;
        let group = ResidentGroup::new(group);
        let native = !runtime.current()?.declarative;
        runtime.display = Some(display);
        runtime.schedule_rates();
        if native {
            runtime.gpu = Some(gpu);
            runtime.schedule_charge_sync();
        }
        let (available, audit) = config.ok_or("missing owner")?;
        *stage = Stage::Control;
        let control = Pipe::listen(&Namespace::paired(group.build())?, true)?;
        *stage = Stage::Tray;
        let tray = tray::Tray::start(group.build(), runtime.current()?, false)?;
        runtime.fence = tray.fence.clone();
        *stage = Stage::Listener;
        let listener = native
            .then(|| Listener::start(0, Instant::now(), tray.fence.clone()).ok())
            .flatten();
        runtime.enable_audit(audit);
        runtime.diagnostics.mode_key_worker = native.then_some(listener.is_some());
        if native && listener.is_none() {
            runtime.record(
                crate::audit::Op::ModeListener,
                crate::audit::Status::Unknown,
            );
        }
        Ok(Self {
            installed,
            runtime,
            tray,
            group,
            available,
            generation: 0,
            listener,
            control,
            external_stop: false,
            open_deadline: None,
            deadline: None,
        })
    }
    pub fn attach(&mut self, seq: WakeSequence, target: Target) -> Result<()> {
        if self.runtime.sys.connection.is_some() {
            return Ok(self.runtime.panel(|rt| rt.wake(seq, target))?);
        }
        let lease = self.runtime.next_lease()?;
        let ns = Namespace::paired(&format!("{:016x}{:016x}", random()?, random()?))?;
        let mut pipe = match Pipe::listen(&ns, false) {
            Ok(pipe) => pipe,
            Err(e) => {
                eprintln!("Panel listen failed: {e}");
                return Ok(());
            }
        };
        let ui = Image::sibling(UI)?;
        Image::sibling(CORE)?.verify_manifest(&ui)?;
        let child = match Child::launch(&ns, &ui, lease, target, self.runtime.current()?.profile) {
            Ok(child) => child,
            Err(e) => {
                eprintln!("Panel launch failed: {e}");
                return Ok(());
            }
        };
        match openme_ipc::wait_until(&[pipe.signal(), child.handle()], 10000)? {
            Some(0) => (),
            Some(1) | None => {
                eprintln!("Panel exited or timed out before connecting");
                return Ok(());
            }
            _ => return Err("unexpected handshake wait index".into()),
        }
        let peer = match pipe.accept().and_then(|_| pipe.peer()) {
            Ok(peer) => peer,
            Err(e) => {
                eprintln!("Panel handshake failed: {e}");
                return Ok(());
            }
        };
        ui.authenticate(peer, Some(child.id))?;
        self.group.reverify()?;
        Image::sibling(CORE)?.verify_manifest(&ui)?;
        self.runtime.attach(lease, seq, target)?;
        self.runtime.sys.connection = Some(Connection {
            pipe,
            child,
            frame_deadline: Instant::now() + std::time::Duration::from_secs(10),
        });
        Ok(())
    }
    pub fn pump(&mut self) -> Result<Vec<Activation>> {
        let rt = &mut self.runtime;
        rt.sync_session();
        if rt.fence.stopped() && !rt.stopping() {
            return Ok(vec![Activation::Stop]);
        }
        rt.expire_at(Instant::now())?;
        rt.panel(Runtime::poll_display)?;
        rt.panel(Runtime::poll_open)?;
        rt.panel(Runtime::flush_settings)?;
        if let Some(success) = self
            .open_deadline
            .and_then(|end| rt.open_result(Instant::now() >= end))
        {
            self.open_deadline = None;
            let reply: &[u8] = if success { b"accepted" } else { b"failed" };
            if self.control.write(reply).is_ok() && success {
                let _ = self.control.read();
            }
            self.control.rearm()?;
        }
        let mut wakes = Vec::new();
        // The last discarded worker may have exited between drive() and
        // poll_display(). The outer loop must recheck drain before blocking.
        // Sample before checking drain: if the worker finishes between the
        // two checks we either finish now or retain the bounded wake.
        let repairing = rt.sys.repair.running();
        if rt.ready_to_finish() {
            return Ok(wakes);
        }
        if !rt.stopping() {
            if rt.update_must_yield() {
                rt.sys.updates.yield_to_resume();
            }
            let blocked = rt.sys.updates.phase() == CommunityPhase::Preparing
                && (rt.update_conflict() || rt.tray_pending || rt.sys.launcher.pending());
            let verified = rt.sys.updates.poll(blocked);
            rt.diagnostics.update(rt.sys.updates.phase());
            if verified {
                rt.fence.stop(false);
                return Ok(vec![Activation::Stop]);
            }
        }
        let controls = rt.sys.controls.poll().min(rt.sys.updates.wait_ms());
        let controls = if rt.sys.launcher.pending() {
            controls.min(25)
        } else {
            controls
        };
        let controls = if repairing {
            controls.min(250)
        } else {
            controls
        };
        let frame = rt
            .sys
            .connection
            .as_ref()
            .filter(|_| rt.awaiting_frame())
            .map(|c| c.frame_deadline);
        if frame.is_some_and(|at| Instant::now() >= at) {
            rt.disconnect("first frame timeout")?;
            return Ok(wakes);
        }
        let panel = if let Some(c) = rt.sys.connection.as_mut() {
            let signal = match c.pipe.arm() {
                Ok(signal) => signal,
                Err(_) => {
                    rt.disconnect("pipe arm failed")?;
                    return Ok(wakes);
                }
            };
            Some([signal, c.child.handle()])
        } else {
            None
        };
        // The actor exclusively owns all slots until wait returns. Workers
        // only signal, never replace the handles in this plan.
        let plan = WaitPlan::new(
            self.tray.signal(),
            self.listener.as_ref().map(|l| l.signal.0),
            (!self.external_stop && self.open_deadline.is_none()).then(|| self.control.signal()),
            panel,
            rt.display.as_ref().and_then(|s| s.borrow().signal()),
            rt.gpu.as_ref().and_then(|s| s.borrow().signal()),
        );
        let now = Instant::now();
        // The 20 s deadline applies to UI and device drain only. A confirmed
        // maintenance transaction owns its own operation timeouts.
        let drain_deadline = self.deadline.filter(|_| !rt.io_drained());
        if drain_deadline.is_some_and(|at| now >= at) {
            return Err("panel drain timeout".into());
        }
        let next = frame.into_iter().chain(self.open_deadline).min();
        let timeout = wait_budget(now, rt.wait_ms(), controls, next, drain_deadline);
        let index = openme_ipc::wait_until(&plan.handles, timeout)?;
        rt.sync_session();
        if rt.fence.stopped() && !rt.stopping() {
            return Ok(vec![Activation::Stop]);
        }
        match index.map(|i| plan.signal(i)).transpose()? {
            None => {
                rt.expire_at(Instant::now())?;
            }
            Some(Signal::Tray) => {
                let stamp = rt.fence.stamp();
                let events = self.tray.drain()?;
                if !rt.stopping() && (rt.fence.stopped() || stop_batch(&events)) {
                    rt.fence.stop(false);
                    return Ok(vec![Activation::Stop]);
                }
                for event in events {
                    if rt.stopping() || !rt.fence.admits_event(stamp, event) {
                        continue;
                    }
                    match event {
                        tray::Event::Open(a) => wakes.push(a),
                        tray::Event::Hover => rt.begin_hover(),
                        tray::Event::Run(q) => match q.command(rt.current()?) {
                            Ok(c) if rt.sys.update_preparing() || rt.repair_blocks(&c) => {
                                rt.tray_error = true
                            }
                            Ok(_) if rt.idle() && rt.gpu_busy() => {
                                rt.tray_error = true;
                                eprintln!("GPU observation busy")
                            }
                            Ok(c)
                                if rt.current()?.declarative && !c.candidate_for(rt.current()?) =>
                            {
                                rt.tray_error = true;
                            }
                            Ok(c @ (Command::ReadGpu | Command::Gpu { .. })) if rt.idle() => {
                                rt.panel(|rt| rt.tray_gpu(c))?
                            }
                            Ok(c) if c.candidate_allowed() && rt.idle() => {
                                let receipt = rt.quick(q)?;
                                rt.tray_error = !receipt.outcome.accepted();
                                report_quick(receipt);
                            }
                            Ok(c) if c.candidate_allowed() => {
                                rt.panel(|rt| rt.desktop(PanelEvent::Run(q)))?;
                            }
                            _ => {
                                rt.tray_error = true;
                                eprintln!("Tray command unavailable or stale");
                            }
                        },
                        tray::Event::DisplayChanged => rt.panel(Runtime::topology_changed)?,
                        tray::Event::Power(code, posted) => {
                            // PBT_APMPOWERSTATUSCHANGE and automatic resume. An
                            // unknown supply must also invalidate the prior level.
                            if matches!(code, 4 | 7 | 10 | 18) {
                                // Resume and topology changes evaluate immediately. Only an
                                // actual AC/DC notification needs the short settling window.
                                let event = power(code, online);
                                if rt.fence.stamp() == stamp {
                                    rt.panel(|rt| rt.display_power_at(event, Some(posted)))?;
                                }
                            }
                        }
                        tray::Event::Settings => {
                            if let Some(wake) = rt.request_settings() {
                                wakes.push(wake);
                            }
                        }
                    }
                }
            }
            Some(Signal::Listener) => {
                let Some(listener) = self.listener.as_ref() else {
                    return Ok(wakes);
                };
                let origin = listener.origin;
                let (events, lost) = listener.take().unwrap_or_else(|_| (vec![], true));
                for (g, t) in events {
                    self.mode_key(g, t, origin.elapsed().as_millis() as u64)?;
                }
                if lost {
                    self.listener = None;
                    if self.listener_lost() {
                        self.listener =
                            Listener::start(self.generation, origin, self.tray.fence.clone()).ok();
                    }
                    self.runtime.diagnostics.mode_key_worker = Some(self.listener.is_some());
                    if self.listener.is_none() {
                        self.runtime.record(
                            crate::audit::Op::ModeListener,
                            crate::audit::Status::Unknown,
                        );
                    }
                }
                return Ok(wakes);
            }
            Some(Signal::Control) => {
                let request = authenticate_control(&mut self.control, self.installed);
                if matches!(request, Ok(Activation::Stop)) {
                    if rt.sys.repair.running() {
                        // A caller that leaves early must not interrupt maintenance.
                        let _ = self.control.write(REPAIR_PENDING);
                    }
                    rt.fence.stop(false);
                    self.external_stop = true;
                    wakes.push(Activation::Stop)
                } else if matches!(request, Ok(Activation::Preferred)) {
                    // Keep the control pipe out of the wait set while the UI
                    // authenticates, renders, or resumes a closing panel.
                    self.open_deadline = Some(Instant::now() + std::time::Duration::from_secs(21));
                    wakes.push(Activation::Preferred);
                } else {
                    self.control.rearm()?
                }
            }
            Some(Signal::Lcd | Signal::Gpu) => rt.panel(Runtime::poll_display)?,
            Some(Signal::Pipe) => {
                rt.panel(|rt| {
                    let c = rt.sys.connection.as_mut().ok_or("not connected")?;
                    let peer = c
                        .pipe
                        .peer()
                        .map_err(|_| PanelError::Peer("pipe peer unavailable"))?;
                    if peer != c.child.id.0 {
                        return Err(PanelError::Fatal("peer changed"));
                    }
                    let bytes = c
                        .pipe
                        .read()
                        .map_err(|_| PanelError::Peer("pipe read failed"))?;
                    rt.receive(&bytes)
                })?;
                if rt.idle() {
                    if let Some(c) = rt.sys.connection.take() {
                        if openme_ipc::wait_until(&[c.child.handle()], 4000)?.is_none() {
                            eprintln!("Panel failed to exit after ExitAck; retiring its job");
                        }
                    }
                }
            }
            Some(Signal::Exited) => rt.disconnect("unexpected panel exit")?,
        }
        let overlay = rt.sys.overlay.take();
        let detail = if wakes.contains(&Activation::Stop) {
            None
        } else {
            rt.hover_detail()
        };
        self.tray.update(
            rt.current()?,
            overlay,
            rt.tray_pending,
            rt.tray_error,
            detail,
        );
        Ok(wakes)
    }
    pub fn mode_key(&mut self, generation: u64, at: u64, now: u64) -> Result<()> {
        // Count delivered WMI notifications even when stale or debounced.
        // A live worker alone does not establish that firmware sent a key.
        let diag = &mut self.runtime.diagnostics;
        diag.mode_key_events = diag.mode_key_events.saturating_add(1);
        if self.generation == generation
            && now >= at
            && now - at < 2000
            && self.runtime.press(generation, at) == openme_core_domain::resident::Press::Queued
        {
            if let Some(receipt) = self.runtime.key(generation, now, self.available, online)? {
                report_quick(receipt);
            }
            let overlay = self.runtime.sys.overlay.take();
            let detail = self.runtime.hover_detail();
            self.tray.update(
                self.runtime.current()?,
                overlay,
                self.runtime.tray_pending,
                self.runtime.tray_error,
                detail,
            );
        }
        Ok(())
    }
    pub fn listener_lost(&mut self) -> bool {
        let retry = self.runtime.listener_failed(self.generation);
        self.generation += 1;
        retry
    }
}
// The listener owns COM on its own thread. It only posts key notifications,
// never a HAL reference. An idle callback is a cancellation checkpoint.
pub fn mode_listener<F: FnMut(Option<(u64, u64)>) -> bool>(
    generation: u64,
    origin: Instant,
    mut post: F,
) -> Checked<()> {
    listen_mode_keys(|e| match e {
        ModeKeyEvent::Pressed(_) => post(Some((generation, origin.elapsed().as_millis() as u64))),
        _ => post(None),
    })
    .map_err(|_| "mode listener failed")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn child_exit_requires_the_exact_process_slot() {
        use Signal::*;
        // Synthetic values are compared only, never passed to the OS.
        let id = |i: usize| HANDLE(i as _);
        for mask in 0..32 {
            let enabled = |bit| mask & bit != 0;
            let plan = WaitPlan::new(
                id(1),
                enabled(16).then_some(id(2)),
                enabled(1).then_some(id(3)),
                enabled(2).then_some([id(4), id(5)]),
                enabled(4).then_some(id(6)),
                enabled(8).then_some(id(7)),
            );
            let mut expected = vec![(1, Tray)];
            if enabled(16) {
                expected.push((2, Listener));
            }
            if enabled(1) {
                expected.push((3, Control));
            }
            if enabled(2) {
                expected.extend([(4, Pipe), (5, Exited)]);
            }
            if enabled(4) {
                expected.push((6, Lcd));
            }
            if enabled(8) {
                expected.push((7, Gpu));
            }
            assert_eq!(plan.handles.len(), expected.len());
            for (i, (value, signal)) in expected.iter().enumerate() {
                assert_eq!(plan.handles[i], id(*value));
                assert_eq!(plan.signal(i), Ok(*signal));
            }
            assert!(plan.signal(expected.len()).is_err());
            assert!(plan.signal(usize::MAX).is_err());
        }
    }
    #[test]
    fn q57_only_a_final_release_can_acknowledge_stop() {
        for (first, second, success) in [
            ("released", "", true),
            ("repair-pending", "released", true),
            ("repair-pending", "repair-pending", false),
            ("repair-pending", "unconfirmed", false),
            ("busy", "", false),
        ] {
            let mut waits = Vec::new();
            let mut messages = [first, second].into_iter();
            let result = wait_for_release(|ms| {
                waits.push(ms);
                Ok(messages.next().unwrap().as_bytes().to_vec())
            });
            assert_eq!(result.is_ok(), success);
            assert_eq!(
                waits,
                if second.is_empty() {
                    vec![30_000]
                } else {
                    vec![30_000, 3_600_000]
                }
            );
        }
    }

    #[test]
    fn wait_budget_obeys_all_deadlines_without_a_polling_cap() {
        use std::time::Duration;
        let now = Instant::now();
        let at = |ms| Some(now + Duration::from_millis(ms));
        assert_eq!(wait_budget(now, None, u32::MAX, None, None), u32::MAX);
        assert_eq!(wait_budget(now, Some(999), u32::MAX, None, None), 999);
        assert_eq!(wait_budget(now, Some(499), 410, at(300), at(200)), 200);
        assert_eq!(wait_budget(now, Some(499), 410, at(300), None), 300);
        assert_eq!(wait_budget(now, Some(499), 410, None, None), 410);
        assert_eq!(wait_budget(now, Some(99), 410, at(300), at(200)), 99);
        assert_eq!(wait_budget(now, None, u32::MAX, at(0), None), 0);
        assert_eq!(
            wait_budget(now + Duration::from_secs(1), None, u32::MAX, None, at(500)),
            0
        );
        assert_eq!(
            wait_budget(
                now,
                None,
                u32::MAX,
                None,
                Some(now + Duration::from_nanos(1))
            ),
            1
        );
    }
    #[test]
    fn q44_login_to_tray_and_explicit_open_drain() {
        #[derive(Default)]
        struct Fake {
            seq: Vec<u64>,
            turn: u8,
            stopped: bool,
            ack: Option<(bool, u8)>,
        }
        impl Actor for Fake {
            fn awaiting_frame(&self) -> bool {
                !self.seq.is_empty() && self.turn == 0
            }
            fn started(&mut self, open: bool) {
                assert_eq!(self.ack.replace((open, self.turn)), None);
            }
            fn step(&mut self) -> Result<Vec<Activation>> {
                self.turn += 1;
                Ok(match self.turn {
                    1 => vec![Activation::Mini],
                    2 => vec![Activation::Stop, Activation::Full],
                    3 if self.stopped => vec![],
                    _ => panic!(),
                })
            }
            fn activate(&mut self, s: WakeSequence, _: Activation) -> Result<()> {
                assert!(!self.stopped);
                self.seq.push(s.0);
                Ok(())
            }
            fn shutdown(&mut self) -> Result<()> {
                self.stopped = true;
                Ok(())
            }
            fn drained(&self) -> bool {
                self.turn == 3 && self.stopped
            }
        }
        let mut f = Fake::default();
        drive(&mut f, true, &mut Stage::Entry).unwrap();
        assert_eq!(f.seq, [1, 2]);
        assert_eq!(f.ack, Some((true, 1)));
        let mut logon = Fake::default();
        let task = crate::auxiliary::entry::scheduled(
            &["--scheduled-logon"],
            true,
            r"C:\Windows",
            r"C:\Windows\System32",
            &Default::default(),
            &Default::default(),
        )
        .unwrap();
        let (_, open) = kind(crate::cli::parse(&[task.argument]).unwrap()).unwrap();
        drive(&mut logon, open, &mut Stage::Entry).unwrap();
        assert_eq!(logon.ack, Some((false, 0)));
        assert_eq!(logon.seq, [1]); // first explicit tray action, no initial panel
        for args in [&[][..], &["--stop"]] {
            assert!(execute(args).is_err())
        }
    }
    #[test]
    fn ownership_and_power_routes_are_pure() {
        assert!(matches!(
            kind(Entry::Candidate),
            Ok((ResidentKind::Candidate, true))
        ));
        assert!(matches!(
            kind(Entry::Open),
            Ok((ResidentKind::Installed, true))
        ));
        assert!(matches!(
            kind(Entry::Logon),
            Ok((ResidentKind::Installed, false))
        ));
        assert!(kind(Entry::Stop).is_err());
        assert!(matches!(power(4, || panic!()), Some(PowerEvent::Sleep)));
        assert!(matches!(
            power(10, || Some(false)),
            Some(PowerEvent::Unplug)
        ));
        assert!(matches!(power(10, || Some(true)), Some(PowerEvent::Plug)));
        assert!(matches!(power(7, || panic!()), Some(PowerEvent::Resume)));
        assert!(matches!(power(18, || panic!()), Some(PowerEvent::Resume)));
        assert!(power(10, || None).is_none() && power(0, || panic!()).is_none());
    }
}

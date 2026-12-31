//! Only installed behind HardwareAdapter's resident lease. No discovery at startup.
use crate::{
    commands::Route,
    driver::*,
    projection::{project, Battery, Facts},
    storage::{State, Store},
    HardwareAdapter, HardwareCore,
};
use openme_protocol::{Checked, Command, GpuSwitch, OperationLease, Snapshot};
use openrevo_core::{
    driver::wmi_ec as ec,
    hal::{BatteryHealthMode, MechrevoHALImpl},
    system::{hardware_probe::SystemInfoSnapshot, power_mode::FanTableData},
};
mod charge;
pub mod clocks;
mod cpu_temperature;
mod factory;
pub mod family;
pub(crate) mod fans;
mod mode;
mod panel;
mod takeover;
pub mod turbo;
pub use panel::{KeyboardChannel, KeyboardField, PanelChannel, WindowsPanel};
#[cfg(test)]
pub(crate) use takeover::project_legacy;
pub use takeover::LegacyObservation;
mod quick;
mod recovery;
mod sleep;
mod startup;
pub mod supply;
pub use charge::{charge_observation, missing_charge_reason, Thresholds};
pub use control::tuning::{Evidence, FixedGpuState};
pub use fans::{firmware_image, firmware_zero};
pub use mode::ModeEvidence;
pub use quick::Switches;
fn restore_enabled(saved: bool, opt_in: bool) -> bool {
    saved && opt_in
}
#[test]
fn startup_requires_filter_and_explicit_restore() {
    assert!(!restore_enabled(true, false));
    assert!(!restore_enabled(false, true));
    assert!(!restore_enabled(false, false));
    assert!(restore_enabled(true, true));
}
pub type LoginTask = Box<dyn Fn(Option<bool>) -> Option<bool>>;
pub type TuningReader =
    Box<dyn Fn(u64, bool, u64, bool) -> (openme_protocol::TuningBaseline, Option<Evidence>)>;
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct FactoryImage {
    pub mode: ModeEvidence,
    pub limits: [u8; 9],
    pub table: [u8; 96],
}
pub fn factory_shape(table: &[u8; 96]) -> bool {
    table.chunks_exact(48).all(|row| {
        let (temps, duty) = row.split_at(32);
        duty[0] == 0
            && duty[15] > 0
            && duty.iter().all(|&d| d <= 200)
            && duty.windows(2).all(|p| p[0] <= p[1])
            && temps.chunks_exact(16).all(|t| {
                t.iter().any(|v| (1..=110).contains(v))
                    && t.iter().all(|&v| v <= 110 || v == 255)
                    && t.windows(2).all(|p| p[0] <= p[1])
            })
    })
}

pub struct FactoryRefresh {
    /// Re-evaluated from the confirmed image on each takeover.
    pub firmware_fans: bool,
    pub image: Option<FactoryImage>,
    pub mode: ModeEvidence,
    pub power: Option<[u8; 9]>,
    pub fans: openme_protocol::FanTopology,
    pub modes: bool,
    pub limits: crate::projection::Limits,
    pub reader: TuningReader,
}
pub struct Platform {
    pub firmware_fans: bool,
    pub dual_fans: bool,
    pub turbo: turbo::Channel,
    pub independent_fans: bool,
    pub unrecognized:
        std::rc::Rc<std::cell::RefCell<Option<openme_protocol::diagnostics::UnrecognizedMode>>>,
    pub diagnostic:
        std::rc::Rc<std::cell::RefCell<Option<openme_protocol::diagnostics::FactoryReport>>>,
    pub table_digest: fn(&[u8; 96]) -> String,
    pub refresh_gpu_fans: Box<dyn Fn(&Store, openme_protocol::FanTopology)>,
    pub refresh_factory: Option<fn(&Platform, &Store) -> Checked<FactoryRefresh>>,
    pub observe_legacy: fn(&Platform) -> Checked<LegacyObservation>,
    pub capture: fn(&Platform, Option<ModeEvidence>) -> Option<FactoryImage>,
    pub remember_curve: fn(&Platform, &Store, FactoryImage),
    pub observe_brightness: Box<dyn Fn() -> Checked<i32>>,
    pub startup: Option<LoginTask>,
    pub switches: Box<dyn Switches>,
    pub initial_mode: Option<ModeEvidence>,
    pub trace: std::rc::Rc<std::cell::RefCell<openme_protocol::diagnostics::NativeReport>>,
    pub current_mode: fn() -> Option<ModeEvidence>,
    pub nvram_bytes: usize,
    pub charge_nvram: Option<usize>,
    pub device_key: String,
    pub native_identity: fn(&SystemInfoSnapshot) -> bool,
    pub hal: &'static MechrevoHALImpl,
    pub identity: SystemInfoSnapshot,
    pub control: [u8; 4],
    pub device_state: fn() -> Option<(u64, bool)>,
    pub clock_report: Box<dyn Fn(clocks::Trace)>,
    pub wake_clocks: fn(),
    pub open_clocks: fn(
        u64,
        std::rc::Rc<std::cell::RefCell<openme_protocol::diagnostics::NativeReport>>,
    ) -> Option<Box<dyn clocks::Device>>,
    pub native_modes: bool,
    pub single_zone: bool,
    pub no_ite: fn() -> bool,
    pub route: Option<Route>,
    pub selected: Option<Route>,
    pub unlock: Box<dyn Fn(&Store, GpuSwitch, bool) -> Save>,
    pub read_gpu: Box<dyn Fn(&Store, &Command) -> Option<crate::commands::GpuRead>>,
    pub current_route: fn() -> Option<Route>,
    /// A stricter route proof used only immediately before tuning writes.
    /// The normal route reader may intentionally use a cheaper legacy path.
    pub tuning_route: Box<dyn Fn() -> Option<Route>>,
    pub awake: fn() -> bool,
    pub graphics: fn() -> Option<Graphics>,
    pub tgp: Option<(u16, u16)>,
    pub overlay: Overlay,
    pub battery_percent: Option<fn() -> Option<u16>>,
    pub brightness: Box<dyn Fn(Option<u8>) -> Brightness>,
    pub rates: Box<dyn RateControl>,
    pub display_busy: Box<dyn Fn() -> bool>,
    pub ac_online: fn() -> Option<bool>,
    pub thermal: Option<Thermal>,
    pub read_tuning: TuningReader,
    /// The host owns the display-session colour engine. Keeping this callback
    /// here leaves the adapter free of Win32 colour APIs and keeps its unsafe
    /// boundary unchanged.
    pub icc: Box<dyn IccControl>,
    pub color: Box<dyn ColorControl>,
}
pub use crate::control::Thermal;
use crate::control::{self, Bank, Graphics, Overlay};
struct Physical {
    cpu_probe: cpu_temperature::Probe,
    pending_factory: Option<takeover::Pending>,
    software_curve: std::cell::Cell<Option<[u8; 96]>>,
    evidence: std::cell::Cell<Option<Evidence>>,
    variant: std::cell::Cell<Option<Option<openme_model::TurboSubmode>>>,
    clocks: std::cell::Cell<Option<clocks::Owner>>,
    clock_sample: std::cell::Cell<Option<(u64, [clocks::Domain; 2])>>,
    owned_gpu: std::cell::Cell<Option<control::tuning::OwnedGpu>>,
    restoring: Option<usize>,
    ap_exist_owned: std::cell::Cell<bool>,
    battery_performance: bool,
    gate: charge::GateState,
    platform: Platform,
    store: Store,
}
#[derive(Debug)]
pub enum AssemblyError {
    Configuration,
    Binding(&'static str),
}
impl From<&'static str> for AssemblyError {
    fn from(reason: &'static str) -> Self {
        Self::Binding(reason)
    }
}
fn load_settings(
    base: &mut Snapshot,
    store: &mut Store,
    startup: &Option<LoginTask>,
) -> Result<State, AssemblyError> {
    let (state, loaded) = store.load().map_err(|_| AssemblyError::Configuration)?;
    if let Some(x) = loaded {
        base.options = x.options;
        base.prefs.color = x.color;
        base.prefs.filter =
            !base.declarative && restore_enabled(x.filter, x.options.restore_filter);
        if base.prefs.filter {
            base.color_status = openme_model::ColorStatus {
                matrix: openme_model::ColorStage::Unconfirmed,
                gamma: openme_model::ColorStage::Unconfirmed,
            };
        }
        base.toggles[5] = x.toggles[5];
        let disabled = base.book.turbo.is_none();
        base.book = x.book;
        if disabled {
            base.book.project_turbo(None, None);
        }
        base.custom.choice = x.custom.choice;
        base.tiles = x.tiles;
        base.plugins.prefs = x.plugins;
        base.low = x.low_refresh;
        if x.mini_saved {
            base.mini.effective = x.mini;
            base.mini.source = openme_protocol::MiniSource::Saved;
        }
        // Saved targets are not evidence of current mode, charge or tuning.
    }
    // A historical preference never proves registration or triggers a repair.
    use openme_protocol::StartupAccess;
    base.options.startup = false;
    if let Some(task) = startup {
        base.startup_access = match task(None) {
            Some(enabled) => {
                base.options.startup = enabled;
                StartupAccess::Ready
            }
            None => StartupAccess::Unconfirmed,
        };
    }
    Ok(state)
}
fn save_login(startup: &Option<LoginTask>, requested: bool) -> Save {
    let Some(task) = startup else {
        return Save::Blocked;
    };
    if task(Some(requested)) == Some(requested) {
        Save::Saved
    } else {
        Save::Failed
    }
}
impl HardwareCore {
    pub fn assemble(
        lease: OperationLease,
        mut owner: HardwareAdapter,
        mut base: Snapshot,
        mut store: Store,
        platform: Platform,
        facts: Facts,
    ) -> Result<(Self, State), AssemblyError> {
        owner.owner.with_lease(|_| Ok(()))?;
        let state = load_settings(&mut base, &mut store, &platform.startup)?;
        let mut s = project(&base, facts)?;
        // A configured reference is not a live observation. Load the
        // matching local limits only after the first full read.
        s.book.project_turbo(None, None);
        let mut board = Physical {
            cpu_probe: Default::default(),
            pending_factory: None,
            software_curve: Default::default(),
            platform,
            store,
            gate: Default::default(),
            evidence: Default::default(),
            variant: Default::default(),
            clocks: Default::default(),
            clock_sample: Default::default(),
            owned_gpu: Default::default(),
            restoring: None,
            ap_exist_owned: Default::default(),
            battery_performance: s.options.battery_performance,
        };
        let was_unknown = s.mode_unknown();
        let (pending, matched, active) = owner.owner.with_lease(|_| {
            let (pending, standard_confirmed, observed_row) = board.initialize(&mut s);
            let mut matched = false;
            if s.mode == 3 && !s.mode_pending {
                (s.custom_targets, matched) =
                    board.live_targets(&s, observed_row.as_ref(), board.platform.initial_mode);
            }
            if board.platform.native_modes
                && !s.mode_unknown()
                && s.tuning_access().discrete
                && s.switching.status.confirmed()
            {
                let startup = board.platform.native_modes;
                board.inspect_clocks(&mut s, startup);
                if standard_confirmed && board.owns_clocks() && board.release_clocks(false).is_ok()
                {
                    s.startup_clock_warning = false;
                }
            }
            let active = observed_row.filter(|r| matched && board.startup_offsets_match(r));
            if !s.released() && !s.mode_unknown() {
                board.set_ap(true);
            }
            Ok((pending, matched, active))
        })?;
        if s.prefs.filter {
            let status = board.color(Some(*s.prefs.color.active()));
            if status.applied(true) {
                s.color_status = status;
            } else {
                s.prefs.filter = false;
                s.color_status = openme_model::ColorStatus {
                    matrix: openme_model::ColorStage::Unconfirmed,
                    gamma: openme_model::ColorStage::Off,
                };
            }
        }
        owner.while_owned(|| {
            board.store.start_dc_policy(&s);
            Ok(())
        })?;
        let live = Live {
            hal: board.platform.hal,
            battery: facts.battery,
            board: Box::new(board),
        };
        owner.bind(live, facts.limits)?;
        owner.remember_active(active);
        if let Some(record) = pending {
            owner.restore_startup_custom(&mut s, &record, matched, was_unknown)?;
        }
        Ok((Self::new(lease, s, owner)?, state))
    }
}
fn observed<const N: usize>(addr: [u16; N]) -> Option<[u8; N]> {
    ec::wmi_batch_read_ec_checked(&addr).ok()?.try_into().ok()
}
pub fn runtime(support: Option<u64>, state: Option<u64>) -> Option<Route> {
    if support? & 255 != 0x55 {
        return None;
    }
    match state? & 255 {
        0x55 => Some(Route::Integrated),
        0xaa => Some(Route::Hybrid),
        _ => None,
    }
}
pub fn flatten(f: &FanTableData) -> [u8; 96] {
    let mut out = [0; 96];
    for (chunk, src) in out.chunks_exact_mut(16).zip([
        f.cpu_upt,
        f.cpu_downt,
        f.cpu_duty,
        f.gpu_upt,
        f.gpu_downt,
        f.gpu_duty,
    ]) {
        chunk.copy_from_slice(&src);
    }
    out
}
fn fan_observation(board: &Physical) -> Option<(u8, bool, [u8; 96])> {
    let latch = board.read(ec::ADDR_FAN_TABLE_LATCH)?;
    let mut table = [0; 96];
    for (i, value) in table.iter_mut().enumerate() {
        *value = board.read(3840 + i as u16)?;
    }
    let shape = table[32] == 0 && table[80] == 0 && table[47] != 0 && table[95] != 0;
    Some((latch, shape, table))
}
pub fn rgb_supported(i: &SystemInfoSnapshot, control: [u8; 4]) -> bool {
    // The single-zone bit describes this controller, independent of the
    // performance and fan contracts. USB precedence is checked by the host.
    [
        &i.board_model,
        &i.system_product,
        &i.bios_version,
        &i.cpu_name,
    ]
    .into_iter()
    .all(|v| !v.trim().is_empty())
        && !matches!(control[0], 0 | 255)
        && !matches!(control[1], 4 | 5 | 255)
        && control[2] != 255
        && control[3] != 255
        && control[3] & 4 != 0
}
impl Physical {
    fn gpu_power_platform(&self) -> bool {
        let p = &self.platform;
        p.native_modes
            && p.charge_nvram.is_some_and(|n| n >= 80)
            && p.charge_nvram
                .is_some_and(|n| family::accepts_presets(&p.identity, p.control, n))
            && matches!(p.route, Some(Route::Hybrid | Route::Discrete))
    }
    fn same(&self) -> bool {
        let expected = self.platform.control;
        family::valid_control(expected)
            && observed([
                ec::ADDR_PROJECT_ID,
                ec::ADDR_PLATFORM_REAL_ID,
                ec::ADDR_SUPPORT_BYTE1,
                ec::ADDR_SUPPORT_BYTE2,
            ]) == Some(expected)
    }
    fn performance_power(&self) -> bool {
        self.same() && self.restore_supply(2)
    }
    fn power(&self) -> bool {
        self.same()
            && (self.platform.ac_online)() == Some(true)
            && observed([1996])
                .is_some_and(|[p]| supply::permits_mode(2, false, Some(true), Some(p)))
    }
    fn charge_authorized(&self) -> bool {
        let p = &self.platform;
        family::classify(&p.identity, p.control, p.charge_nvram, self.native_switch())
            == Battery::Confirmed
    }
    fn charge_bytes(&self) -> Option<Thresholds> {
        if !self.native_switch() {
            return None;
        }
        let [up, mode] = observed([ec::ADDR_BATTERY_LIMIT_UP, ec::ADDR_BATTERY_PROTECTION_MODE])?;
        let down = observed([ec::ADDR_BATTERY_LIMIT_DOWN]).map(|[n]| n);
        self.native_switch()
            .then_some(Thresholds { up, down, mode })
    }
}
#[test]
fn q69_bank_allowlist() {
    for k in [
        0x0735,
        0x07c3,
        0x087f,
        0x0770,
        0x0742,
        0x07b9,
        0x07d0,
        0x07a6,
        ec::ADDR_AC_RECOVERY,
        3936,
    ] {
        assert!(!bank_writable(k));
    }
    for k in [ec::ADDR_TRIGGER_BYTE, ec::ADDR_CUSTOM_MODE, 3840, 3935] {
        assert!(bank_writable(k));
    }
}
pub(crate) fn bank_writable(k: u16) -> bool {
    use ec::*;
    !matches!(k, 0x07c3 | 0x087f)
        && matches!(
            k,
            ADDR_AP_OEM_BYTE
                | ADDR_CUSTOM_MODE
                | ADDR_FAN_ISOLATED
                | ADDR_FAN_BOOST_CLAMP
                | ADDR_MODE_INDEX
                | ADDR_TRIGGER_BYTE
                | ADDR_TURBO_TRIGGER_1115
                | ADDR_FAN_RAMP_RATE
                | ADDR_DB_FLAG1
                | ADDR_DB_CTRL1
                | ADDR_DB_WATTS1
                | ADDR_TGP_OFFSET
                | ADDR_CUSTOM_PL1
                | ADDR_CUSTOM_PL2
                | ADDR_CUSTOM_PL4
                | ADDR_CUSTOM_TCC
                | ADDR_FAN_TABLE_LATCH
                | 3840
                ..=3935 | ADDR_BACKLIGHT_WHITE | ADDR_RGB_RED | ADDR_RGB_GREEN | ADDR_RGB_BLUE
        )
}
// Physical never escapes the actor. Its exclusive borrow lives strictly
// inside owner.with_lease and the domain's generation-checked request.
impl Bank for Physical {
    fn mark_factory_load(&self, table: &[u8; 96]) -> bool {
        self.mark_table(*table)
    }
    fn gpu_ac(&self) -> bool {
        self.restoring.is_none() && self.power()
    }
    fn firmware_fans(&self) -> bool {
        self.firmware_fans()
    }
    fn authorized(&self) -> bool {
        self.platform.native_modes
            && self.native_switch()
            && self.restore_supply(self.restoring.unwrap_or(3))
    }
    fn gpu_device(&self, id: u64, restoring: bool) -> bool {
        self.gpu_power_platform()
            && (self.platform.device_state)()
                .is_some_and(|(key, awake)| key == id && (awake || restoring))
    }
    fn owned_gpu(&self) -> Option<control::tuning::OwnedGpu> {
        self.owned_gpu.get()
    }
    fn track_gpu(&self, owner: Option<control::tuning::OwnedGpu>) {
        self.owned_gpu.set(owner);
    }
    fn emergency_authorized(&self) -> bool {
        self.platform.native_modes && self.native_switch()
    }
    fn read(&self, k: u16) -> Option<u8> {
        observed([k]).map(|v| v[0])
    }
    fn exchange(&self, k: u16, old: u8, new: u8) -> bool {
        if !bank_writable(k) {
            return false;
        }
        let mut matched = false;
        ec::wmi_modify_ec_checked(k, |v| {
            matched = control::observed(k, old, v);
            if matched {
                new
            } else {
                v
            }
        }) == Some(new)
            && matched
    }
    fn toggle_indicator(&self, field: control::tuning::Indicator, old: u8) -> bool {
        supply::toggle_indicator(self, field, old)
    }
}
struct Keyboard<'a>(&'a Physical);
impl Bank for Keyboard<'_> {
    fn authorized(&self) -> bool {
        let p = &self.0.platform;
        p.single_zone && rgb_supported(&p.identity, p.control) && self.0.same()
    }
    fn read(&self, k: u16) -> Option<u8> {
        self.0.read(k)
    }
    fn exchange(&self, k: u16, old: u8, new: u8) -> bool {
        if !bank_writable(k) || !control::rgb::KEYS.contains(&k) || k == ec::ADDR_RGB_CONTROL {
            return false;
        }
        let mut matched = false;
        ec::wmi_modify_ec_checked(k, |v| {
            matched = control::rgb::equal(k, old, v);
            if matched {
                new
            } else {
                v
            }
        }) == Some(new)
            && matched
    }
}
impl Board for Physical {
    fn diagnose_cpu_temperature(&mut self, s: &Snapshot, fields: openme_protocol::Demand) {
        let p = &self.platform;
        self.cpu_probe.sample(
            s,
            fields,
            p.refresh_factory.is_some(),
            &p.trace,
            std::time::Instant::now,
            |addr| observed([addr]).map(|[raw]| raw),
        );
    }
    fn return_key(&mut self) {
        self.set_ap(false);
    }

    fn turbo_busy(&self) -> bool {
        self.platform.turbo.busy()
    }
    fn turbo(
        &mut self,
        s: &mut Snapshot,
        target: Option<openme_model::TurboSubmode>,
        manual: bool,
    ) -> Option<&'static str> {
        self.settle_turbo(s, target, manual)
    }
    fn refresh_turbo(&mut self, s: &mut Snapshot) {
        if !s.released() && !self.platform.turbo.selection_blocked() {
            self.platform.turbo.resume();
            self.probe_turbo();
            self.read_turbo(s);
        } else {
            s.turbo_submode = Default::default();
        }
    }
    fn control_ready(&self, active: bool) -> Checked<bool> {
        self.check_control(active)
    }
    fn relinquish(&mut self) {
        self.store.dc_released = true;
        self.drop_control();
    }
    fn commit_control(&mut self, s: &Snapshot) -> Option<crate::projection::Limits> {
        self.store.dc_released = false;
        let limits = self.commit_factory(s);
        if !s.mode_unknown() {
            self.set_ap(true);
        }
        limits
    }
    fn observe_control(&mut self, s: &mut Snapshot) -> Checked<()> {
        self.reread_control(s)
    }
    fn native_plugins(
        &mut self,
        op: openme_protocol::wire::NativePluginOp,
    ) -> openme_protocol::wire::NativePluginState {
        self.store.native_plugins(op)
    }
    fn storage(
        &mut self,
        op: openme_protocol::wire::StorageOp,
    ) -> openme_protocol::wire::StorageState {
        self.store.manage(op)
    }

    fn sleep_office(
        &mut self,
        s: &Snapshot,
        row: Option<&crate::storage::CustomRestore>,
    ) -> Checked<()> {
        self.temporary_office(s, row)
    }
    fn wake_check(
        &mut self,
        s: &Snapshot,
        row: Option<&crate::storage::CustomRestore>,
    ) -> Checked<crate::driver::WakeCheck> {
        self.check_wake(s, row)
    }
    fn wake_curve_reset(&self) -> bool {
        self.firmware_fans()
            && self
                .evidence
                .get()
                .is_some_and(|e| e.mode.startup(true) == Some(3) && e.fans == Some([0; 96]))
    }
    fn wake_clocks(&mut self, pair: [i32; 2]) -> Checked<()> {
        let evidence = self.evidence.take().ok_or("missing wake evidence")?;
        let id = evidence.device.ok_or("missing GPU")?;
        if !self.authorized()
            || !self.gpu_device(id, false)
            || evidence.mode.startup(true) != Some(3)
            || (self.platform.current_mode)().map(ModeEvidence::masks)
                != Some(evidence.mode.masks())
        {
            return Err("wake device changed");
        }
        let plan = self.prepare_clocks(id, pair).ok_or("wake clocks changed")?;
        if self.commit_clocks(plan) != openme_protocol::ClockResult::Confirmed {
            return Err("wake clocks unconfirmed");
        }
        Ok(())
    }
    fn owns_clocks(&self) -> bool {
        self.clocks.get().is_some()
    }
    fn restore_clocks(&mut self, allow_wake: bool) -> Checked<()> {
        self.release_clocks(allow_wake)
    }
    fn tuning_rejected(
        &mut self,
        reason: &'static str,
        cooling: Option<bool>,
        restored: Option<bool>,
    ) {
        use openme_protocol::diagnostics::{ApplyResult, TuningRejection};
        let mut trace = self.platform.trace.borrow_mut();
        let t = &mut trace.tuning;
        let category = TuningRejection::classify(reason);
        t.last_apply = if category == TuningRejection::Clocks {
            ApplyResult::ClockBlocked
        } else {
            ApplyResult::Rejected
        };
        t.last_rejection = Some(category);
        t.failed_stage = None;
        t.refusal_cooling = cooling;
        t.prior_clocks_restored = restored;
    }
    fn discard_tuning(&mut self) {
        self.clock_sample.set(None);
        self.evidence.set(None);
    }
    fn unplug_protect(&mut self) -> Checked<bool> {
        self.restoring = Some(1);
        let result = crate::boundary(std::panic::AssertUnwindSafe(|| {
            self.control(1, false).map(|_| true)
        }));
        self.restoring = None;
        result
    }
    fn color(&mut self, values: Option<[i32; 7]>) -> openme_model::ColorStatus {
        self.platform.color.apply(values)
    }
    fn icc_ready(&self, op: &Command) -> bool {
        self.platform.icc.ready(op)
    }
    fn icc(&mut self, op: &Command) -> IccResult {
        self.platform.icc.execute(op)
    }
    fn invalidate_color(&mut self) {
        self.platform.icc.invalidate();
        self.platform.color.invalidate();
    }
    fn white(&mut self, expected: u8, target: u8) -> Checked<()> {
        control::rgb::white(&factory::White(self), expected, target)
    }
    fn quick(&mut self, i: usize, old: bool) -> Checked<()> {
        if i != 6 || !old || !self.firmware_fans() {
            return self.change_switch(i, old);
        }
        // A forced fan must not be released onto a partial or changed RAM
        // image. Toggling boost never replays a saved curve or power profile.
        let snapshot = || {
            let m = (self.platform.current_mode)()?;
            let (_, _, bytes) = fan_observation(self)?;
            if (self.platform.current_mode)()? != m {
                return None;
            }
            fans::boost_snapshot(m, bytes)
        };
        let Some((true, mode, table)) = snapshot() else {
            return Err("强冷或风扇表未确认，已停止操作");
        };
        if self.change_switch(i, old).is_err()
            || snapshot() != Some((false, mode, table))
            || self.read_switch(6) != Some(false)
        {
            return Err(if control::tuning::cooling(self) {
                "风扇状态变化，已恢复强冷"
            } else {
                "强冷未确认，请立即检查散热"
            });
        }
        Ok(())
    }
    fn boost(&self) -> Option<bool> {
        self.read_switch(6)
    }
    fn sleep_policy(
        &mut self,
        op: &openme_protocol::PowerCommand,
        base: &openme_protocol::PowerSnapshot,
    ) -> SleepResult {
        sleep::apply(&*self.platform.switches, op, base)
    }
    fn plans(
        &mut self,
        op: &openme_protocol::PowerCommand,
        link: bool,
    ) -> Checked<openme_protocol::PowerSnapshot> {
        if matches!(op, openme_protocol::PowerCommand::ReadPower) {
            // Keep native readback available even if Windows has no stable scheme.
            let mut power = quick::read_power(&*self.platform.switches, link);
            supply::refresh(self, &mut power);
            return Ok(power);
        }
        quick::plans(&*self.platform.switches, op, link)
    }
    fn set_supply(&mut self, key: openme_protocol::PolicyKey, enabled: bool) -> Option<bool> {
        supply::set(self, key, enabled)
    }
    fn rates(&mut self) -> &mut dyn RateControl {
        self.platform.rates.as_mut()
    }
    fn display_busy(&self) -> bool {
        self.platform.turbo.busy() || (self.platform.display_busy)()
    }
    fn stored_tuning(&self) -> Option<openme_core_domain::Settings> {
        self.store.committed()
    }
    fn read_tuning(
        &self,
        id: u64,
        discrete_allowed: bool,
        epoch: u64,
        force: bool,
    ) -> openme_protocol::TuningBaseline {
        self.evidence.set(None);
        let variant = self.tuning_variant();
        self.variant.set(None);
        let (mut baseline, evidence) = (self.platform.read_tuning)(
            id,
            discrete_allowed && self.gpu_power_platform(),
            epoch,
            force,
        );
        if let Ok(obs) = &mut baseline.sample {
            let bound = variant.filter(|v| self.tuning_variant() == Some(*v));
            self.variant.set(bound);
            obs.standard = bound.is_some()
                && self.platform.native_modes
                && !self.platform.turbo.restricted()
                && evidence.is_some_and(|e| e.mode.custom_slot() && e.mode.startup(true).is_some())
                && self.native_switch();
            let gpu_state =
                evidence
                    .and_then(|e| e.gpu)
                    .zip(obs.editor_gpu())
                    .and_then(|(raw, g)| {
                        FixedGpuState::ranged(raw, [g.floor, g.base_max, g.boost_max])
                    });
            obs.gpu_power_ready &= obs.standard
                && self.gpu_power_platform()
                && self.power()
                && gpu_state.is_some()
                && evidence
                    .and_then(|e| e.device)
                    .is_some_and(|id| self.gpu_device(id, false));
            obs.bind_gpu_owner(self.owned_gpu.get().is_some());
            if self.firmware_fans() {
                // ProfileOnly denotes available recovery data, never a claim
                // that this live image matches a manufacturer's table.
                obs.tables = openme_model::baseline::Tables::ProfileOnly;
                obs.table_ready = obs.standard
                    && evidence
                        .is_some_and(|e| e.fans.as_ref().is_some_and(|f| fans::ready(e.mode, f)));
            } else {
                obs.table_ready = false;
            }
            let local_source = if self.local_fan_bank()
                && !self.firmware_fans()
                && obs.standard
                && self.store.fan_write_allowed()
            {
                let p = &self.platform;
                evidence.map_or(Default::default(), |e| {
                    factory::project_local(
                        obs,
                        e,
                        |t| {
                            self.software_curve.get() == Some(*t)
                                || self.store.software_table(
                                    &p.device_key,
                                    p.control,
                                    &(p.table_digest)(t),
                                )
                        },
                        |limits| {
                            self.store
                                .pin_native_table(&p.device_key, p.control, limits, 2)
                                .map(|(_, table)| table)
                        },
                    )
                })
            } else {
                Default::default()
            };
            obs.table_ready &= self.platform.independent_fans && self.platform.dual_fans;
            if !obs.table_ready && obs.isolated == Some(false) && !self.firmware_fans() {
                // The CPU-only command must not inherit an unusable curve from a saved preset.
                obs.tables = openme_model::baseline::Tables::MissingFactory;
            }
            let sample = if obs.gpu_power_ready {
                evidence
                    .and_then(|e| e.device)
                    .and_then(|id| self.read_clocks(id).map(|image| (id, image)))
            } else {
                None
            };
            self.clock_sample.set(sample);
            baseline.clock_khz = sample.and_then(|(_, image)| clocks::khz(image));
            baseline.clock_managed =
                sample.is_some_and(|(id, image)| self.manages_clocks(id, image));
            use openme_model::baseline::{GpuSample, LimitsSample, Supply};
            use openme_protocol::diagnostics::{Eligibility as E, RecoverySource as R};
            let mut trace = self.platform.trace.borrow_mut();
            trace.tuning.recovery_source = if self.firmware_fans() {
                R::FirmwareZero
            } else {
                local_source
            };
            let cpu = if !obs.standard {
                E::Identity
            } else if obs.reference().is_none() {
                E::FactoryLimits
            } else if obs.custom == LimitsSample::Invalid {
                E::CustomLimits
            } else if obs.supply != Supply::AcWithAdapterBit
                && !(self.battery_performance && obs.supply == Supply::Battery)
            {
                E::Supply
            } else if obs.isolated.is_none() {
                E::Conflict
            } else if obs.isolated == Some(true) && !obs.table_ready {
                E::RecoveryUnavailable
            } else if !obs.classic_turbo && obs.custom == LimitsSample::Uninitialized {
                E::NeedsTurbo
            } else if !obs.keep_safe && !obs.temperature_writable() {
                E::ActiveThermal
            } else {
                E::Eligible
            };
            trace.capabilities.cpu_power = cpu;
            trace.capabilities.cpu_thermal = if !obs.temperature_writable() {
                E::Encoding
            } else {
                cpu
            };
            trace.capabilities.fan_curve = if !self.platform.dual_fans {
                E::FanTopology
            } else if !self.platform.independent_fans {
                E::LinkedFans
            } else if obs.forced == Some(true) {
                E::ForcedCooling
            } else if cpu != E::Eligible {
                cpu
            } else if !self.platform.charge_nvram.is_some_and(|n| n >= 80) {
                E::FirmwareSize
            } else if trace.tuning.shape_valid.is_none() {
                E::Missing
            } else if !self.firmware_fans() && !obs.fan_shape_valid {
                E::InvalidCurve
            } else if !obs.table_ready {
                E::RecoveryUnavailable
            } else {
                E::Eligible
            };
            trace.capabilities.gpu_power = if !self.platform.charge_nvram.is_some_and(|n| n >= 80) {
                E::FirmwareSize
            } else if !matches!(self.platform.route, Some(Route::Hybrid | Route::Discrete)) {
                E::Route
            } else if obs.supply != Supply::AcWithAdapterBit {
                E::Supply
            } else if matches!(trace.tuning.passes,[Some(a),Some(b)] if a.gpu_ec!=b.gpu_ec) {
                E::Unstable
            } else if trace.tuning.gpu_ec.is_none() {
                E::Missing
            } else if obs.gpu_power_ready {
                cpu
            } else {
                match obs.gpu {
                    GpuSample::Sleeping => E::Sleeping,
                    GpuSample::Cached(_) => E::Cached,
                    GpuSample::Unavailable => E::Nvml,
                    _ if gpu_state.is_none() => E::EcImage,
                    _ => E::Identity,
                }
            };
            self.evidence.set(evidence);
        }
        baseline
    }
    fn rgb(&mut self, target: Image, expected: Option<Image>, level_only: bool) -> Checked<Image> {
        let keyboard = Keyboard(self);
        if !keyboard.authorized()
            || !(self.platform.native_identity)(&self.platform.identity)
            || !(self.platform.no_ite)()
        {
            return Err("键盘身份未确认");
        }
        target.write(&keyboard, expected, level_only)
    }
    fn brightness(&mut self, write: Option<u8>) -> Brightness {
        (self.platform.brightness)(write)
    }
    fn controlled_route(&mut self) -> Option<Route> {
        let p = &self.platform;
        recovery::confirmed_route(
            p.route,
            p.native_modes
                && p.charge_nvram
                    .is_some_and(|n| family::accepts_presets(&p.identity, p.control, n))
                && self.native_switch(),
            p.awake,
            &p.tuning_route,
        )
    }
    fn control(&mut self, index: usize, link: bool) -> Checked<Option<&'static str>> {
        if (self.platform.turbo.selection_blocked() && index >= 2)
            || (self.platform.turbo.restricted() && self.restoring.is_some() && index >= 2)
        {
            return Err("狂暴子模式或原厂表待确认，请重新读取并接管");
        }
        if index >= 3 {
            return Err("请通过调校事务应用自定义档");
        }
        self.factory_control(index, link)
    }

    fn apply_cpu_fans(
        &mut self,
        cpu: crate::driver::Cpu,
        fans: Option<&[u8; 96]>,
        dual: bool,
        thermal: openme_protocol::CpuThermal,
        gpu: openme_protocol::GpuPower,
        offsets: Option<[i32; 2]>,
    ) -> Result<openme_protocol::ClockResult, TuningFailure> {
        let result = (|| {
            if self.platform.turbo.restricted()
                || (fans.is_some() && !self.platform.independent_fans)
            {
                return Err(TuningFailure::Rejected("当前风扇通道未确认独立控制"));
            }
            let mut base = self
                .evidence
                .take()
                .ok_or(TuningFailure::Rejected("请重新读取调校状态"))?;
            if !base.mode.custom_slot() || !self.platform.native_modes {
                return Err(TuningFailure::Rejected("固件未提供自定义槽"));
            }
            let bound = self
                .variant
                .take()
                .ok_or(TuningFailure::Rejected("狂暴子模式已变化，请重新读取"))?;
            if self.tuning_variant() != Some(bound) {
                return Err(TuningFailure::Rejected("狂暴子模式已变化，请重新读取"));
            }
            let isolated = base.mode.0[7] & 128 != 0;
            let needs_table = fans.is_some() || isolated;
            let firmware = self.firmware_fans();
            // Optional for CPU-only entry. A failed pin cannot authorize a
            // later curve, but does not block independent CPU power changes.
            let firmware_pin = fans::pin_on_entry(firmware, needs_table, &base)
                .then(|| self.pin_firmware(&mut base))
                .flatten();
            let local = if !needs_table || firmware {
                None
            } else if isolated {
                self.recovery_image(base.mode)
                    .filter(|i| i.limits == base.factory_limits() && Some(i.table) == base.fans)
                    .and_then(|i| {
                        base.mode = i.mode;
                        self.store.pin_existing_entry(
                            &self.platform.device_key,
                            self.platform.control,
                            i.limits,
                            true,
                        )
                    })
            } else {
                self.live_recovery(&mut base)
            };
            self.platform.trace.borrow_mut().tuning.recovery_pinned =
                local.is_some() || firmware_pin.is_some();
            if needs_table && local.is_none() && firmware_pin.is_none() {
                return Err(control::tuning::recovery_refusal(
                    self,
                    isolated,
                    "未确认本机风扇恢复依据",
                ));
            }
            if !self.authorized() || !self.native_switch() {
                return Err(TuningFailure::Rejected("设备或供电已变化，请重新读取"));
            }
            let retained = self.owned_gpu.get();
            if gpu != openme_protocol::GpuPower::Keep || retained.is_some() {
                if self.platform.route.is_none() {
                    return Err(TuningFailure::Rejected("显卡运行模式未确认"));
                }
                if base
                    .device
                    .is_some_and(|id| (self.platform.device_state)().map(|v| v.0) != Some(id))
                {
                    return Err(TuningFailure::Rejected("GPU 功耗能力或设备状态已变化"));
                }
                if self.controlled_route() != self.platform.route {
                    return Err(TuningFailure::Rejected("显卡运行模式未确认"));
                }
            }
            let envelope = gpu.envelope().or_else(|| retained.map(|o| o.range()));
            if let Some([floor, maximum, allowance]) = envelope {
                if !self.power()
                    || !base.device.is_some_and(|id| self.gpu_device(id, false))
                    || (self.platform.graphics)()
                        != Some(Graphics {
                            floor: floor.into(),
                            base: maximum.into(),
                            db: allowance.into(),
                        })
                    || !self.native_switch()
                    || !self.power()
                {
                    return Err(TuningFailure::Rejected("GPU 功耗能力或设备状态已变化"));
                }
            }
            let factory = local.as_ref().map(|v| v.1);
            if fans.is_some() && (!dual || !self.local_fan_bank()) {
                return Err(TuningFailure::Rejected("风扇通道未核验"));
            }
            if self.owns_clocks() {
                return Err(TuningFailure::ClockBlocked("频偏恢复未确认"));
            }
            let plan = if let Some(pair) = offsets {
                if gpu == openme_protocol::GpuPower::Keep || (pair != [0, 0] && !gpu.is_super()) {
                    return Err(TuningFailure::Rejected("频偏需要超级性能"));
                }
                Some(
                    base.device
                        .and_then(|id| self.prepare_clocks(id, pair))
                        .ok_or(TuningFailure::ClockBlocked("频偏能力或双路读数未确认"))?,
                )
            } else if gpu == openme_protocol::GpuPower::Keep
                || matches!(gpu, openme_protocol::GpuPower::Ranged { .. })
            {
                None
            } else {
                return Err(TuningFailure::Rejected("频偏目标缺失"));
            };
            if let Some(t) = fans {
                if !fans::custom(t) {
                    return Err(TuningFailure::Rejected("自定义风扇表格式未确认"));
                }
                if !self.mark_table(*t) {
                    return Err(TuningFailure::Rejected(
                        "风扇表来源记录保存失败，未应用曲线",
                    ));
                }
            } else if base.mode.0[7] & 128 != 0 {
                if let Some(t) = factory {
                    if !self.mark_table(t) {
                        return Err(control::tuning::recovery_refusal(
                            self,
                            true,
                            "风扇来源记录失败",
                        ));
                    }
                }
            }
            {
                if self.tuning_variant() != Some(bound) {
                    return Err(TuningFailure::Rejected("狂暴子模式已变化，请重新读取"));
                }
                let bank = factory::NativeBank::custom(
                    self,
                    needs_table && !firmware || fans.is_some(),
                    gpu != openme_protocol::GpuPower::Keep || self.owned_gpu.get().is_some(),
                );
                control::tuning::apply(
                    &bank,
                    base,
                    cpu,
                    fans,
                    factory.as_ref(),
                    thermal,
                    self.platform.thermal,
                    gpu,
                )?;
            }
            if isolated && fans.is_none() && local.is_some() {
                drop(local);
                self.finish_entry(base.factory_limits());
            }
            Ok(plan.map_or(openme_protocol::ClockResult::Idle, |p| {
                self.commit_clocks(p)
            }))
        })();
        use openme_protocol::diagnostics::ApplyResult as A;
        let mut trace = self.platform.trace.borrow_mut();
        let (status, stage) = match &result {
            Err(TuningFailure::ClockBlocked(_)) => (A::ClockBlocked, None),
            Err(TuningFailure::Rejected(_) | TuningFailure::Protected { .. }) => {
                (A::Rejected, None)
            }
            Err(TuningFailure::Unknown {
                cooling_confirmed,
                stage,
            }) => (
                if *cooling_confirmed {
                    A::CoolingConfirmed
                } else {
                    A::CoolingUnconfirmed
                },
                Some(*stage),
            ),
            Ok(c) if c.incomplete() => (A::ClockIncomplete, None),
            Ok(_) => (A::Confirmed, None),
        };
        trace.tuning.last_apply = status;
        trace.tuning.refusal_cooling = None;
        trace.tuning.prior_clocks_restored = None;
        trace.tuning.last_rejection = match &result {
            Err(TuningFailure::Rejected(reason)) => Some(
                openme_protocol::diagnostics::TuningRejection::classify(reason),
            ),
            _ => None,
        };
        trace.tuning.failed_stage = stage;
        result
    }
    fn selected(&self) -> Option<Route> {
        self.platform.selected
    }
    fn unlock(&mut self, current: GpuSwitch, enable: bool) -> Save {
        if !self.same() || self.display_busy() {
            return Save::Blocked;
        }
        (self.platform.unlock)(&self.store, current, enable)
    }
    fn observation(&mut self, cmd: &Command) -> Option<crate::commands::GpuRead> {
        let read = (self.platform.read_gpu)(&self.store, cmd);
        (self.platform.selected, self.platform.route) = match read {
            Some(crate::commands::GpuRead::Routes(selected, running, caps)) => (
                (caps.status != openme_protocol::GpuStatus::RunningOnly).then_some(selected),
                Some(running),
            ),
            _ => (None, None),
        };
        read
    }
    fn supply(&self) -> (Option<u16>, Option<bool>) {
        (
            self.platform.battery_percent.and_then(|read| read()),
            (self.platform.ac_online)(),
        )
    }
    fn ready(&self) -> bool {
        self.same()
    }
    fn charge_deadline(&self) -> Option<std::time::Instant> {
        self.gate.watch.map(|w| w.deadline())
    }
    fn cancel_charge_effect(&mut self) {
        self.finish_effect();
    }
    fn charge_state(&self) -> Option<openme_protocol::ChargeState> {
        Some(self.gate.state)
    }
    fn poll_charge_effect(
        &mut self,
        now: std::time::Instant,
    ) -> Option<openme_protocol::ChargeObservation> {
        self.check_effect(now)
    }
    fn sync_charge(&mut self) -> (Battery, Option<u8>) {
        let result = self.limit_transaction(None);
        if result.unconfigured() && self.gate.state.phase == openme_protocol::ChargePhase::Unknown {
            self.gate.state.phase = openme_protocol::ChargePhase::NoLimit;
        }
        (result.capability, result.percent)
    }
    fn set_charge(&mut self, mode: BatteryHealthMode) -> ChargeResult {
        let target = match mode {
            BatteryHealthMode::Station => 60,
            BatteryHealthMode::Balance => 80,
            BatteryHealthMode::LongLife => 100,
        };
        self.limit_transaction(Some(target)).result
    }
    fn running(&mut self) -> Option<Route> {
        if !self.same() {
            return None;
        }
        (self.platform.current_route)()
    }
    fn dc_notice(&self) -> Option<&'static str> {
        self.store.dc_notice
    }
    fn save(&mut self, c: &Command, s: &Snapshot) -> Save {
        if matches!(c, Command::Preference(openme_protocol::Preference::Startup)) {
            return save_login(&self.platform.startup, s.options.startup);
        }
        if let Command::Battery(n) = c {
            if s.percent != Some(*n) {
                return Save::Blocked;
            }
            let saved = self.commit_charge(*n);
            if let Some(sample) = self
                .platform
                .trace
                .borrow_mut()
                .battery
                .write
                .as_mut()
                .filter(|v| v.explicit && v.target == Some(*n))
            {
                sample.preference_saved = Some(saved == Save::Saved);
            }
            return saved;
        }
        if matches!(c, Command::TurboSubmode { .. }) {
            if s.mode != 2 || s.turbo_submode.active.is_none() || !self.native_switch() {
                return Save::Blocked;
            }
            let saved =
                self.store
                    .save_factory(&self.platform.device_key, self.platform.control, 2);
            return if saved == Save::Saved {
                self.store.persist(&Command::Mode(2), s)
            } else {
                saved
            };
        }
        if let Command::Mode(n @ 0..=2) = c {
            if *n != s.mode {
                return Save::Blocked;
            }
            if self.native_switch() {
                if let Some(image) = (self.platform.capture)(&self.platform, None)
                    .filter(|i| i.mode.table_index() == Some(*n))
                {
                    self.record_factory(image);
                } else {
                    // Keep a prior observation, but never present it as the latest read.
                    self.platform.trace.borrow_mut().preset_capture_failed[*n] = true;
                    if let Some(report) = self.platform.diagnostic.borrow_mut().as_mut() {
                        report.mark_cached();
                    }
                }
            }
            let result =
                self.store
                    .save_factory(&self.platform.device_key, self.platform.control, *n);
            if result != Save::Saved {
                return result;
            }
        }
        if matches!(c, Command::ApplyCpuFans { .. }) {
            let record = crate::storage::CustomRestore::confirmed(c, s, self.owned_gpu.get());
            return self.store.save_mode(
                &self.platform.device_key,
                self.platform.control,
                3,
                record,
            );
        }
        let result = self.store.persist(c, s);
        if result == Save::Saved
            && matches!(
                c,
                Command::Preference(openme_protocol::Preference::BatteryPerformance)
            )
        {
            self.battery_performance = s.options.battery_performance;
        }
        result
    }
}

#[test]
fn live_decoders_refuse_inferred_values() {
    assert_eq!(runtime(None, Some(85)), None);
    assert_eq!(runtime(Some(85), Some(170)), Some(Route::Hybrid));
    assert_eq!(runtime(Some(85), Some(0)), None);
}

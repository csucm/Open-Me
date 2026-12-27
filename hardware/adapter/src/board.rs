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
use std::hash::{Hash, Hasher};
mod charge;
pub mod clocks;
mod factory;
pub mod family;
pub(crate) mod fans;
mod mode;
mod panel;
mod takeover;
pub use panel::{KeyboardChannel, KeyboardField, PanelChannel, WindowsPanel};
mod quick;
mod recovery;
mod sleep;
mod startup;
mod supply;
pub use charge::charge_observation;
pub use control::tuning::{Evidence, FixedGpuState};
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
pub struct Platform {
    pub observe_mode: fn(&SystemInfoSnapshot, [u8; 4], bool) -> Checked<(usize, bool)>,
    pub observe_brightness: Box<dyn Fn() -> Checked<i32>>,
    pub startup: Option<LoginTask>,
    pub switches: Box<dyn Switches>,
    pub initial_mode: Option<ModeEvidence>,
    pub current_mode: fn() -> Option<ModeEvidence>,
    pub nvram_bytes: usize,
    pub charge_nvram: Option<usize>,
    pub device_key: String,
    pub native_identity: fn(&SystemInfoSnapshot) -> bool,
    pub hal: &'static MechrevoHALImpl,
    pub identity: SystemInfoSnapshot,
    pub control: [u8; 4],
    pub family_presets: bool,
    pub device_state: fn() -> Option<(u64, bool)>,
    pub clock_report: Box<dyn Fn(clocks::Trace)>,
    pub wake_clocks: fn(),
    pub open_clocks: fn(u64) -> Option<Box<dyn clocks::Device>>,
    pub startup_4070: fn() -> bool,
    pub factory_modes: Option<[FanTableData; 3]>,
    pub factory_probe: Option<[u8; 3]>,
    pub standard_modes: bool,
    pub standard_tuning: bool,
    pub single_zone: bool,
    pub no_ite: fn() -> bool,
    pub route: Option<Route>,
    pub selected: Option<Route>,
    pub unlock: Box<dyn Fn(&Store, GpuSwitch, bool) -> Save>,
    pub read_gpu: Box<dyn Fn(&Store, &Command) -> Option<(Route, Route, GpuSwitch)>>,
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
    pub read_tuning:
        Box<dyn Fn(u64, bool, u64, bool) -> (openme_protocol::TuningBaseline, Option<Evidence>)>,
    /// The host owns the display-session colour engine. Keeping this callback
    /// here leaves the adapter free of Win32 colour APIs and keeps its unsafe
    /// boundary unchanged.
    pub icc: Box<dyn IccControl>,
    pub color: Box<dyn ColorControl>,
}
pub use crate::control::Thermal;
use crate::control::{self, Bank, Graphics, Overlay, Plan, Tune};
struct Physical {
    native_modes: bool,
    native_tuning: bool,
    evidence: std::cell::Cell<Option<Evidence>>,
    clocks: std::cell::Cell<Option<clocks::Owner>>,
    clock_sample: std::cell::Cell<Option<(u64, [clocks::Domain; 2])>>,
    owned_gpu: std::cell::Cell<Option<control::tuning::OwnedGpu>>,
    restoring: Option<usize>,
    reset: Option<mode::ResetPermit>,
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
            native_modes: platform.standard_modes,
            native_tuning: platform.standard_tuning,
            platform,
            store,
            gate: Default::default(),
            evidence: Default::default(),
            clocks: Default::default(),
            clock_sample: Default::default(),
            owned_gpu: Default::default(),
            restoring: None,
            reset: None,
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
            if board.native_modes && !s.mode_unknown() && s.tuning_access().discrete && s.switching.status.confirmed() {
                board.inspect_clocks(&mut s, true);
                if standard_confirmed && board.owns_clocks() && board.release_clocks(false).is_ok()
                {
                    s.startup_clock_warning = false;
                }
            }
            let active = observed_row.filter(|r| matched && board.startup_offsets_match(r));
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
pub fn gm6(i: &SystemInfoSnapshot, control: [u8; 4]) -> bool {
    control[..2] == [16, 0]
        && i.board_model.eq_ignore_ascii_case("GM6IQ0C")
        && i.system_product
            .eq_ignore_ascii_case("JiguangX Series GM6IQ0C")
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
fn fan_digest(table: &[u8; 96]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    table.hash(&mut h);
    h.finish()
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
        // Power eligibility is independent of the compatible fan tables.
        p.standard_modes
            && p.nvram_bytes >= 80
            && gm6(&p.identity, p.control)
            && p.identity.bios_version.eq_ignore_ascii_case("N.1.04MRO11")
            && matches!(p.control, [16, 0, 0xa1, 0x94 | 0xb4])
            && p.identity
                .cpu_name
                .split_whitespace()
                .any(|s| s.eq_ignore_ascii_case("i7-14650HX"))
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
            && observed([1996]).is_some_and(|[p]| p != 0xff && ((p & 0x3e) == 0 || p & 1 != 0))
    }
    fn charge_authorized(&self) -> bool {
        let p = &self.platform;
        family::classify(&p.identity, p.control, p.charge_nvram, self.native_switch())
            == Battery::Confirmed
    }
    fn charge_bytes(&self) -> Option<[u8; 3]> {
        if !self.native_switch() {
            return None;
        }
        let [up, mode] = observed([ec::ADDR_BATTERY_LIMIT_UP, ec::ADDR_BATTERY_PROTECTION_MODE])?;
        let down = observed([ec::ADDR_BATTERY_LIMIT_DOWN]).map_or(255, |[n]| n);
        self.native_switch().then_some([up, down, mode])
    }
}
#[test]
fn q69_bank_allowlist() {
    for k in [
        0x07c3, 0x087f, 0x0770, 0x0742, 0x07b9, 0x07d0, 0x07a6, ec::ADDR_AC_RECOVERY, 3936,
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
    fn expected_reset(&self) -> Option<ModeEvidence> {
        self.reset.map(|p| p.image)
    }
    fn gpu_ac(&self) -> bool {
        self.restoring.is_none() && self.performance_power()
    }
    fn ram_fan_compat(&self) -> bool {
        self.compatible_fans()
    }
    fn authorized(&self) -> bool {
        self.platform.standard_modes
            && match self.restoring {
                None => self.performance_power(),
                Some(mode) => {
                    self.same()
                        && self.restore_supply(mode)
                        && self
                            .reset
                            .is_none_or(|p| mode == p.target.min(2) && self.reset_supply(p))
                }
            }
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
        self.platform.standard_modes && self.same()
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
fn permitted(modes: bool, tuning: bool, index: usize, custom: bool) -> bool {
    modes
        && match (index, custom) {
            (0..=2, false) => true,
            (3, true) => tuning,
            _ => false,
        }
}
impl Board for Physical {
    fn control_ready(&self, active: bool) -> Checked<bool> {
        self.check_control(active)
    }
    fn relinquish(&mut self) {
        self.drop_control();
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
        self.compatible_fans()
            && self
                .evidence
                .get()
                .is_some_and(|e| e.mode.mixed_custom() && e.fans == [0; 96])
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
    fn discard_tuning(&mut self) {
        self.clock_sample.set(None);
        self.evidence.set(None);
    }
    fn unplug_protect(&mut self) -> Checked<bool> {
        self.restoring = Some(1);
        let result = crate::boundary(std::panic::AssertUnwindSafe(|| {
            self.control(1, None, false).map(|_| true)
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
        if i != 6 || !old || !self.compatible_fans() {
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
        (self.platform.display_busy)()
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
        let (mut baseline, evidence) = (self.platform.read_tuning)(
            id,
            discrete_allowed && !self.platform.family_presets,
            epoch,
            force,
        );
        if let Ok(obs) = &mut baseline.sample {
            obs.standard = evidence.is_some()
                && (self.platform.standard_modes && self.same()
                    || self.platform.family_presets && self.native_switch());
            let gpu_state = evidence.and_then(|e| FixedGpuState::decode(e.gpu));
            obs.gpu_power_ready &= obs.standard
                && self.compatible_fans()
                && gpu_state.is_some()
                && evidence
                    .and_then(|e| e.device)
                    .is_some_and(|id| self.gpu_device(id, false));
            if obs.fixed_gpu() {
                eprintln!(
                    "tuning.read fixed_gpu=true eligible={} known_image={} unlatched={}",
                    obs.gpu_power_ready,
                    gpu_state.is_some(),
                    gpu_state == Some(FixedGpuState::Unlatched)
                );
            }
            if self.compatible_fans() {
                // ProfileOnly denotes available recovery data, never a claim
                // that this live image matches a manufacturer's table.
                obs.tables = openme_model::baseline::Tables::ProfileOnly;
                obs.table_ready =
                    obs.standard && evidence.is_some_and(|e| fans::ready(e.mode, &e.fans));
            } else {
                if self.platform.family_presets {
                    if self.platform.factory_modes.is_none() {
                        obs.tables = openme_model::baseline::Tables::MissingFactory;
                    }
                    obs.table_ready &=
                        obs.standard
                            && self.platform.factory_modes.as_ref().is_some_and(|t| {
                                evidence.is_some_and(|e| e.fans == flatten(&t[2]))
                            });
                } else {
                    obs.table_ready &=
                        self.tuning_allowed() && self.platform.factory_modes.is_some();
                }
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
            self.evidence.set(evidence);
        }
        baseline
    }
    fn tuning_allowed(&self) -> bool {
        let p = &self.platform;
        p.standard_modes && p.standard_tuning && !gm6(&p.identity, p.control) && self.same()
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
        let expected = self.platform.route?;
        if !self.same() {
            return None;
        }
        if expected == Route::Discrete && !(self.platform.awake)() {
            return None;
        }
        self.running().filter(|v| *v == expected)
    }
    fn control(
        &mut self,
        index: usize,
        tune: Option<Tune<'_>>,
        link: bool,
    ) -> Checked<Option<&'static str>> {
        if !self.platform.standard_modes && tune.is_none() && index < 3 {
            return self.factory_control(index, link);
        }
        if index < 2
            && tune.is_none()
            && self.restoring.is_none()
            && (self.platform.ac_online)() == Some(false)
        {
            self.restoring = Some(index);
            let result = self.control(index, None, link);
            self.restoring = None;
            return result;
        }
        if !permitted(
            self.platform.standard_modes,
            self.platform.standard_tuning,
            index,
            tune.is_some(),
        ) || (tune.is_some() && !self.tuning_allowed())
        {
            return Err("未确证的机型，已禁止写入");
        }
        if !self.authorized() {
            return Err("设备身份或交流供电未确认");
        }
        let standard_fan_before = if (0..=2).contains(&index) {
            fan_observation(self)
        } else {
            None
        };
        let mut offsets = None;
        if index <= 2 {
            if self.compatible_fans() && !(self.platform.native_identity)(&self.platform.identity) {
                return Err("设备身份已变化");
            }
            let factory = self
                .platform
                .factory_modes
                .as_ref()
                .map(|tables| flatten(&tables[index]));
            control::tuning::standard(self, index, factory.as_ref())?;
        } else {
            let mut plan = Plan::default();
            if let Some(t) = tune {
                if index != 3 {
                    return Err("invalid tuning mode");
                }
                plan.cpu(self, t.cpu, self.platform.thermal, false)?;
                plan.fans(self, t)?;
                if let Some(g) = t.gpu {
                    if !matches!(
                        self.controlled_route(),
                        Some(Route::Hybrid | Route::Discrete)
                    ) || !(self.platform.awake)()
                    {
                        return Err("独显未就绪，未写入");
                    }
                    let caps = (self.platform.graphics)().ok_or("显卡功耗能力未确认")?;
                    if self.platform.tgp != Some((caps.base, caps.db)) {
                        return Err("机型与显卡功耗不匹配");
                    }
                    plan.graphics(self, caps, g)?;
                    if g.turbo {
                        offsets = Some((g.core, g.memory))
                    }
                }
            } else if index == 3 {
                return Err("missing tuning");
            }
            plan.mode(
                self,
                index,
                tune.and_then(|t| t.gpu).is_some_and(|g| g.turbo),
            )?;
            if tune.is_some_and(|t| t.gpu.is_some())
                && (!self
                    .platform
                    .route
                    .is_some_and(|r| self.controlled_route() == Some(r))
                    || !(self.platform.awake)())
            {
                return Err("独显未就绪，未写入");
            }
            plan.commit(self)?;
            control::tuning::indicators(self, true);
        }
        if let (
            Some((before_latch, before_shape, before_table)),
            Some((after_latch, after_shape, after_table)),
        ) = (standard_fan_before, fan_observation(self))
        {
            eprintln!(
                "mode-observation mode={index} before_latch={before_latch} after_latch={after_latch} before_shape={before_shape} after_shape={after_shape} before_hash={:016x} after_hash={:016x} changed={}",
                fan_digest(&before_table),
                fan_digest(&after_table),
                before_table != after_table
            );
        }
        let os = link.then(|| {
            control::overlay(
                self,
                self.platform.overlay,
                if index == 3 { 1 } else { index },
            )
        });
        if let Some(status) = os {
            eprintln!("{status}")
        }
        if os == Some(control::MANUAL) {
            return Err(control::MANUAL);
        }
        if let Some(target) = offsets {
            if let Err(e) = control::offsets(self, self.platform.awake, target) {
                eprintln!("{e}");
                return Err(e);
            }
        }
        Ok(os)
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
        let base = self
            .evidence
            .take()
            .ok_or(TuningFailure::Rejected("请重新读取调校状态"))?;
        if self.platform.family_presets {
            if gpu != openme_protocol::GpuPower::Keep
                || offsets.is_some()
                || self.owns_clocks()
                || self.owned_gpu.get().is_some()
                || !base.mode.classic_turbo()
                || base.mode.0[7] & 128 != 0
                || self.restoring.is_some()
                || self.reset.is_some()
            {
                return Err(TuningFailure::Rejected(
                    "此通道仅支持已确认的处理器和风扇设置",
                ));
            }
            let table = self.platform.factory_modes.as_ref().map(|t| flatten(&t[2]));
            if fans.is_some() && (!dual || table.as_ref() != Some(&base.fans)) {
                return Err(TuningFailure::Rejected("未核实原厂风扇表"));
            }
            let bank = factory::Family::custom(self, fans.is_some());
            control::tuning::apply(
                &bank,
                base,
                cpu,
                fans,
                table.as_ref(),
                thermal,
                self.platform.thermal,
                gpu,
            )?;
            return Ok(openme_protocol::ClockResult::Idle);
        }
        if !self.authorized()
            || self.platform.route.is_none()
            || base
                .device
                .is_some_and(|id| (self.platform.device_state)().map(|v| v.0) != Some(id))
            || (self.platform.tuning_route)() != self.platform.route
        {
            return Err(TuningFailure::Rejected("设备或供电已变化，请重新读取"));
        }
        let compat = self.compatible_fans();
        if compat && !(self.platform.native_identity)(&self.platform.identity) {
            return Err(TuningFailure::Rejected("设备身份已变化"));
        }
        if gpu != openme_protocol::GpuPower::Keep
            && (!dual
                || !compat
                || !base.device.is_some_and(|id| self.gpu_device(id, false))
                || (self.platform.graphics)()
                    != Some(Graphics {
                        floor: 115,
                        base: 115,
                        db: 25,
                    }))
        {
            return Err(TuningFailure::Rejected("GPU 功耗能力或设备状态已变化"));
        }
        let factory = if compat {
            Some(fans::defaults()[2])
        } else {
            self.factory_table()
        };
        if fans.is_some() && (!dual || factory.is_none()) {
            return Err(TuningFailure::Rejected("风扇恢复表未核验"));
        }
        if self.owns_clocks() {
            return Err(TuningFailure::ClockBlocked("频偏恢复未确认"));
        }
        let plan = if let Some(pair) = offsets {
            if gpu == openme_protocol::GpuPower::Keep
                || (pair != [0, 0] && gpu != openme_protocol::GpuPower::Super)
            {
                return Err(TuningFailure::Rejected("频偏需要超级性能"));
            }
            Some(
                base.device
                    .and_then(|id| self.prepare_clocks(id, pair))
                    .ok_or(TuningFailure::ClockBlocked("频偏能力或双路读数未确认"))?,
            )
        } else if gpu == openme_protocol::GpuPower::Keep {
            None
        } else {
            return Err(TuningFailure::Rejected("频偏目标缺失"));
        };
        let encoded = fans.filter(|_| compat).map(|t| fans::encode(*t));
        control::tuning::apply(
            self,
            base,
            cpu,
            encoded.as_ref().or(fans),
            factory.as_ref(),
            thermal,
            self.platform.thermal,
            gpu,
        )?;
        Ok(plan.map_or(openme_protocol::ClockResult::Idle, |p| {
            self.commit_clocks(p)
        }))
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
    fn observation(&mut self, cmd: &Command) -> Option<(Route, Route, GpuSwitch)> {
        let read = (self.platform.read_gpu)(&self.store, cmd);
        self.platform.selected = read.map(|v| v.0);
        self.platform.route = read.map(|v| v.1);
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
    fn factory_table(&mut self) -> Option<[u8; 96]> {
        if !self.tuning_allowed() {
            return None;
        }
        self.platform
            .factory_modes
            .as_ref()
            .map(|tables| flatten(&tables[2]))
    }
    fn save(&mut self, c: &Command, s: &Snapshot) -> Save {
        if matches!(c, Command::Preference(openme_protocol::Preference::Startup)) {
            return save_login(&self.platform.startup, s.options.startup);
        }
        if let Command::Battery(n) = c {
            if s.percent != Some(*n) {
                return Save::Blocked;
            }
            let [_, _, a, b] = self.platform.control;
            return self.store.commit_limit(
                &self.platform.device_key,
                [a, b],
                *n,
                self.gate.owned,
                self.gate.prior,
            );
        }
        if let Command::Mode(n @ 0..=2) = c {
            if *n != s.mode {
                return Save::Blocked;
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
fn board_separates_builtin_modes_from_tuning() {
    for i in 0..3 {
        assert!(permitted(true, false, i, false));
        assert!(permitted(true, true, i, false));
        assert!(!permitted(false, false, i, false));
        assert!(!permitted(true, true, i, true));
    }
    assert!(!permitted(true, false, 3, true));
    assert!(!permitted(true, true, 3, false));
    assert!(permitted(true, true, 3, true));
}
#[test]
fn live_decoders_refuse_inferred_values() {
    assert_eq!(runtime(None, Some(85)), None);
    assert_eq!(runtime(Some(85), Some(170)), Some(Route::Hybrid));
    assert_eq!(runtime(Some(85), Some(0)), None);
}

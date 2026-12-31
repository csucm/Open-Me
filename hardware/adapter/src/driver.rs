//! Candidate command admission precedes the live driver boundary.
//! Missing board-specific readers/writers are not replaced by cached values.
use crate::{commands::Route, projection::Battery};
use openme_model::{ColorStage, ColorStatus};
use openme_protocol::{Checked, Command, GpuSwitch, Snapshot};
use openrevo_core::hal::{
    BatteryHealthMode, HardwareDriver, HardwarePowerMode, MechrevoHALImpl, MechrevoHardwareHAL,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cpu {
    pub pl: [u16; 3],
    pub temperature: Option<u8>,
    pub smooth: bool,
    pub step_ms: u16,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gpu {
    pub base: u8,
    pub boost: Option<u8>,
    pub turbo: bool,
    pub core: i32,
    pub memory: i32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Light {
    White(u8),
    Effect(u8),
    Level(u8),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Save {
    Saved,
    Blocked,
    Failed,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    pub name: String,
    pub hz: u32,
    pub rates: Vec<u32>,
}

impl Panel {
    pub fn observed_hz(&self) -> u16 {
        u16::try_from(self.hz)
            .ok()
            .filter(|&hz| openme_protocol::valid_hz(hz))
            .unwrap_or(0)
    }
    pub fn choices(&self) -> Vec<u16> {
        let Some(rates) = self
            .rates
            .iter()
            .map(|&v| u16::try_from(v).ok())
            .collect::<Option<Vec<_>>>()
        else {
            return vec![];
        };
        if openme_protocol::valid_rates(&rates) {
            rates
        } else {
            vec![]
        }
    }
}

pub use crate::control::rgb::Image;

/// Board operations whose complete semantics are not provided by the generic
/// HAL. The binding must return fresh observations rather than command echoes.
pub trait RateControl {
    fn clear_policy(&mut self) {}
    fn panel(&mut self) -> Option<Panel>;
    fn change(&mut self, panel: &Panel, hz: u32) -> Checked<bool>;
    fn keep(&mut self, panel: &Panel, due: std::time::Instant) -> Commit;
    fn evaluate(&mut self, low: bool) -> Checked<openme_core_domain::DisplayUpdate>;
}
#[derive(PartialEq, Debug)]
pub enum Commit {
    Saved,
    Late,
    Unconfirmed,
}
#[derive(Debug, PartialEq, Eq, Copy, Clone)]
pub enum ChargeResult {
    Denied,
    Unconfirmed,
    Verified(u8),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SleepError {
    Rejected,
    Unknown,
}
pub type SleepResult = Result<openme_protocol::PowerSnapshot, SleepError>;

pub type IccResult = Result<
    (
        openme_protocol::IccStatus,
        Option<openme_protocol::IccCatalog>,
    ),
    openme_protocol::IccReason,
>;
pub trait IccControl {
    fn ready(&self, op: &Command) -> bool;
    fn execute(&mut self, op: &Command) -> IccResult;
    fn invalidate(&mut self);
}
pub trait ColorControl {
    fn active(&self) -> bool {
        false
    }
    fn settled(&self) -> bool {
        !self.active()
    }
    fn apply(&mut self, values: Option<[i32; 7]>) -> ColorStatus;
    fn invalidate(&mut self);
}
pub enum WakeCheck {
    Standard(usize),
    PreparedCustom,
    Custom { matched: bool },
}
pub trait Board {
    fn diagnose_cpu_temperature(&mut self, s: &Snapshot, fields: openme_protocol::Demand);
    fn turbo_busy(&self) -> bool {
        false
    }
    fn turbo(
        &mut self,
        _: &mut Snapshot,
        _: Option<openme_model::TurboSubmode>,
        _: bool,
    ) -> Option<&'static str> {
        None
    }
    fn refresh_turbo(&mut self, _: &mut Snapshot) {}
    fn white(&mut self, _expected: u8, _target: u8) -> Checked<()> {
        Err("未确认白光背光能力")
    }
    fn control_ready(&self, _active: bool) -> Checked<bool> {
        Err("当前设备无法接管")
    }
    fn return_key(&mut self) {}
    fn relinquish(&mut self) {}
    fn commit_control(&mut self, _s: &Snapshot) -> Option<crate::projection::Limits> {
        None
    }
    fn observe_control(&mut self, _s: &mut Snapshot) -> Checked<()> {
        Err("设备身份未确认")
    }
    fn native_plugins(
        &mut self,
        _op: openme_protocol::wire::NativePluginOp,
    ) -> openme_protocol::wire::NativePluginState {
        openme_protocol::wire::NativePluginState::Failed
    }
    fn storage(
        &mut self,
        _op: openme_protocol::wire::StorageOp,
    ) -> openme_protocol::wire::StorageState {
        openme_protocol::wire::StorageState::Failed
    }
    fn discard_tuning(&mut self) {}
    fn tuning_rejected(
        &mut self,
        _reason: &'static str,
        _cooling: Option<bool>,
        _restored: Option<bool>,
    ) {
    }
    fn sleep_office(
        &mut self,
        _s: &Snapshot,
        _row: Option<&crate::storage::CustomRestore>,
    ) -> Checked<()> {
        Err("no sleep controller")
    }
    fn wake_check(
        &mut self,
        _s: &Snapshot,
        _row: Option<&crate::storage::CustomRestore>,
    ) -> Checked<WakeCheck> {
        Err("no wake controller")
    }
    fn wake_curve_reset(&self) -> bool {
        false
    }
    fn wake_clocks(&mut self, _pair: [i32; 2]) -> Checked<()> {
        Err("no clock controller")
    }
    fn owns_clocks(&self) -> bool {
        false
    }
    fn restore_clocks(&mut self, _allow_wake: bool) -> Checked<()> {
        Ok(())
    }
    fn unplug_protect(&mut self) -> Checked<bool> {
        Err("拔电退均衡不可用")
    }
    fn color(&mut self, _values: Option<[i32; 7]>) -> ColorStatus {
        ColorStatus {
            matrix: ColorStage::Unavailable,
            gamma: ColorStage::Unavailable,
        }
    }
    fn icc_ready(&self, _op: &Command) -> bool {
        false
    }
    fn icc(&mut self, _op: &Command) -> IccResult {
        Err(openme_protocol::IccReason::Unsupported)
    }
    fn invalidate_color(&mut self) {}
    fn sleep_policy(
        &mut self,
        _op: &openme_protocol::PowerCommand,
        _base: &openme_protocol::PowerSnapshot,
    ) -> SleepResult {
        Err(SleepError::Rejected)
    }

    fn quick(&mut self, _i: usize, _old: bool) -> Checked<()> {
        Err("开关不可用")
    }
    fn boost(&self) -> Option<bool> {
        None
    }
    fn set_supply(&mut self, _key: openme_protocol::PolicyKey, _enabled: bool) -> Option<bool> {
        None
    }
    fn plans(
        &mut self,
        _op: &openme_protocol::PowerCommand,
        _link: bool,
    ) -> Checked<openme_protocol::PowerSnapshot> {
        Err("方案不可用")
    }

    fn rates(&mut self) -> &mut dyn RateControl;
    fn display_busy(&self) -> bool;
    fn apply_cpu_fans(
        &mut self,
        _cpu: Cpu,
        _fans: Option<&[u8; 96]>,
        _dual: bool,
        _thermal: openme_protocol::CpuThermal,
        _gpu: openme_protocol::GpuPower,
        _offsets: Option<[i32; 2]>,
    ) -> Result<openme_protocol::ClockResult, TuningFailure> {
        Err(TuningFailure::Rejected("CPU 调校写入不可用"))
    }
    fn stored_tuning(&self) -> Option<openme_core_domain::Settings>;
    fn read_tuning(
        &self,
        id: u64,
        discrete_allowed: bool,
        epoch: u64,
        force: bool,
    ) -> openme_protocol::TuningBaseline;
    fn rgb(&mut self, target: Image, expected: Option<Image>, level_only: bool) -> Checked<Image>;
    fn brightness(&mut self, write: Option<u8>) -> Brightness;
    fn control(&mut self, index: usize, link: bool) -> Checked<Option<&'static str>>;
    fn controlled_route(&mut self) -> Option<Route>;
    fn unlock(&mut self, current: GpuSwitch, enable: bool) -> Save;
    fn observation(&mut self, cmd: &Command) -> Option<crate::commands::GpuRead>;
    fn selected(&self) -> Option<Route>;
    fn supply(&self) -> (Option<u16>, Option<bool>);
    fn ready(&self) -> bool;
    fn charge_deadline(&self) -> Option<std::time::Instant> {
        None
    }
    fn cancel_charge_effect(&mut self) {}
    fn poll_charge_effect(
        &mut self,
        _now: std::time::Instant,
    ) -> Option<openme_protocol::ChargeObservation> {
        None
    }
    fn charge_state(&self) -> Option<openme_protocol::ChargeState> {
        None
    }
    fn sync_charge(&mut self) -> (Battery, Option<u8>);
    fn set_charge(&mut self, mode: BatteryHealthMode) -> ChargeResult;

    fn running(&mut self) -> Option<Route>;

    fn dc_notice(&self) -> Option<&'static str> {
        None
    }
    fn save(&mut self, cmd: &Command, state: &Snapshot) -> Save;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brightness {
    Verified(u8),
    Unavailable,
    Rejected,
    Uncertain(Option<u8>),
}
impl Brightness {
    pub fn observed(self) -> i32 {
        match self {
            Self::Verified(v @ 0..=100) => i32::from(v),
            _ => -1,
        }
    }
}
pub(super) trait Driver {
    fn turbo_busy(&self) -> bool {
        false
    }
    fn turbo(
        &mut self,
        _: &mut Snapshot,
        _: Option<openme_model::TurboSubmode>,
        _: bool,
    ) -> Option<&'static str> {
        None
    }
    fn refresh_turbo(&mut self, _: &mut Snapshot) {}
    fn panel_action(
        &mut self,
        _: openme_protocol::PanelAction,
        _: openme_protocol::PanelMux,
    ) -> Checked<Option<openme_protocol::PanelMux>> {
        Err("当前设备不支持此操作")
    }
    fn control_ready(&self, _active: bool) -> Checked<bool> {
        Err("当前设备无法接管")
    }
    fn return_key(&mut self) {}
    fn relinquish(&mut self) {}
    fn commit_control(&mut self, _s: &Snapshot) -> Option<crate::projection::Limits> {
        None
    }
    fn observe_control(&mut self, _s: &mut Snapshot) -> Checked<()> {
        Err("设备身份未确认")
    }
    fn storage(
        &mut self,
        _op: openme_protocol::wire::StorageOp,
    ) -> openme_protocol::wire::StorageState {
        openme_protocol::wire::StorageState::Failed
    }
    fn native_plugins(
        &mut self,
        _op: openme_protocol::wire::NativePluginOp,
    ) -> openme_protocol::wire::NativePluginState {
        openme_protocol::wire::NativePluginState::Failed
    }
    fn white(&mut self, _expected: u8, _target: u8) -> Checked<()> {
        Err("白光背光不可用")
    }
    fn discard_tuning(&mut self) {}
    fn tuning_rejected(
        &mut self,
        _reason: &'static str,
        _cooling: Option<bool>,
        _restored: Option<bool>,
    ) {
    }
    fn sleep_office(
        &mut self,
        _s: &Snapshot,
        _row: Option<&crate::storage::CustomRestore>,
    ) -> Checked<()> {
        Err("no sleep controller")
    }
    fn wake_check(
        &mut self,
        _s: &Snapshot,
        _row: Option<&crate::storage::CustomRestore>,
    ) -> Checked<WakeCheck> {
        Err("no wake controller")
    }
    fn wake_curve_reset(&self) -> bool {
        false
    }
    fn wake_clocks(&mut self, _pair: [i32; 2]) -> Checked<()> {
        Err("no clock controller")
    }
    fn owns_clocks(&self) -> bool {
        false
    }
    fn restore_clocks(&mut self, _allow_wake: bool) -> Checked<()> {
        Ok(())
    }
    fn unplug_protect(&mut self) -> Checked<bool> {
        Err("拔电退均衡不可用")
    }
    fn color(&mut self, _values: Option<[i32; 7]>) -> ColorStatus {
        ColorStatus {
            matrix: ColorStage::Unavailable,
            gamma: ColorStage::Unavailable,
        }
    }
    fn icc_ready(&self, _op: &Command) -> bool {
        false
    }
    fn icc(&mut self, _op: &Command) -> IccResult {
        Err(openme_protocol::IccReason::Unsupported)
    }
    fn invalidate_color(&mut self) {}
    fn sleep_policy(
        &mut self,
        _op: &openme_protocol::PowerCommand,
        _base: &openme_protocol::PowerSnapshot,
    ) -> SleepResult {
        Err(SleepError::Rejected)
    }

    fn quick(&mut self, _i: usize, _old: bool) -> Checked<()> {
        Err("开关不可用")
    }
    fn boost(&self) -> Option<bool> {
        None
    }
    fn set_supply(&mut self, _key: openme_protocol::PolicyKey, _enabled: bool) -> Option<bool> {
        None
    }
    fn plans(
        &mut self,
        _op: &openme_protocol::PowerCommand,
        _link: bool,
    ) -> Checked<openme_protocol::PowerSnapshot> {
        Err("方案不可用")
    }

    fn stored_tuning(&self) -> Option<openme_core_domain::Settings> {
        None
    }
    fn read_tuning(
        &self,
        _id: u64,
        _discrete_allowed: bool,
        _epoch: u64,
        _force: bool,
    ) -> Option<openme_protocol::TuningBaseline> {
        None
    }
    fn rgb(
        &mut self,
        _target: Image,
        _expected: Option<Image>,
        _level_only: bool,
    ) -> Checked<Image> {
        Err("键盘身份未确认")
    }
    fn brightness(&mut self, write: Option<u8>) -> Brightness;
    fn prepare(&mut self, c: Cpu, g: Option<Gpu>, t: &[u8; 96], dual: bool) -> Checked<()>;
    fn verify(&mut self, c: Cpu, g: Option<Gpu>, t: &[u8; 96]) -> Checked<()>;
    fn control(&mut self, _index: usize, _link: bool) -> Checked<Option<&'static str>> {
        Err("未确证的机型，已禁止写入")
    }
    fn apply_cpu_fans(
        &mut self,
        _cpu: Cpu,
        _fans: Option<&[u8; 96]>,
        _dual: bool,
        _thermal: openme_protocol::CpuThermal,
        _gpu: openme_protocol::GpuPower,
        _offsets: Option<[i32; 2]>,
    ) -> Result<openme_protocol::ClockResult, TuningFailure> {
        Err(TuningFailure::Rejected("CPU 调校写入不可用"))
    }
    fn observe(
        &mut self,
        _s: &Snapshot,
        _f: openme_protocol::Demand,
    ) -> openme_protocol::BoardValues {
        Default::default()
    }
    fn ready(&self) -> bool;
    fn mode(&mut self, m: HardwarePowerMode) -> bool;
    fn read_mode(&mut self) -> Option<HardwarePowerMode>;
    fn charge_deadline(&self) -> Option<std::time::Instant> {
        None
    }
    fn cancel_charge_effect(&mut self) {}
    fn poll_charge_effect(
        &mut self,
        _now: std::time::Instant,
    ) -> Option<openme_protocol::ChargeObservation> {
        None
    }
    fn charge_state(&self) -> Option<openme_protocol::ChargeState> {
        None
    }
    fn sync_charge(&mut self) -> (Battery, Option<u8>);
    fn battery(&mut self, b: BatteryHealthMode) -> ChargeResult;
    fn observation(&mut self, cmd: &Command) -> Option<crate::commands::GpuRead> {
        if !matches!(cmd, Command::ReadGpu) {
            return None;
        }
        Some(crate::commands::GpuRead::Routes(
            self.route(false)?,
            self.route(true)?,
            GpuSwitch::default(),
        ))
    }
    fn unlock(&mut self, _: GpuSwitch, _: bool) -> Save {
        Save::Blocked
    }
    fn route(&mut self, hot: bool) -> Option<Route>;
    fn select(&mut self, r: Route, hot: bool) -> bool;
    fn light(&mut self, l: Light) -> bool;
    fn read_light(&mut self, l: Light) -> Option<Light>;
    fn factory_table(&mut self) -> Option<[u8; 96]> {
        None
    }
    fn cpu(&mut self, c: Cpu) -> Checked<Cpu>;
    fn gpu(&mut self, g: Gpu) -> Checked<Gpu>;
    fn fans(&mut self, table: &[u8; 96], dual: bool) -> Checked<[u8; 96]>;
    fn panel(&mut self) -> Option<Panel>;
    fn refresh(&mut self, panel: &Panel, hz: u32) -> Checked<bool>;
    fn keep(&mut self, panel: &Panel, due: std::time::Instant) -> Commit;
    fn evaluate(&mut self, _low: bool) -> Checked<openme_core_domain::DisplayUpdate> {
        Err("no rate controller")
    }
    fn dc_notice(&self) -> Option<&'static str> {
        None
    }
    fn save(&mut self, cmd: &Command, s: &Snapshot) -> Save;
}
pub struct Live {
    pub hal: &'static MechrevoHALImpl,
    pub board: Box<dyn Board>,
    pub battery: Battery,
}
impl Driver for Live {
    fn turbo_busy(&self) -> bool {
        self.board.turbo_busy()
    }
    fn turbo(
        &mut self,
        s: &mut Snapshot,
        target: Option<openme_model::TurboSubmode>,
        manual: bool,
    ) -> Option<&'static str> {
        self.board.turbo(s, target, manual)
    }
    fn refresh_turbo(&mut self, s: &mut Snapshot) {
        self.board.refresh_turbo(s)
    }
    fn white(&mut self, expected: u8, target: u8) -> Checked<()> {
        self.board.white(expected, target)
    }
    fn control_ready(&self, active: bool) -> Checked<bool> {
        self.board.control_ready(active)
    }
    fn return_key(&mut self) {
        self.board.return_key();
    }
    fn relinquish(&mut self) {
        self.board.relinquish();
    }
    fn observe_control(&mut self, s: &mut Snapshot) -> Checked<()> {
        self.board.observe_control(s)
    }
    fn commit_control(&mut self, s: &Snapshot) -> Option<crate::projection::Limits> {
        self.battery = s.charge.route;
        self.board.commit_control(s)
    }
    fn native_plugins(
        &mut self,
        op: openme_protocol::wire::NativePluginOp,
    ) -> openme_protocol::wire::NativePluginState {
        self.board.native_plugins(op)
    }
    fn storage(
        &mut self,
        op: openme_protocol::wire::StorageOp,
    ) -> openme_protocol::wire::StorageState {
        self.board.storage(op)
    }
    fn sleep_office(
        &mut self,
        s: &Snapshot,
        row: Option<&crate::storage::CustomRestore>,
    ) -> Checked<()> {
        self.board.sleep_office(s, row)
    }
    fn wake_check(
        &mut self,
        s: &Snapshot,
        row: Option<&crate::storage::CustomRestore>,
    ) -> Checked<WakeCheck> {
        self.board.wake_check(s, row)
    }
    fn wake_curve_reset(&self) -> bool {
        self.board.wake_curve_reset()
    }
    fn wake_clocks(&mut self, pair: [i32; 2]) -> Checked<()> {
        self.board.wake_clocks(pair)
    }
    fn owns_clocks(&self) -> bool {
        self.board.owns_clocks()
    }
    fn restore_clocks(&mut self, allow_wake: bool) -> Checked<()> {
        self.board.restore_clocks(allow_wake)
    }
    fn tuning_rejected(
        &mut self,
        reason: &'static str,
        cooling: Option<bool>,
        restored: Option<bool>,
    ) {
        self.board.tuning_rejected(reason, cooling, restored)
    }
    fn discard_tuning(&mut self) {
        self.board.discard_tuning()
    }
    fn unplug_protect(&mut self) -> Checked<bool> {
        self.board.unplug_protect()
    }
    fn color(&mut self, values: Option<[i32; 7]>) -> ColorStatus {
        self.board.color(values)
    }
    fn icc_ready(&self, op: &Command) -> bool {
        self.board.icc_ready(op)
    }
    fn icc(&mut self, op: &Command) -> IccResult {
        self.board.icc(op)
    }
    fn invalidate_color(&mut self) {
        self.board.invalidate_color()
    }
    fn observe(
        &mut self,
        s: &Snapshot,
        f: openme_protocol::Demand,
    ) -> openme_protocol::BoardValues {
        use openme_protocol::{BoardValues, Demand};
        let mode = s.mode;
        let mut v = BoardValues::default();
        if f.has(Demand::CPU_TEMP) {
            v.cpu_temp = self.hal.read_live_cpu_temp().map(u16::from)
        }
        if f.has(Demand::CPU_FAN | Demand::SECOND_FAN) {
            if let Ok((cpu, second)) = self.hal.read_fan_rpm() {
                v.rpm = [Some(cpu), Some(second)]
            }
        }
        // Refreshing the preset cache can open a GPU session. Never do that here.
        if f.has(Demand::FACTORY | Demand::CPU_PL1) && mode < 3 {
            use openrevo_core::driver::wmi_ec as ec;
            let key = [
                ec::ADDR_OFFICE_PL1,
                ec::ADDR_BALANCE_PL1,
                ec::ADDR_TURBO_PL1,
            ][mode];
            v.pl1 = ec::wmi_batch_read_ec_checked(&[key])
                .ok()
                .and_then(|r| r.first().copied())
                .filter(|n| (1..=254).contains(n))
                .map(u16::from);
        }
        if f.has(Demand::BATTERY) {
            (v.battery, v.plugged) = self.board.supply()
        }
        if v.cpu_temp.is_none() {
            self.board.diagnose_cpu_temperature(s, f);
        }
        v
    }
    fn brightness(&mut self, write: Option<u8>) -> Brightness {
        self.board.brightness(write)
    }
    fn rgb(&mut self, target: Image, expected: Option<Image>, level_only: bool) -> Checked<Image> {
        self.board.rgb(target, expected, level_only)
    }
    fn quick(&mut self, i: usize, old: bool) -> Checked<()> {
        self.board.quick(i, old)
    }
    fn boost(&self) -> Option<bool> {
        self.board.boost()
    }
    fn sleep_policy(
        &mut self,
        op: &openme_protocol::PowerCommand,
        base: &openme_protocol::PowerSnapshot,
    ) -> SleepResult {
        self.board.sleep_policy(op, base)
    }
    fn set_supply(&mut self, key: openme_protocol::PolicyKey, enabled: bool) -> Option<bool> {
        self.board.set_supply(key, enabled)
    }
    fn plans(
        &mut self,
        op: &openme_protocol::PowerCommand,
        link: bool,
    ) -> Checked<openme_protocol::PowerSnapshot> {
        self.board.plans(op, link)
    }
    fn ready(&self) -> bool {
        self.board.ready()
    }
    fn read_tuning(
        &self,
        id: u64,
        discrete_allowed: bool,
        epoch: u64,
        force: bool,
    ) -> Option<openme_protocol::TuningBaseline> {
        Some(self.board.read_tuning(id, discrete_allowed, epoch, force))
    }
    fn stored_tuning(&self) -> Option<openme_core_domain::Settings> {
        self.board.stored_tuning()
    }
    fn control(&mut self, index: usize, link: bool) -> Checked<Option<&'static str>> {
        self.board.control(index, link)
    }
    fn apply_cpu_fans(
        &mut self,
        cpu: Cpu,
        fans: Option<&[u8; 96]>,
        dual: bool,
        thermal: openme_protocol::CpuThermal,
        gpu: openme_protocol::GpuPower,
        offsets: Option<[i32; 2]>,
    ) -> Result<openme_protocol::ClockResult, TuningFailure> {
        self.board
            .apply_cpu_fans(cpu, fans, dual, thermal, gpu, offsets)
    }
    fn prepare(&mut self, _: Cpu, _: Option<Gpu>, _: &[u8; 96], _: bool) -> Checked<()> {
        Err("requires transaction")
    }
    fn verify(&mut self, _: Cpu, _: Option<Gpu>, _: &[u8; 96]) -> Checked<()> {
        Err("requires transaction")
    }
    fn mode(&mut self, m: HardwarePowerMode) -> bool {
        // Never route a live candidate through the legacy profile resolver.
        let _ = m;
        false
    }
    fn read_mode(&mut self) -> Option<HardwarePowerMode> {
        None
    }
    fn charge_deadline(&self) -> Option<std::time::Instant> {
        self.board.charge_deadline()
    }
    fn cancel_charge_effect(&mut self) {
        self.board.cancel_charge_effect()
    }
    fn charge_state(&self) -> Option<openme_protocol::ChargeState> {
        self.board.charge_state()
    }
    fn poll_charge_effect(
        &mut self,
        now: std::time::Instant,
    ) -> Option<openme_protocol::ChargeObservation> {
        let obs = self.board.poll_charge_effect(now)?;
        self.battery = obs.state.route;
        Some(obs)
    }
    fn sync_charge(&mut self) -> (Battery, Option<u8>) {
        let result = self.board.sync_charge();
        self.battery = result.0;
        result
    }
    fn battery(&mut self, b: BatteryHealthMode) -> ChargeResult {
        if self.battery != Battery::Confirmed || self.board.display_busy() {
            return ChargeResult::Denied;
        }
        self.board.set_charge(b)
    }
    fn observation(&mut self, cmd: &Command) -> Option<crate::commands::GpuRead> {
        self.board.observation(cmd)
    }
    fn unlock(&mut self, current: GpuSwitch, enable: bool) -> Save {
        self.board.unlock(current, enable)
    }
    fn route(&mut self, hot: bool) -> Option<Route> {
        if hot {
            self.board.running()
        } else {
            self.board.selected()
        }
    }
    // No synchronous firmware or lighting writes. Keep these
    // unlinked even if the outer command filter changes in a later batch.
    fn select(&mut self, _: Route, _: bool) -> bool {
        false
    }
    fn light(&mut self, _: Light) -> bool {
        false
    }
    fn read_light(&mut self, _: Light) -> Option<Light> {
        None
    }
    fn cpu(&mut self, _: Cpu) -> Checked<Cpu> {
        Err("requires transaction")
    }
    fn gpu(&mut self, _: Gpu) -> Checked<Gpu> {
        Err("requires transaction")
    }
    fn fans(&mut self, _: &[u8; 96], _: bool) -> Checked<[u8; 96]> {
        Err("requires transaction")
    }
    fn panel(&mut self) -> Option<Panel> {
        if self.board.display_busy() {
            return None;
        }
        self.board.rates().panel()
    }
    fn refresh(&mut self, panel: &Panel, hz: u32) -> Checked<bool> {
        if self.board.display_busy() {
            return Ok(false);
        }
        self.board.rates().change(panel, hz)
    }
    fn keep(&mut self, panel: &Panel, due: std::time::Instant) -> Commit {
        if self.board.display_busy() {
            return Commit::Unconfirmed;
        }
        self.board.rates().keep(panel, due)
    }
    fn evaluate(&mut self, low: bool) -> Checked<openme_core_domain::DisplayUpdate> {
        if self.board.display_busy() {
            return Err("display worker still active");
        }
        self.board.rates().evaluate(low)
    }
    fn dc_notice(&self) -> Option<&'static str> {
        self.board.dc_notice()
    }
    fn save(&mut self, cmd: &Command, s: &Snapshot) -> Save {
        self.board.save(cmd, s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TuningFailure {
    Protected {
        reason: &'static str,
        cooling_confirmed: bool,
    },
    Rejected(&'static str),
    // The one-shot hardware grant is consumed. The local editor may stay open.
    ClockBlocked(&'static str),
    Unknown {
        cooling_confirmed: bool,
        stage: openme_protocol::TuningStage,
    },
}

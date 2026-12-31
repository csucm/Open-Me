//! Fixed non-EC channels. No raw device command crosses the protocol.
use super::*;
use openrevo_core::hal::HardwarePowerMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardField {
    White,
    FnLock,
}
pub trait KeyboardChannel {
    fn maximum(&self) -> u8;
    fn read(&self, field: KeyboardField) -> Option<u8>;
    fn set(&self, field: KeyboardField, value: u8) -> bool;
}

use openme_protocol::{BoardValues, Demand, HardwareControl, PanelAction, PanelMux, PanelRoute};
pub trait PanelChannel {
    fn inspect_camera(&mut self) -> Result<bool, openme_protocol::CameraProbe>;
    fn set_camera(&self, old: bool) -> Checked<()>;
    fn prepare(&mut self) -> openme_protocol::PanelRead {
        Default::default()
    }
    fn mux(&self) -> PanelMux {
        PanelMux::default()
    }
    fn send(&self, _: PanelAction) -> bool {
        false
    }
    fn family(&self) -> PanelRoute;
    fn valid(&self) -> bool;
    fn t140_restore_key(&self) -> Option<String> {
        None
    }
    fn live_mode(&self) -> Option<usize>;
    fn select_mode(&self, mode: usize) -> bool;
    fn online(&self) -> Option<bool>;
    fn state(&self, index: usize) -> Option<bool>;
    fn set(&self, index: usize, on: bool) -> bool;
    fn observe(&mut self, fields: Demand) -> BoardValues;
    fn drain(&mut self);
}

// Standard desktop services have no access to the native HAL or EC.
pub struct WindowsPanel {
    pub switches: Box<dyn Switches>,
    pub brightness: Box<dyn Fn(Option<u8>) -> Brightness>,
    pub observe_brightness: Box<dyn Fn() -> Checked<i32>>,
    pub busy: Box<dyn Fn() -> bool>,
    pub rates: Box<dyn RateControl>,
    pub color: Box<dyn ColorControl>,
    pub icc: Box<dyn IccControl>,
}
struct Declared {
    windows: Option<WindowsPanel>,
    channel: Option<Box<dyn PanelChannel>>,
    observed: Option<usize>,
    keyboard_blocked: [bool; 2],
    touchpad_blocked: bool,
    mode_blocked: bool,
    blocked: [bool; 4],
    allow_dc: bool,
    store: Store,
    startup: Option<LoginTask>,
    keyboard: Option<Box<dyn KeyboardChannel>>,
}
fn discover(
    blocked: [bool; 2],
    base: &mut Snapshot,
    io: &dyn KeyboardChannel,
) -> Option<openme_model::LightingCapabilities> {
    use openme_model::{KeyboardCapability, LightingCapabilities, MonochromeLevels};
    if let Some(lock @ 0..=1) = (!blocked[1])
        .then(|| io.read(KeyboardField::FnLock))
        .flatten()
    {
        base.toggle_caps[2] = true;
        base.toggles[2] = lock == 1;
    }
    let maximum = io.maximum();
    if blocked[0] || !matches!(maximum, 2 | 3) {
        return None;
    }
    let level = io.read(KeyboardField::White).filter(|v| *v <= maximum)?;
    base.light = level.into();
    base.prefs.last_white_level = if level == 0 { maximum } else { level }.into();
    Some(LightingCapabilities {
        keyboard: KeyboardCapability::White,
        monochrome: Some(MonochromeLevels {
            maximum: maximum.into(),
        }),
        ..Default::default()
    })
}
#[derive(Clone, Copy)]
enum ModeRequest {
    Manual,
    Unplug,
    Startup { ac: bool },
}

impl Declared {
    fn inspect(&mut self, base: &mut Snapshot) -> Checked<()> {
        let ch = self.channel.as_mut().ok_or(UNAVAILABLE)?;
        ch.drain();
        if !ch.valid() {
            return Err("设备身份已变化，未接管");
        }
        let family = ch.family();
        if !family.wmi() && base.charge.route != Battery::LegacyBlocked {
            base.panel_read = ch.prepare();
        }
        if family == PanelRoute::Mrid6 {
            base.panel_mux = ch.mux();
        }
        self.observed = if family.wmi() && !self.mode_blocked {
            ch.live_mode().filter(|n| *n < 3)
        } else {
            None
        };
        base.mode = self.observed.unwrap_or(openme_model::MODE_UNKNOWN);
        base.mode_pending = self.observed.is_none();
        for i in [0, 1, 2, 4, 7] {
            let value = match i {
                0 if self.touchpad_blocked || !family.bld() => None,
                2 => None,
                _ => ch.state(i),
            };
            base.toggle_caps[i] = value.is_some();
            base.toggles[i] = value.unwrap_or(false);
        }
        let camera = ch.inspect_camera();
        base.windows_camera = camera
            .err()
            .unwrap_or(openme_protocol::CameraProbe::Available);
        base.toggle_caps[3] = camera.is_ok();
        base.toggles[3] = camera.unwrap_or(false);
        base.toggle_caps[8] = true;
        base.light = 0;
        base.lighting = self
            .keyboard
            .as_deref()
            .and_then(|k| discover(self.keyboard_blocked, base, k))
            .unwrap_or_default();
        if let Some(w) = self.windows.as_mut() {
            base.power = quick::read_power(&*w.switches, false);
            base.refresh = 0;
            base.rates.clear();
            base.display = openme_protocol::PANEL.into();
            if let Some(p) = w.rates.panel() {
                base.refresh = p.observed_hz();
                base.rates = p.choices();
                base.display = p.name;
            }
            base.brightness = (w.observe_brightness)().unwrap_or(-1);
        }
        if !ch.valid() {
            return Err("读取期间设备已变化");
        }
        Ok(())
    }
    fn restore_t140(&mut self, s: &mut Snapshot) {
        if s.panel_route != Some(PanelRoute::T140) || !s.options.restore_mode {
            return;
        }
        s.options.restore_mode = false;
        let Some(io) = self.channel.as_ref() else {
            return;
        };
        let Some(key) = io.t140_restore_key() else {
            return;
        };
        let Some((_config, _pin, saved)) = self.store.t140_target(&key) else {
            return;
        };
        s.options.restore_mode = true;
        if self.observed.is_none() || self.mode_blocked || s.hardware != HardwareControl::Active {
            return;
        }
        let Some(ac) = io.online() else { return };
        let target = quick::startup_target(saved, Some(ac), self.allow_dc);
        if self
            .switch_mode(target, ModeRequest::Startup { ac })
            .is_err()
        {
            // Never infer the hardware state from a saved target after a failed transition.
            self.observed = None;
        }
        s.mode = self.observed.unwrap_or(openme_model::MODE_UNKNOWN);
        s.mode_pending = self.observed.is_none();
    }
    fn save_t140(&mut self, s: &Snapshot) -> Save {
        if s.hardware != HardwareControl::Active
            || self.mode_blocked
            || s.mode_pending
            || self.observed != Some(s.mode)
            || s.mode > 2
        {
            return Save::Blocked;
        }
        let Some(io) = self.channel.as_mut() else {
            return Save::Blocked;
        };
        io.drain();
        let Some(key) = io.t140_restore_key() else {
            return Save::Blocked;
        };
        if io.family() != PanelRoute::T140 || io.live_mode() != Some(s.mode) || !io.valid() {
            return Save::Blocked;
        }
        self.store.save_t140(&key, s.mode)
    }
    fn switch_mode(&mut self, target: usize, request: ModeRequest) -> Checked<()> {
        let io = self.channel.as_mut().ok_or(UNAVAILABLE)?;
        io.drain();
        let expected = self.observed.ok_or("请先重新读取并接管")?;
        if self.mode_blocked || !io.family().wmi() || !io.valid() || target > 2 {
            return Err("模式通道未就绪，请重新读取并接管");
        }
        let current = io.live_mode();
        if current != Some(expected) {
            self.observed = None;
            return Err("性能档位已变化或未读到，请重新读取并接管");
        }
        let supply = || match request {
            ModeRequest::Unplug => io.online() == Some(false),
            ModeRequest::Startup { ac } => {
                io.family() == PanelRoute::T140
                    && io.online() == Some(ac)
                    && (target != 2 || ac || self.allow_dc)
            }
            ModeRequest::Manual => {
                target != 2 || matches!(io.online(),Some(ac) if ac || self.allow_dc)
            }
        };
        if !io.valid() || !supply() {
            return Err("请确认设备和交流供电后再切换");
        }
        if expected != target
            && (!io.select_mode(target)
                || !io.valid()
                || io.live_mode() != Some(target)
                || !io.valid())
        {
            self.mode_blocked = true;
            self.observed = None;
            return Err(crate::control::MANUAL);
        }
        self.observed = Some(target);
        if target == 2 && !supply() {
            if io.online() == Some(false) {
                self.switch_mode(1, ModeRequest::Unplug)?;
            }
            return Err(crate::control::MANUAL);
        }
        Ok(())
    }
    fn change(&mut self, field: KeyboardField, expected: u8, target: u8) -> Checked<()> {
        if let Some(c) = self.channel.as_mut() {
            c.drain();
            if !c.family().wmi() {
                return Err(UNAVAILABLE);
            }
        }
        let block = usize::from(field == KeyboardField::FnLock);
        if self.keyboard_blocked[block] {
            return Err("该键盘操作未确认，本会话不重试");
        }
        let io = self.keyboard.as_deref().ok_or(UNAVAILABLE)?;
        let maximum = if field == KeyboardField::White {
            io.maximum()
        } else {
            1
        };
        if target > maximum || expected > maximum {
            return Err(UNAVAILABLE);
        }
        let old = io.read(field);
        if old == Some(target) {
            return Ok(());
        }
        if old != Some(expected) {
            return Err("键盘状态已变化，请重新打开应用确认");
        }
        if !io.set(field, target) || io.read(field) != Some(target) {
            // A timed-out mailbox may still finish. Never enqueue a second write.
            self.keyboard_blocked[block] = true;
            return Err("键盘写入未确认，已暂停本次会话的该项控制");
        }
        Ok(())
    }
}
impl HardwareCore {
    #[cfg(test)]
    pub fn assemble_panel(
        lease: OperationLease,
        owner: HardwareAdapter,
        base: Snapshot,
        store: Store,
        startup: Option<LoginTask>,
        keyboard: Option<Box<dyn KeyboardChannel>>,
    ) -> Result<Self, AssemblyError> {
        Self::assemble_channels(lease, owner, base, store, startup, keyboard, None, None)
    }

    pub fn assemble_channels(
        lease: OperationLease,
        mut owner: HardwareAdapter,
        mut base: Snapshot,
        mut store: Store,
        startup: Option<LoginTask>,
        keyboard: Option<Box<dyn KeyboardChannel>>,
        channel: Option<Box<dyn PanelChannel>>,
        windows: Option<WindowsPanel>,
    ) -> Result<Self, AssemblyError> {
        owner.owner.with_lease(|_| Ok(()))?;
        base.declarative = true;
        base.hardware = openme_protocol::HardwareControl::Unavailable;
        base.toggle_caps[5] = true;
        load_settings(&mut base, &mut store, &startup)?;
        if channel.as_ref().is_some_and(|ch| !ch.family().wmi()) {
            base.options.restore_mode = false;
            base.options.battery_performance = false;
        }
        let restore = windows.is_some()
            && store
                .committed()
                .is_some_and(|x| restore_enabled(x.filter, x.options.restore_filter));
        let mut driver = Declared {
            windows,
            store,
            startup,
            keyboard,
            channel,
            keyboard_blocked: [false; 2],
            observed: None,
            mode_blocked: false,
            blocked: [false; 4],
            touchpad_blocked: false,
            allow_dc: base.options.battery_performance,
        };
        let mut facts = Facts {
            battery: Battery::Unsupported,
            ..Default::default()
        };
        if let Some(io) = driver.channel.as_ref() {
            let family = io.family();
            base.panel_route = Some(family);
            base.hardware = HardwareControl::Active;
            base.profile = if family.integrated() { 2 } else { 0 };
            owner.while_owned(|| driver.inspect(&mut base))?;
            facts.lights = Some(base.lighting);
        } else {
            facts.lights = owner.while_owned(|| {
                Ok(driver
                    .keyboard
                    .as_deref()
                    .and_then(|k| discover([false; 2], &mut base, k)))
            })?;
        }
        let mut s = project(&base, facts)?;
        if restore {
            let status = owner.while_owned(|| Ok(driver.color(Some(*s.prefs.color.active()))))?;
            s.prefs.filter = status.applied(true);
            s.color_status = if s.prefs.filter {
                status
            } else {
                openme_model::ColorStatus {
                    matrix: openme_model::ColorStage::Unconfirmed,
                    gamma: openme_model::ColorStage::Off,
                }
            };
        }
        if s.panel_route == Some(PanelRoute::T140) && s.options.restore_mode {
            owner.while_owned(|| {
                driver.restore_t140(&mut s);
                Ok(())
            })?;
        }
        owner.while_owned(|| {
            driver.store.start_dc_policy(&s);
            Ok(())
        })?;
        owner.bind_driver(Box::new(driver), facts.battery, facts.limits)?;
        Ok(Self::new(lease, s, owner)?)
    }
}

const UNAVAILABLE: &str = "当前仅支持面板功能";
impl Driver for Declared {
    fn panel_action(
        &mut self,
        action: PanelAction,
        expected: PanelMux,
    ) -> Checked<Option<PanelMux>> {
        use PanelAction::*;
        let io = self.channel.as_mut().ok_or(UNAVAILABLE)?;
        if io.family() != PanelRoute::Mrid6 || !action.valid() {
            return Err(UNAVAILABLE);
        }
        io.drain();
        if !io.valid() {
            return Err(UNAVAILABLE);
        }
        let slot = match action {
            Cooling(_) => 0,
            FnLock(_) => 1,
            SetMux(_) | ReadMux => 2,
            _ => 3,
        };
        if self.blocked[slot] && action != ReadMux {
            return Err("上次写入未确认，本次会话不再发送");
        }
        if action.mux() {
            let current = io.mux();
            if !io.valid() {
                return Err(UNAVAILABLE);
            }
            if action == ReadMux {
                return Ok(Some(current));
            }
            if current != expected || current.selected_discrete.is_none() {
                return Err("显卡设置已变化，请重新读取");
            }
            if let SetMux(target) = action {
                if current.selected_discrete == Some(target) {
                    return Ok(Some(current));
                }
                if io.send(action) && io.valid() {
                    let after = io.mux();
                    if after.selected_discrete == Some(target) && io.valid() {
                        return Ok(Some(after));
                    }
                }
            }
        } else if io.send(action) && io.valid() {
            return Ok(None);
        }
        self.blocked[slot] = true;
        Err(crate::control::MANUAL)
    }
    fn control_ready(&self, active: bool) -> Checked<bool> {
        self.channel.as_ref().ok_or(UNAVAILABLE)?;
        let Some(w) = self.windows.as_ref() else {
            return Ok(false);
        };
        if (w.busy)() {
            return Err("设备操作尚未完成，请稍后再试");
        }
        if !w.color.settled() {
            return Err("屏幕色彩还原未确认，请先检查滤镜");
        }
        if active && w.color.active() {
            return Err("滤镜正在使用，请先释放接管再重新读取");
        }
        Ok(w.color.active())
    }
    fn color(&mut self, values: Option<[i32; 7]>) -> openme_model::ColorStatus {
        self.windows
            .as_mut()
            .map(|w| w.color.apply(values))
            .unwrap_or(openme_model::ColorStatus {
                matrix: openme_model::ColorStage::Unavailable,
                gamma: openme_model::ColorStage::Unavailable,
            })
    }
    fn invalidate_color(&mut self) {
        if let Some(w) = &mut self.windows {
            w.icc.invalidate();
            w.color.invalidate();
        }
    }
    fn icc_ready(&self, cmd: &Command) -> bool {
        self.windows.as_ref().is_some_and(|w| w.icc.ready(cmd))
    }
    fn icc(&mut self, cmd: &Command) -> IccResult {
        self.windows
            .as_mut()
            .ok_or(openme_protocol::IccReason::Unsupported)?
            .icc
            .execute(cmd)
    }
    fn plans(
        &mut self,
        op: &openme_protocol::PowerCommand,
        _: bool,
    ) -> Checked<openme_protocol::PowerSnapshot> {
        let os = &*self.windows.as_ref().ok_or(UNAVAILABLE)?.switches;
        if matches!(op, openme_protocol::PowerCommand::ReadPower) {
            return Ok(quick::read_power(os, false));
        }
        quick::plans(os, op, false)
    }
    fn sleep_policy(
        &mut self,
        op: &openme_protocol::PowerCommand,
        base: &openme_protocol::PowerSnapshot,
    ) -> SleepResult {
        let os = &*self.windows.as_ref().ok_or(SleepError::Rejected)?.switches;
        sleep::apply(os, op, base)
    }
    fn relinquish(&mut self) {
        self.store.dc_released = true;
        if let Some(w) = &mut self.windows {
            w.rates.clear_policy();
            w.icc.invalidate();
        }
        self.observed = None;
        if let Some(c) = self.channel.as_mut() {
            c.drain();
        }
    }
    fn commit_control(&mut self, _: &Snapshot) -> Option<crate::projection::Limits> {
        self.store.dc_released = false;
        None
    }
    fn observe_control(&mut self, s: &mut Snapshot) -> Checked<()> {
        self.inspect(s)
    }
    fn control(&mut self, index: usize, _: bool) -> Checked<Option<&'static str>> {
        self.switch_mode(index, ModeRequest::Manual)?;
        Ok(None)
    }
    fn unplug_protect(&mut self) -> Checked<bool> {
        if self.observed != Some(2) || self.allow_dc {
            return Ok(false);
        }
        self.switch_mode(1, ModeRequest::Unplug)?;
        Ok(true)
    }
    fn observe(&mut self, _: &Snapshot, f: Demand) -> BoardValues {
        self.channel
            .as_mut()
            .map(|c| c.observe(f))
            .unwrap_or_default()
    }
    fn storage(
        &mut self,
        op: openme_protocol::wire::StorageOp,
    ) -> openme_protocol::wire::StorageState {
        self.store.manage(op)
    }
    fn native_plugins(
        &mut self,
        op: openme_protocol::wire::NativePluginOp,
    ) -> openme_protocol::wire::NativePluginState {
        self.store.native_plugins(op)
    }
    fn white(&mut self, expected: u8, target: u8) -> Checked<()> {
        self.change(KeyboardField::White, expected, target)
    }
    fn quick(&mut self, i: usize, old: bool) -> Checked<()> {
        if i == 2 {
            return self.change(KeyboardField::FnLock, old as u8, (!old) as u8);
        }
        let c = self.channel.as_mut().ok_or(UNAVAILABLE)?;
        if i == 3 {
            return c.set_camera(old);
        }
        if i == 0 && !c.family().bld() {
            return Err(UNAVAILABLE);
        }
        if i == 8 {
            return (!old && c.set(8, true))
                .then_some(())
                .ok_or("息屏请求未确认");
        }
        if !matches!(i, 0 | 1 | 4 | 7) || i == 0 && (!c.family().bld() || self.touchpad_blocked) {
            return Err(UNAVAILABLE);
        }
        if i == 0 {
            c.drain();
        }
        if (i != 0 || c.valid())
            && c.state(i) == Some(old)
            && c.set(i, !old)
            && c.state(i) == Some(!old)
            && (i != 0 || c.valid())
        {
            return Ok(());
        }
        if i == 0 {
            self.touchpad_blocked = true;
            return Err("触控板未确认，本次会话已停用该通道");
        }
        Err("开关状态变化或回读未确认")
    }
    fn dc_notice(&self) -> Option<&'static str> {
        self.store.dc_notice
    }
    fn save(&mut self, cmd: &Command, s: &Snapshot) -> Save {
        if s.panel_route == Some(PanelRoute::T140) {
            match cmd {
                Command::Preference(openme_protocol::Preference::RestoreMode)
                    if !s.options.restore_mode =>
                {
                    return self.store.persist(cmd, s)
                }
                Command::Preference(openme_protocol::Preference::RestoreMode)
                | Command::Mode(0..=2)
                    if s.options.restore_mode =>
                {
                    return self.save_t140(s)
                }
                _ => {}
            }
        }
        if s.panel_route.is_some_and(PanelRoute::wmi)
            && matches!(
                cmd,
                Command::Preference(openme_protocol::Preference::BatteryPerformance)
            )
        {
            let result = self.store.persist(cmd, s);
            if result == Save::Saved {
                self.allow_dc = s.options.battery_performance;
            }
            return result;
        }
        if !s.declarative || !(cmd.panel_command() || self.windows.is_some() && cmd.windows_panel())
        {
            return Save::Blocked;
        }
        if matches!(
            cmd,
            Command::Preference(openme_protocol::Preference::Startup)
        ) {
            return save_login(&self.startup, s.options.startup);
        }
        self.store.persist(cmd, s)
    }
    fn ready(&self) -> bool {
        self.windows.is_some()
    }
    fn brightness(&mut self, level: Option<u8>) -> Brightness {
        self.windows
            .as_ref()
            .map(|w| (w.brightness)(level))
            .unwrap_or(Brightness::Unavailable)
    }
    fn prepare(&mut self, _: Cpu, _: Option<Gpu>, _: &[u8; 96], _: bool) -> Checked<()> {
        Err(UNAVAILABLE)
    }
    fn verify(&mut self, _: Cpu, _: Option<Gpu>, _: &[u8; 96]) -> Checked<()> {
        Err(UNAVAILABLE)
    }
    fn mode(&mut self, _: HardwarePowerMode) -> bool {
        false
    }
    fn read_mode(&mut self) -> Option<HardwarePowerMode> {
        None
    }
    fn sync_charge(&mut self) -> (Battery, Option<u8>) {
        (Battery::Unsupported, None)
    }
    fn battery(&mut self, _: BatteryHealthMode) -> ChargeResult {
        ChargeResult::Denied
    }
    fn route(&mut self, _: bool) -> Option<Route> {
        None
    }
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
        Err(UNAVAILABLE)
    }
    fn gpu(&mut self, _: Gpu) -> Checked<Gpu> {
        Err(UNAVAILABLE)
    }
    fn fans(&mut self, _: &[u8; 96], _: bool) -> Checked<[u8; 96]> {
        Err(UNAVAILABLE)
    }
    fn panel(&mut self) -> Option<Panel> {
        let w = self.windows.as_mut()?;
        if (w.busy)() {
            return None;
        }
        w.rates.panel()
    }
    fn refresh(&mut self, p: &Panel, hz: u32) -> Checked<bool> {
        let w = self.windows.as_mut().ok_or(UNAVAILABLE)?;
        if (w.busy)() {
            return Ok(false);
        }
        w.rates.change(p, hz)
    }
    fn keep(&mut self, p: &Panel, due: std::time::Instant) -> Commit {
        let Some(w) = self.windows.as_mut() else {
            return Commit::Unconfirmed;
        };
        if (w.busy)() {
            return Commit::Unconfirmed;
        }
        w.rates.keep(p, due)
    }
    fn evaluate(&mut self, low: bool) -> Checked<openme_core_domain::DisplayUpdate> {
        let w = self.windows.as_mut().ok_or(UNAVAILABLE)?;
        if (w.busy)() {
            return Err("显示操作尚未完成");
        }
        w.rates.evaluate(low)
    }
}

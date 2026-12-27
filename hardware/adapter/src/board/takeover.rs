//! Session handoff never re-enters assembly or its startup recovery paths.
use super::*;
use openme_protocol::ChargeState;

impl Physical {
    pub(super) fn check_control(&self, active: bool) -> Checked<bool> {
        let color = &self.platform.color;
        if self.display_busy() || self.gate.watch.is_some() {
            return Err("设备操作尚未完成，请稍后再试");
        }
        if self.clocks.get().is_some_and(|o| !o.confirmed)
            || self.owned_gpu.get().is_some_and(|o| !o.settled())
            || self.restoring.is_some()
            || self.reset.is_some()
        {
            return Err("显卡或频偏恢复尚未确认，暂时无法释放");
        }
        if !color.settled() {
            return Err("屏幕色彩还原未确认，请先检查滤镜");
        }
        if active && color.active() {
            return Err("滤镜正在使用，请先释放接管再重新读取");
        }
        Ok(color.active())
    }
    pub(super) fn drop_control(&mut self) {
        self.clocks.set(None);
        self.owned_gpu.set(None);
        self.discard_tuning();
        self.platform.rates.clear_policy();
        self.platform.icc.invalidate();
        self.platform.initial_mode = None;
        self.gate = Default::default();
    }
    fn read_limit(&self, s: &mut Snapshot) {
        let p = &self.platform;
        let route = family::classify(&p.identity, p.control, p.charge_nvram, self.native_switch());
        let raw = self.charge_bytes();
        let support = observed([0x078e]).map(|v| v[0]).filter(|v| *v != 255);
        let (cap, percent) = charge_observation(
            p.control,
            p.charge_nvram.unwrap_or_default(),
            route == Battery::Confirmed,
            raw,
            support,
            self.store
                .has_battery_limit(&p.device_key, [p.control[2], p.control[3]]),
        );
        s.percent = percent;
        s.charge = ChargeState {
            route: if route == Battery::Confirmed {
                cap
            } else {
                route
            },
            support6_bit3: support.map(|v| (v & 8 != 0).into()).unwrap_or_default(),
            nvram_modern: s.charge.nvram_modern,
            reached: raw
                .filter(|_| percent.is_some())
                .map(|v| (v[0] & 128 != 0).into())
                .unwrap_or_default(),
            ..Default::default()
        };
    }
    fn observe_owners(&self, s: &mut Snapshot) {
        let p = &self.platform;
        if !self.gpu_power_platform() {
            return;
        }
        if s.mode == 3 && !s.mode_pending {
            let owner = self
                .store
                .factory_mode(&p.device_key, p.control)
                .and_then(|(_, _, row)| row)
                .and_then(|r| r.owner);
            if let (Some(o), Some((id, _)), Some(image)) =
                (owner, (p.device_state)(), quick::observed_gpu_image())
            {
                if o.matches(id, image)
                    && self.gpu_device(id, true)
                    && quick::observed_gpu_image() == Some(image)
                {
                    self.owned_gpu.set(Some(o));
                }
            }
        }
        if s.tuning_access().discrete && s.switching.status.confirmed() {
            self.inspect_clocks(s, false);
        }
    }
    pub(super) fn reread_control(&mut self, s: &mut Snapshot) -> Checked<()> {
        if !self.native_switch() {
            return Err("设备身份或控制字已变化");
        }
        let ac = (self.platform.ac_online)().ok_or("当前供电状态无法确认")?;
        let supply = observed([0x07cc])
            .filter(|v| v[0] != 255)
            .ok_or("设备供电状态未知")?;
        if charge::external_power(supply[0]) != ac {
            return Err("系统与设备供电读数不一致");
        }
        let mode = (self.platform.observe_mode)(
            &self.platform.identity,
            self.platform.control,
            self.native_modes || self.platform.family_presets,
        )?;
        (s.mode, s.mode_pending) = mode;
        let mut power = quick::read_power(
            &*self.platform.switches,
            s.power.supply[2].enabled == Some(true),
        );
        supply::refresh(self, &mut power);
        power.supply[2..4].clone_from_slice(&s.power.supply[2..4]);
        s.power = power;
        for i in [0, 1, 2, 3, 4, 6, 7] {
            let v = self.read_switch(i);
            s.toggle_caps[i] = v.is_some() && !(i == 6 && s.mode_unknown());
            s.toggles[i] = v.unwrap_or(false);
        }
        if s.lighting.white() {
            observed([ec::ADDR_BACKLIGHT_WHITE])
                .filter(|_| (self.platform.no_ite)())
                .and_then(|[raw]| control::rgb::project_white(s, raw))
                .ok_or("白光背光读取未确认")?;
        }
        if self.platform.single_zone {
            if !(self.platform.no_ite)() {
                return Err("键盘连接方式已变化");
            }
            observed(control::rgb::KEYS)
                .and_then(control::rgb::Image::decode)
                .ok_or("键盘灯光读取未确认")?
                .project(s);
        }
        self.read_limit(s);
        s.refresh = 0;
        s.rates.clear();
        s.display = openme_protocol::PANEL.into();
        if let Some(panel) = self.platform.rates.panel() {
            s.refresh = panel.observed_hz();
            s.rates = panel.choices();
            s.display = panel.name;
        }
        s.brightness = (self.platform.observe_brightness)()?;
        self.platform.standard_modes = self.native_modes && !s.mode_unknown();
        self.platform.standard_tuning = self.native_tuning && !s.mode_unknown();
        self.observe_owners(s);
        if (self.platform.ac_online)() != Some(ac)
            || observed([0x07cc]) != Some(supply)
            || (self.platform.observe_mode)(
                &self.platform.identity,
                self.platform.control,
                self.native_modes || self.platform.family_presets,
            )? != mode
            || !self.native_switch()
            || !s.valid()
        {
            return Err("设备状态已变化，接管未确认");
        }
        self.gate.state = s.charge;
        Ok(())
    }
}

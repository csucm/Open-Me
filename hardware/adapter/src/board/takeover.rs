//! Session handoff never re-enters assembly or its startup recovery paths.
use super::*;
use openme_protocol::ChargeState;

/// A legacy observation has no reader, factory profiles or write permissions.
pub struct LegacyObservation {
    pub raw: Option<ModeEvidence>,
    pub short: Option<[u8; 2]>,
    pub mode: usize,
    pub limits: Option<[u8; 9]>,
    pub conflict_table: Option<[u8; 96]>,
}
pub(super) enum Pending {
    Verified(FactoryRefresh),
    Legacy {
        limits: Option<[u8; 9]>,
        conflict: Option<openme_protocol::diagnostics::UnrecognizedMode>,
    },
}
impl LegacyObservation {
    fn confirm(self, next: Self) -> Checked<Pending> {
        use openme_protocol::diagnostics::{ModeOrigin, UnrecognizedMode};
        if self.mode != next.mode
            || self.raw != next.raw
            || self.short != next.short
            || self.raw.is_some() == self.short.is_some()
        {
            return Err("性能档读数不稳定");
        }
        let conflict = self
            .raw
            .filter(|_| self.mode == openme_model::MODE_UNKNOWN)
            .map(|raw| {
                let table = self
                    .conflict_table
                    .filter(|t| Some(*t) == next.conflict_table);
                UnrecognizedMode::capture(
                    ModeOrigin::Reacquire,
                    raw.0,
                    next.raw.map(|v| v.0),
                    table.as_ref(),
                )
            });
        Ok(Pending::Legacy {
            limits: self.limits.filter(|v| Some(*v) == next.limits),
            conflict,
        })
    }
}
pub(crate) fn project_legacy(s: &mut Snapshot, mode: usize) {
    s.mode = mode;
    s.mode_pending = s.mode_unknown();
    s.native_modes = false;
    s.custom_slot = false;
    let prior = s.book.clone();
    s.book.project_turbo(None, Some(&prior));
}

impl Physical {
    pub(super) fn check_control(&self, active: bool) -> Checked<bool> {
        let color = &self.platform.color;
        if self.display_busy() || self.gate.watch.is_some() || self.platform.turbo.busy() {
            return Err("设备操作尚未完成，请稍后再试");
        }
        if self.clocks.get().is_some_and(|o| !o.confirmed)
            || self.owned_gpu.get().is_some_and(|o| !o.settled())
            || self.restoring.is_some()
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
        self.platform.turbo.reset();
        self.pending_factory = None;
        self.clocks.set(None);
        self.owned_gpu.set(None);
        self.discard_tuning();
        self.platform.rates.clear_policy();
        self.platform.icc.invalidate();
        self.platform.initial_mode = None;
        let mut trace = self.platform.trace.borrow_mut();
        self.cpu_probe.reset(&mut trace);
        trace.battery = Default::default();
        trace.reacquire_charge = None;
        trace.reacquire_admission = None;
        trace.reacquire_support6 = None;
        trace.reacquire_mode = None;
        trace.last_mode_check = None;
        trace.capabilities = Default::default();
        trace.tuning = Default::default();
        trace.last_gpu = None;
        self.gate = Default::default();
    }
    fn read_limit(&self, s: &mut Snapshot) {
        let p = &self.platform;
        let route = family::classify(&p.identity, p.control, p.charge_nvram, self.native_switch());
        let raw = self.charge_bytes();
        let support_raw = observed([0x078e]).map(|v| v[0]);
        let support = support_raw.filter(|v| *v != 255);
        let mut trace = p.trace.borrow_mut();
        trace.reacquire_charge = Some(charge::diagnostic(raw));
        trace.reacquire_support6 = support_raw;
        let (cap, percent, admission) = charge_observation(
            p.control,
            p.charge_nvram.unwrap_or_default(),
            route == Battery::Confirmed,
            raw,
            support_raw,
        );
        trace.reacquire_admission = Some(admission);
        trace.capabilities.battery_charge = admission.eligibility();
        s.percent = percent;
        s.charge = ChargeState {
            phase: ChargeState::initial_phase(admission),
            route: if route == Battery::Confirmed {
                cap
            } else {
                route
            },
            support6_bit3: support.map(|v| (v & 8 != 0).into()).unwrap_or_default(),
            nvram_modern: s.charge.nvram_modern,
            reached: raw
                .filter(|_| percent.is_some())
                .map(|v| (v.up & 128 != 0).into())
                .unwrap_or_default(),
            ..Default::default()
        };
    }
    pub(super) fn observe_owners(&self, s: &mut Snapshot, inspect: bool) {
        let p = &self.platform;
        if !self.gpu_power_platform() {
            return;
        }
        if s.mode == 3 && !s.mode_pending {
            let owner = self
                .store
                .factory_mode(&p.device_key, p.control)
                .and_then(|(_, _, row)| row)
                .and_then(|r| r.releasable_gpu());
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
        if inspect && s.tuning_access().discrete && s.switching.status.confirmed() {
            self.inspect_clocks(s, false);
        }
    }
    pub(super) fn reread_control(&mut self, s: &mut Snapshot) -> Checked<()> {
        let eligible = self.platform.refresh_factory.is_some();
        if !self.same() || (eligible && !self.native_switch()) {
            return Err("设备身份或控制字已变化");
        }
        let ac = (self.platform.ac_online)().ok_or("当前供电状态无法确认")?;
        let supply = observed([0x07cc])
            .filter(|v| v[0] != 255)
            .ok_or("设备供电状态未知")?;
        if !supply::consistent(ac, supply[0]) {
            return Err("系统与设备供电读数不一致");
        }
        // Eligibility is fixed at startup. A failed modern read never falls
        // through to a less restrictive observation path.
        // The engine relinquishes before observation and again on every
        // failure, so a provisional probe cannot survive a failed takeover.
        self.platform.turbo.reset();
        self.probe_turbo();
        let refresh = self
            .platform
            .refresh_factory
            .map(|read| read(&self.platform, &self.store))
            .transpose()?;
        let mut legacy = None;
        if let Some(r) = &refresh {
            s.fans = r.fans;
            s.native_modes = eligible && r.modes;
            s.custom_slot = s.native_modes && r.mode.custom_slot();
            s.mode = r
                .mode
                .startup(s.native_modes)
                .unwrap_or(openme_model::MODE_UNKNOWN);
            s.mode_pending = s.mode_unknown();
            let turbo = r
                .limits
                .turbo
                .filter(|_| s.custom_slot && !s.mode_unknown());
            let prior = s.book.clone();
            s.book.project_turbo(turbo, Some(&prior));
        } else {
            let sample = (self.platform.observe_legacy)(&self.platform)?;
            project_legacy(s, sample.mode);
            legacy = Some(sample);
        }
        if !s.book.valid() {
            return Err("调校方案与新读数不兼容");
        }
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
        if refresh.is_some() && !s.mode_unknown() {
            self.observe_owners(s, true);
        }
        let changed = "设备状态已变化，接管未确认";
        let pending = if let Some(mut r) = refresh {
            if r.mode
                .startup(s.native_modes)
                .unwrap_or(openme_model::MODE_UNKNOWN)
                != s.mode
            {
                return Err(changed);
            }
            if let Some(image) = r.image {
                let latest = (self.platform.capture)(&self.platform, Some(image.mode))
                    .filter(|i| i.follows(&image))
                    .ok_or(changed)?;
                r.mode = latest.mode;
                r.image = Some(latest);
            } else {
                r.mode = (self.platform.current_mode)()
                    .filter(|m| m.follows(r.mode))
                    .ok_or(changed)?;
                if let Some(power) = r.power {
                    if observed([
                        ec::ADDR_OFFICE_PL1,
                        ec::ADDR_OFFICE_PL2,
                        ec::ADDR_OFFICE_PL4,
                        ec::ADDR_BALANCE_PL1,
                        ec::ADDR_BALANCE_PL2,
                        ec::ADDR_BALANCE_PL4,
                        ec::ADDR_TURBO_PL1,
                        ec::ADDR_TURBO_PL2,
                        ec::ADDR_TURBO_PL4,
                    ]) != Some(power)
                    {
                        return Err(changed);
                    }
                }
            }
            Pending::Verified(r)
        } else {
            legacy
                .ok_or(changed)?
                .confirm((self.platform.observe_legacy)(&self.platform)?)?
        };
        if (self.platform.ac_online)() != Some(ac)
            || observed([0x07cc]) != Some(supply)
            || !self.same()
            || (eligible && !self.native_switch())
            || !s.valid()
        {
            return Err(changed);
        }
        self.read_turbo(s);
        self.pending_factory = Some(pending);
        Ok(())
    }
    /// The engine has validated the complete control receipt, including user
    /// preferences. Pending observations are discarded on any earlier failure.
    pub(super) fn commit_factory(&mut self, s: &Snapshot) -> Option<crate::projection::Limits> {
        let r = match self.pending_factory.take()? {
            Pending::Verified(r) => r,
            Pending::Legacy { limits, conflict } => {
                self.gate.state = s.charge;
                let p = &mut self.platform;
                p.native_modes = false;
                p.firmware_fans = false;
                p.tgp = None;
                p.unrecognized.replace(conflict);
                if let Some(raw) = limits {
                    let report = self.store.factory_report(
                        &p.device_key,
                        p.control,
                        raw,
                        None,
                        p.diagnostic.borrow().as_ref(),
                    );
                    p.diagnostic.replace(report);
                } else if let Some(report) = p.diagnostic.borrow_mut().as_mut() {
                    report.mark_cached();
                }
                return Some(Default::default());
            }
        };
        (self.platform.refresh_gpu_fans)(&self.store, r.fans);
        self.platform.native_modes = s.native_modes && !s.mode_unknown();
        use openme_protocol::diagnostics::Eligibility as E;
        self.platform.trace.borrow_mut().capabilities.preset_mode = if s.mode_unknown() {
            E::Conflict
        } else {
            E::Eligible
        };
        self.platform.trace.borrow_mut().reacquire_mode = Some(r.mode.0);
        self.platform.dual_fans = r.fans == openme_protocol::FanTopology::Dual;
        self.platform.firmware_fans = r.firmware_fans;
        self.platform.tgp = r.limits.tgp;
        self.platform.read_tuning = r.reader;
        self.gate.state = s.charge;
        // Publish only after both the complete re-read and the client-visible
        // projection have passed. Unknown bytes never reach remember_curve.
        use openme_protocol::diagnostics::{ModeOrigin, UnrecognizedMode};
        if s.mode_unknown() {
            let p = &self.platform;
            let raw = r.mode.0;
            p.unrecognized.replace(Some(UnrecognizedMode::capture(
                ModeOrigin::Reacquire,
                raw,
                Some(raw),
                r.image.as_ref().map(|i| &i.table),
            )));
        } else {
            self.platform.unrecognized.replace(None);
        }
        if let Some(image) = r.image.filter(|_| !s.mode_unknown()) {
            self.record_factory(image);
        } else {
            let p = &self.platform;
            let report = r.power.and_then(|v| {
                self.store.factory_report(
                    &p.device_key,
                    p.control,
                    v,
                    None,
                    p.diagnostic.borrow().as_ref(),
                )
            });
            p.diagnostic.replace(report);
        }
        Some(r.limits)
    }
}

#[test]
fn r27_legacy_handoff_does_not_require_ram_or_promote_flags() {
    let short = || LegacyObservation {
        raw: None,
        short: Some([0, 0]),
        mode: 1,
        limits: None,
        conflict_table: None,
    };
    assert!(matches!(
        short().confirm(short()),
        Ok(Pending::Legacy {
            limits: None,
            conflict: None
        })
    ));
    assert!(short()
        .confirm(LegacyObservation {
            short: Some([1, 0]),
            ..short()
        })
        .is_err());
    let raw = || LegacyObservation {
        mode: openme_model::MODE_UNKNOWN,
        raw: Some(ModeEvidence([1, 16, 16, 131, 0, 1, 64, 0, 4, 0, 0])),
        short: None,
        limits: Some([0, 0, 0, 20, 30, 40, 50, 60, 70]),
        conflict_table: Some([1; 96]),
    };
    assert!(raw().confirm(short()).is_err());
    let Ok(Pending::Legacy {
        limits: Some(_),
        conflict: Some(d),
    }) = raw().confirm(raw())
    else {
        panic!()
    };
    assert_eq!(d.table_hex, Some("01".repeat(96)));
    let Ok(Pending::Legacy {
        limits: None,
        conflict: Some(d),
    }) = raw().confirm(LegacyObservation {
        limits: None,
        conflict_table: None,
        ..raw()
    })
    else {
        panic!()
    };
    assert!(d.table_hex.is_none());
    let mut changed = raw();
    changed.raw.as_mut().unwrap().0[10] ^= 1;
    assert!(raw().confirm(changed).is_err());
}

use super::*;
use crate::{commands::Route, ownership, projection};
use openme_core_domain::SimHost;
use openrevo_core::hal::BatteryHealthMode;
use std::{cell::RefCell, rc::Rc};
use Outcome::*;

const KEY: OperationLease = OperationLease {
    generation: SessionGeneration(1),
    serial: 2,
};
#[derive(Default)]
struct Record {
    key_returns: usize,
    turbo_timeout: bool,
    turbo_save_failed: bool,
    charge_state: Option<ChargeState>,
    pending_clock: bool,
    refused_cooling: Option<bool>,
    retained: bool,
    unowned_custom: bool,
    reset_curve: bool,
    offsets_present: bool,
    discrete_reads: Vec<bool>,
    rgb: Option<Image>,
    writes: Vec<&'static str>,
    table: Option<[u8; 96]>,
}
struct TestDriver {
    disk: Option<crate::storage::Store>,
    log: Rc<RefCell<Record>>,
    fault: &'static str,
    mode: Option<HardwarePowerMode>,
    charge: u8,
    route: Route,
    running: Route,
    panel: Panel,
    light: Option<Light>,
}
impl TestDriver {
    fn mark(&self, op: &'static str) {
        self.log.borrow_mut().writes.push(op);
    }
}
impl Driver for TestDriver {
    fn turbo(
        &mut self,
        s: &mut Snapshot,
        target: Option<openme_model::TurboSubmode>,
        manual: bool,
    ) -> Option<&'static str> {
        self.mark(if target.is_some() { "turbo" } else { "sample" });
        assert_eq!(s.mode, 2);
        let log = self.log.borrow();
        if log.turbo_timeout {
            s.turbo_submode.active = None;
            s.turbo_submode.pending = true;
            return Some("timeout");
        }
        s.turbo_submode.active = target.or(Some(openme_model::TurboSubmode::High));
        s.turbo_submode.pending = false;
        if manual {
            if log.turbo_save_failed {
                return Some("子模式已生效，但偏好未保存");
            }
            s.turbo_submode.saved = target;
        }
        None
    }
    fn control_ready(&self, active: bool) -> Checked<bool> {
        if self.fault == "inflight" {
            return Err("操作尚未完成");
        }
        Ok(!active && matches!(self.fault, "filter" | "save" | "matrix"))
    }
    fn return_key(&mut self) {
        self.log.borrow_mut().key_returns += 1;
    }
    fn relinquish(&mut self) {
        self.mark("relinquish");
    }
    fn observe_control(&mut self, s: &mut Snapshot) -> Checked<()> {
        self.mark("observe");
        if self.fault == "r27-legacy" {
            crate::board::project_legacy(s, 1);
        }
        if self.fault == "r27" {
            s.native_modes = true;
            s.custom_slot = true;
            s.fans = FanTopology::Dual;
            s.book.project_turbo(Some([75, 85, 145]), None);
        }
        if self.fault == "identity" {
            return Err("身份不符");
        }
        s.mode = 1;
        s.mode_pending = false;
        s.brightness = 50;
        s.charge = ChargeState::for_route(s.charge.route);
        Ok(())
    }
    fn sleep_office(
        &mut self,
        s: &Snapshot,
        row: Option<&crate::storage::CustomRestore>,
    ) -> Checked<()> {
        assert_eq!(s.mode, 3);
        assert!(row.is_some());
        self.mark("office");
        Ok(())
    }
    fn wake_check(
        &mut self,
        s: &Snapshot,
        row: Option<&crate::storage::CustomRestore>,
    ) -> Checked<WakeCheck> {
        assert_eq!(s.mode, 3);
        assert!(row.is_some());
        Ok(WakeCheck::Custom {
            matched: self.log.borrow().retained,
        })
    }
    fn wake_curve_reset(&self) -> bool {
        self.log.borrow().reset_curve
    }
    fn wake_clocks(&mut self, pair: [i32; 2]) -> Checked<()> {
        assert_eq!(pair, [1, 5]);
        self.mark("offsets");
        Ok(())
    }
    fn owns_clocks(&self) -> bool {
        self.log.borrow().pending_clock
    }
    fn restore_clocks(&mut self, allow_wake: bool) -> Checked<()> {
        assert!(!allow_wake);
        let mut log = self.log.borrow_mut();
        if log.discrete_reads.is_empty() || self.fault == "q40-clock-blocked" {
            return Err("频偏恢复未确认");
        }
        log.writes.push("restore");
        log.pending_clock = false;
        Ok(())
    }
    fn icc_ready(&self, _: &Command) -> bool {
        self.fault != "stale-icc"
    }
    fn icc(&mut self, op: &Command) -> IccResult {
        self.mark("icc");
        let mut model = SimHost::isolated(0, KEY).unwrap().current().clone();
        let mut cat = simulated_icc(&mut model);
        cat.scope = IccScope::User;
        let mut status = model.icc_status;
        status.scope = IccScope::User;
        if let Command::SetAcm(enable) = op {
            status.acm.enabled = *enable;
            status.acm.mode = if *enable {
                ColorMode::Wcg
            } else {
                ColorMode::Sdr
            };
            return Ok((status, None));
        }
        if let Command::SelectIcc(id) = op {
            status.active_id = Some(*id);
            status.stage = IccStage::Applied;
            return Ok((status, None));
        }
        Ok((status, Some(cat)))
    }
    fn color(&mut self, v: Option<[i32; 7]>) -> openme_model::ColorStatus {
        use openme_model::{ColorStage::*, ColorStatus};
        self.mark("color");
        if self.fault == "matrix" {
            return ColorStatus {
                matrix: Unavailable,
                gamma: Unavailable,
            };
        }
        if v.is_some() {
            ColorStatus {
                matrix: Confirmed,
                gamma: Unavailable,
            }
        } else {
            ColorStatus::default()
        }
    }
    fn set_supply(&mut self, key: PolicyKey, enabled: bool) -> Option<bool> {
        self.mark(match key {
            PolicyKey::Usb => "usb",
            PolicyKey::Recovery => "recovery",
            _ => unreachable!(),
        });
        match self.fault {
            "supply-missing" => None,
            "supply-drift" => Some(!enabled),
            _ => Some(enabled),
        }
    }
    fn plans(&mut self, op: &PowerCommand, link: bool) -> Checked<PowerSnapshot> {
        let mut power = PowerSnapshot::system(
            Scheme::ALL.map(Scheme::plan).to_vec(),
            "balanced".into(),
            link,
        );
        if let PowerCommand::SelectPowerPlan { scheme, .. } = op {
            power.active_plan.clone_from(scheme);
        }
        Ok(power)
    }
    fn sleep_policy(&mut self, op: &PowerCommand, base: &PowerSnapshot) -> SleepResult {
        self.mark("sleep");
        if self.fault == "sleep-lost" {
            return Err(SleepError::Unknown);
        }
        if self.fault == "sleep-stale" {
            return Err(SleepError::Rejected);
        }
        let PowerCommand::SetPowerPolicy { key, enabled, .. } = *op else {
            unreachable!()
        };
        let mut p = base.clone();
        for t in &mut p.sleep {
            if t.supported && (key == t.key || key == PolicyKey::Master) {
                t.enabled = Some(enabled);
            }
        }
        Ok(p)
    }
    fn quick(&mut self, i: usize, _old: bool) -> Checked<()> {
        self.mark("switch");
        if self.fault == "switch" && i < 9 {
            Ok(())
        } else {
            Err("not confirmed")
        }
    }
    fn boost(&self) -> Option<bool> {
        Some(!self.log.borrow().reset_curve)
    }

    fn unlock(&mut self, _: GpuSwitch, _: bool) -> Save {
        self.mark("unlock");
        match self.fault {
            "unlock" => Save::Saved,
            "disk" => Save::Failed,
            _ => Save::Blocked,
        }
    }
    fn unplug_protect(&mut self) -> Checked<bool> {
        assert_eq!(self.fault, "q40-unknown");
        Ok(true)
    }
    fn apply_cpu_fans(
        &mut self,
        _: Cpu,
        _: Option<&[u8; 96]>,
        _: bool,
        _: CpuThermal,
        power: GpuPower,
        offsets: Option<[i32; 2]>,
    ) -> Result<ClockResult, TuningFailure> {
        if self.owns_clocks() {
            return Err(TuningFailure::ClockBlocked("频偏恢复未确认"));
        }
        if let Some(cooling_confirmed) = self.log.borrow().refused_cooling {
            return Err(TuningFailure::Protected {
                reason: "未确认本机风扇恢复依据",
                cooling_confirmed,
            });
        }
        self.mark("cpu-fans");
        match self.fault {
            "q40-ok" if power == GpuPower::Keep => Ok(ClockResult::Idle),
            "q40-gpu" if power == GpuPower::Dynamic(10).as_ranged() => {
                assert_eq!(offsets, None);
                Ok(ClockResult::Idle)
            }
            "q40-clock" | "q40-clock-dc" | "q40-clock-restore" | "q40-clock-lost" => {
                assert_eq!(power.as_ranged(), GpuPower::Super.as_ranged());
                assert_eq!(offsets, Some([1, 5]));
                Ok(match self.fault {
                    "q40-clock" | "q40-clock-dc" => ClockResult::Confirmed,
                    "q40-clock-restore" => ClockResult::Restored,
                    _ => ClockResult::Unconfirmed,
                })
            }
            "q40-unknown" => Err(TuningFailure::Unknown {
                cooling_confirmed: false,
                stage: TuningStage::Verify,
            }),
            _ => Err(TuningFailure::Rejected("invalid baseline")),
        }
    }
    fn stored_tuning(&self) -> Option<openme_core_domain::Settings> {
        self.disk.as_ref()?.committed()
    }
    fn read_tuning(
        &self,
        id: u64,
        discrete_allowed: bool,
        _epoch: u64,
        force: bool,
    ) -> Option<openme_protocol::TuningBaseline> {
        self.log.borrow_mut().discrete_reads.push(discrete_allowed);
        if self.fault.starts_with("q40") || self.fault == "editor" || self.fault == "save" {
            let mut t = TuningBaseline::simulated(id, Some([130, 130, 200]));
            let s = t.sample.as_mut().unwrap();
            use openme_model::baseline::LimitsSample;
            if self.fault.starts_with("q40") {
                s.supply = openme_model::baseline::Supply::AcWithAdapterBit;
                s.custom = LimitsSample::Uninitialized;
                s.custom_active = Some(false);
                s.isolated = Some(false);
                s.standard = true;
                s.thermal_verified = true;
                s.classic_turbo = true;
                s.keep_safe = true;
                if self.fault == "q40-gpu" || self.fault.starts_with("q40-clock") {
                    use openme_model::baseline::{GpuRange, GpuSample};
                    s.gpu_power_ready = true;
                    s.gpu = GpuSample::Awake(GpuRange {
                        floor: 115,
                        base_max: 115,
                        boost_max: 25,
                        configurable_base: false,
                        base: None,
                        boost: None,
                    });
                }
            }
            if self.fault == "q40-clock" || self.log.borrow().unowned_custom {
                t.clock_khz = Some([0, 0]);
            }
            if self.fault == "q40-clock-foreign" {
                t.clock_khz = Some([1000, 5000]);
            }
            if self.fault == "q40-clock-dc" {
                s.supply = openme_model::baseline::Supply::Battery;
                t.clock_khz = Some([0, 0]);
                // Match the resident reader: an automatic cache hit never
                // grants power or offset writes, even on an awake device.
                if !force {
                    s.gpu = openme_model::baseline::GpuSample::Cached(s.editor_gpu().unwrap());
                    s.gpu_power_ready = false;
                    t.clock_khz = None;
                }
            }
            if self.log.borrow().reset_curve {
                let prepared = self.log.borrow().writes.contains(&"ec");
                s.custom_active = Some(!prepared);
                s.classic_turbo = prepared;
                s.table_ready = prepared;
                s.tables = openme_model::baseline::Tables::ProfileOnly;
                s.forced = Some(false);
            }
            let unowned =
                self.log.borrow().unowned_custom && !self.log.borrow().writes.contains(&"ec");
            if self.log.borrow().retained || unowned {
                s.observed_mode = Some(3);
                s.bind_gpu_owner(!unowned);
                s.custom_active = Some(true);
                s.custom = LimitsSample::Observed([75, 75, 125]);
                s.classic_turbo = false;
                if self.log.borrow().offsets_present {
                    t.clock_managed = true;
                    t.clock_khz = Some([1000, 5000]);
                }
            }
            s.office = LimitsSample::Observed([45, 45, 100]);
            s.balance = LimitsSample::Observed([75, 75, 125]);
            return Some(t);
        }
        (self.fault == "verified").then(|| openme_protocol::TuningBaseline::simulated(id, None))
    }
    fn rgb(&mut self, target: Image, expected: Option<Image>, level_only: bool) -> Checked<Image> {
        let Some(before) = self.log.borrow().rgb else {
            return Err("not provisioned");
        };
        if expected.is_some_and(|v| v != before) {
            return Err("changed");
        }
        self.mark("rgb");
        self.log.borrow_mut().rgb = Some(target.resolved(before, level_only)?);
        Ok(before)
    }
    fn brightness(&mut self, write: Option<u8>) -> Brightness {
        if let Some(v) = write {
            self.mark("lcd");
            match self.fault {
                "lcd-step" => Brightness::Verified(65),
                "lcd-lost" => Brightness::Uncertain(None),
                "lcd-other" => Brightness::Uncertain(Some(8)),
                "lcd-read" => Brightness::Unavailable,
                "lcd-table" => Brightness::Rejected,
                _ => Brightness::Verified(v),
            }
        } else {
            Brightness::Verified(4)
        }
    }
    fn control(&mut self, index: usize, link: bool) -> Checked<Option<&'static str>> {
        if self.fault == "factory-unconfirmed" {
            self.mark("ec");
            return Err(crate::control::MANUAL);
        }
        if !self.fault.starts_with("q40-clock")
            && !matches!(self.fault, "verified" | "save-mode" | "q40-ok" | "q40-gpu")
        {
            return Err("未确证的机型，已禁止写入");
        }
        assert!(index < 3);
        self.mark("ec");
        if link {
            self.mark("overlay");
        }
        Ok(None)
    }

    fn ready(&self) -> bool {
        true
    }
    fn prepare(&mut self, _: Cpu, _: Option<Gpu>, _: &[u8; 96], _: bool) -> Checked<()> {
        Ok(())
    }
    fn verify(&mut self, _: Cpu, _: Option<Gpu>, _: &[u8; 96]) -> Checked<()> {
        if self.fault == "reset" {
            return Err("firmware reset");
        }
        Ok(())
    }
    fn mode(&mut self, m: HardwarePowerMode) -> bool {
        self.mark("mode");
        match self.fault {
            "panic" => panic!("injected"),
            "fail" => return false,
            "sent" => (),
            _ => self.mode = Some(m),
        }
        true
    }
    fn read_mode(&mut self) -> Option<HardwarePowerMode> {
        self.mode
    }
    fn sync_charge(&mut self) -> (Battery, Option<u8>) {
        (Battery::Confirmed, Some(self.charge))
    }
    fn charge_state(&self) -> Option<ChargeState> {
        self.log.borrow().charge_state
    }
    fn battery(&mut self, b: BatteryHealthMode) -> ChargeResult {
        if self.fault == "read" {
            return ChargeResult::Denied;
        }
        self.mark("battery");
        if self.fault == "sent" {
            return ChargeResult::Unconfirmed;
        }
        self.charge = match b {
            BatteryHealthMode::Station => 60,
            BatteryHealthMode::Balance => 80,
            BatteryHealthMode::LongLife => 100,
        };
        ChargeResult::Verified(self.charge)
    }
    fn observation(&mut self, cmd: &Command) -> Option<crate::commands::GpuRead> {
        let hot = GpuSwitch {
            writable: 7,
            paths: GpuSwitch::HYBRID,
            ..Default::default()
        };
        let hard = GpuSwitch {
            writable: 6,
            igpu_lock: IgpuLock::Hard,
            ..Default::default()
        };
        match (self.fault, cmd) {
            ("panel-only", Command::ReadGpu) => return Some(crate::commands::GpuRead::PanelOnly),
            ("running-only", Command::ReadGpu) => Some((
                self.running,
                self.running,
                GpuSwitch {
                    status: GpuStatus::RunningOnly,
                    ..Default::default()
                },
            )),
            ("hot-ok", Command::Gpu { target: 0, .. }) => {
                Some((Route::Integrated, Route::Integrated, hot))
            }
            ("hot-ok", Command::Gpu { target: 1, .. } | Command::ReadGpu) => {
                Some((Route::Hybrid, Route::Hybrid, hot))
            }
            ("stage-ok", Command::Gpu { target: 2, .. }) => {
                Some((Route::Discrete, Route::Hybrid, hard))
            }
            ("stage-ok", Command::Gpu { target: 1, .. } | Command::ReadGpu) => {
                Some((Route::Hybrid, Route::Hybrid, hard))
            }
            (_, Command::ReadGpu) => {
                Some((self.route(false)?, self.route(true)?, GpuSwitch::default()))
            }
            _ => None,
        }
        .map(|(a, b, c)| crate::commands::GpuRead::Routes(a, b, c))
    }
    fn route(&mut self, hot: bool) -> Option<Route> {
        match self.fault {
            "gpu-missing" => None,
            "gpu-stage" if !hot => Some(Route::Discrete),
            _ => Some(if hot { self.running } else { self.route }),
        }
    }
    fn select(&mut self, r: Route, hot: bool) -> bool {
        self.mark("switch");
        self.route = r;
        if hot && self.fault != "stale" {
            self.running = r;
        }
        true
    }
    fn light(&mut self, l: Light) -> bool {
        self.mark("light");
        self.light = Some(if self.fault == "sent" {
            Light::White(0)
        } else {
            l
        });
        true
    }
    fn read_light(&mut self, _: Light) -> Option<Light> {
        self.light
    }
    fn factory_table(&mut self) -> Option<[u8; 96]> {
        Some([7; 96])
    }
    fn cpu(&mut self, c: Cpu) -> Checked<Cpu> {
        self.mark("cpu");
        Ok(c)
    }
    fn gpu(&mut self, g: Gpu) -> Checked<Gpu> {
        self.mark("gpu");
        if self.fault == "partial" {
            Err("gpu failed")
        } else {
            Ok(g)
        }
    }
    fn fans(&mut self, t: &[u8; 96], _: bool) -> Checked<[u8; 96]> {
        self.mark("fans");
        self.log.borrow_mut().table = Some(*t);
        let mut read = *t;
        if self.fault == "fan" {
            read[95] ^= 1;
        }
        Ok(read)
    }
    fn evaluate(&mut self, _: bool) -> Checked<openme_core_domain::DisplayUpdate> {
        Ok(openme_core_domain::DisplayUpdate {
            rates: if self.fault == "new-rates" {
                vec![60, 144, 165]
            } else {
                vec![60, 165]
            },
            display: "lcd:1:BOE0A1F:2560:1600".into(),
            hz: 60,
            retry: None,
        })
    }
    fn panel(&mut self) -> Option<Panel> {
        let p = self.panel.clone();
        if self.fault == "swap" {
            self.panel.name.push('2');
        }
        Some(p)
    }
    fn keep(&mut self, _: &Panel, _: Instant) -> Commit {
        if self.fault == "no-save" {
            Commit::Unconfirmed
        } else {
            Commit::Saved
        }
    }
    fn refresh(&mut self, panel: &Panel, hz: u32) -> Checked<bool> {
        assert_eq!(panel.name, self.panel.name);
        if self.fault == "failed" && hz == 165 {
            return Ok(false);
        }
        self.mark("refresh");
        if self.fault != "lost-readback" || hz != 165 {
            self.panel.hz = hz;
        }
        Ok(true)
    }
    fn save(&mut self, cmd: &Command, state: &Snapshot) -> Save {
        if matches!(cmd, Command::ApplyCpuFans { .. }) {
            return match &self.disk {
                Some(store) => store.save_mode(
                    &"a".repeat(64),
                    [11, 0, 1, 2],
                    3,
                    crate::storage::CustomRestore::confirmed(cmd, state, None),
                ),
                None => Save::Saved,
            };
        }
        if let Some(store) = &mut self.disk {
            if let Command::Battery(n) = cmd {
                return store.save_limit(&"a".repeat(64), [161, 148], *n, false);
            }
            return store.persist(cmd, state);
        }
        self.mark("save");
        match self.fault {
            "save" | "save-mode" => Save::Failed,
            "blocked" => Save::Blocked,
            _ => Save::Saved,
        }
    }
}
fn fixture(
    profile: usize,
    fault: &'static str,
) -> (HardwareAdapter, Snapshot, Rc<RefCell<Record>>) {
    disk_fixture(profile, fault, None)
}
fn disk_fixture(
    profile: usize,
    fault: &'static str,
    disk: Option<crate::storage::Store>,
) -> (HardwareAdapter, Snapshot, Rc<RefCell<Record>>) {
    let s = SimHost::isolated(profile, KEY).unwrap().current().clone();
    let log = Rc::new(RefCell::new(Record::default()));
    let io = TestDriver {
        disk,
        log: log.clone(),
        fault,
        mode: None,
        charge: 80,
        route: Route::Hybrid,
        running: Route::Hybrid,
        panel: Panel {
            name: if fault == "no-save" || fault == "suspend" {
                "lcd:1:BOE0A1F:2560:1600"
            } else {
                "panel"
            }
            .into(),
            hz: s.refresh.into(),
            rates: vec![60, 165],
        },
        light: None,
    };
    let limits = Limits {
        turbo: s.book.turbo,
        ceilings: Some(s.book.ceilings),
        tgp: Some((115, 25)),
    };
    let mut engine = Engine::new(Box::new(io), Battery::Confirmed, limits);
    // Only the injected test driver can exercise next-stage write contracts.
    engine.candidate = false;
    let session = Some(engine);
    (
        HardwareAdapter {
            owner: ownership::simulated(),
            session,
        },
        s,
        log,
    )
}
#[test]
fn explicit_unlock_only_and_exact_receipt() {
    use openme_protocol::wire::Wire;
    let cmd = Command::SetIgpuUnlock(true);
    for profile in [0, 2] {
        let (mut a, mut s, log) = fixture(profile, "unlock");
        a.session.as_mut().unwrap().candidate = true;
        if profile == 0 {
            s.switching = GpuSwitch {
                writable: 6,
                igpu_lock: IgpuLock::Hard,
                ..Default::default()
            };
        }
        let mut core = openme_core_domain::Core::new(KEY, s.clone(), a).unwrap();
        let direct = || Wire::Request(request(&s, cmd.clone()));
        assert!(matches!(
            core.dispatch(KEY, WakeSequence(1), direct()).unwrap(),
            Wire::Receipt(Receipt {
                tuning: None,
                icc_catalog: None,
                outcome: Rejected,
                snapshot: None,
                ..
            })
        ));
        assert!(core.dispatch(KEY, WakeSequence(1), direct()).is_err());
        assert!(log.borrow().writes.is_empty());
    }
    for (fault, fans) in [
        ("disk", FanTopology::Dual),
        ("unlock", FanTopology::Dual),
        ("disk", FanTopology::Single),
        ("unlock", FanTopology::Single),
    ] {
        let (mut adapter, mut s, log) = fixture(0, fault);
        adapter.session.as_mut().unwrap().candidate = true;
        s.fans = fans;
        let mut denied = vec![s.clone()];
        s.switching = GpuSwitch {
            writable: 6,
            igpu_lock: IgpuLock::Hard,
            ..Default::default()
        };
        denied.push(s.clone());
        s.switching = GpuSwitch::soft(false, true);
        let mut running_only = s.clone();
        running_only.gpu = running_only.prefs.running_gpu;
        running_only.switching = GpuSwitch {
            epoch: 1,
            status: GpuStatus::RunningOnly,
            ..Default::default()
        };
        assert!(running_only.valid());
        denied.push(running_only);
        let mut unknown = s.clone();
        unknown.switching.status = GpuStatus::Unconfirmed;
        unknown.switching.epoch = 1;
        denied.push(unknown);
        for mut bad in denied {
            assert!(!cmd.candidate_for(&bad) && cmd.apply(&bad).is_err());
            assert_eq!(send(&mut adapter, &mut bad, cmd.clone()).outcome, Rejected);
        }
        assert!(log.borrow().writes.is_empty());
        assert!(cmd.candidate_for(&s));
        let mut core = openme_core_domain::Core::new(KEY, s.clone(), adapter).unwrap();
        let mut ui = Session::attach(
            &core.attached(Target::Full, WakeSequence(1)).unwrap(),
            KEY,
            SessionGeneration(0),
        )
        .unwrap();
        let forged = cmd.apply(&s).unwrap();
        assert!(ui
            .adopt(&Frame::new(KEY, forged).encode().unwrap())
            .is_err());
        assert!(s
            .gpu_evidence(Some((1, 1)), GpuSwitch::soft(true, true))
            .is_err());
        let req = Frame::<Request>::decode(&ui.request(cmd.clone()).unwrap(), KEY, 1 << 20)
            .unwrap()
            .payload;
        let receipt = core.execute(core.enqueue(KEY, req).unwrap()).unwrap();
        let ok = fault == "unlock";
        assert_eq!(
            receipt.outcome,
            if ok {
                ConfigurationSaved
            } else {
                ConfigurationSaveFailed
            }
        );
        ui.settle(&Frame::new(KEY, receipt).encode().unwrap())
            .unwrap();
        assert_eq!(ui.snapshot().switching.grants(), GpuSwitch::soft(ok, true));
        assert_eq!(ui.snapshot().switching.epoch, u64::from(ok));
        assert_eq!(ui.snapshot().fans, fans);
        assert_eq!(log.borrow().writes, ["unlock"]);
    }
}
fn request(s: &Snapshot, command: Command) -> Request {
    Request {
        revision: s.revision,
        request_id: RequestId(s.revision.0),
        command,
    }
}
fn send(a: &mut HardwareAdapter, s: &mut Snapshot, c: Command) -> Receipt {
    a.execute_at(request(s, c), s, Instant::now()).unwrap()
}

#[test]
fn r28_turbo_selection_is_one_lease_and_never_replays_a_late_result() {
    use openme_model::TurboSubmode::*;
    let (mut a, mut s, log) = fixture(0, "verified");
    a.session.as_mut().unwrap().candidate = true;
    let select = |s: &Snapshot, target| Command::TurboSubmode {
        target,
        expected: s.revision,
    };
    let first = select(&s, Silent);
    assert_eq!(send(&mut a, &mut s, first.clone()).outcome, Rejected);
    assert!(log.borrow().writes.is_empty());
    s.turbo_submode.supported = true;
    let before = s.clone();
    assert_eq!(
        send(&mut a, &mut s, first.clone()).outcome,
        ReadbackConfirmed
    );
    assert_eq!(
        (s.mode, s.turbo_submode.active, s.turbo_submode.saved),
        (2, Some(Silent), Some(Silent))
    );
    assert_eq!(
        log.borrow().writes.iter().filter(|&&op| op == "ec").count(),
        1
    );
    assert_eq!(
        log.borrow()
            .writes
            .iter()
            .filter(|&&op| op == "turbo")
            .count(),
        1
    );
    assert!(before.verify_turbo(&first, &s, ReadbackConfirmed).is_ok());
    let mut forged = s.clone();
    forged.brightness = if s.brightness == 50 { 60 } else { 50 };
    assert!(before
        .verify_turbo(&first, &forged, ReadbackConfirmed)
        .is_err());
    log.borrow_mut().writes.clear();
    assert_eq!(send(&mut a, &mut s, first).outcome, Rejected);
    assert!(log.borrow().writes.is_empty());
    log.borrow_mut().turbo_save_failed = true;
    let second = select(&s, High);
    let done = send(&mut a, &mut s, second);
    assert_eq!(done.outcome, ReadbackConfirmed);
    assert!(done.message.unwrap().contains("未保存"));
    assert_eq!(s.turbo_submode.active, Some(High));
    assert_eq!(s.turbo_submode.saved, Some(Silent));
    assert_eq!(log.borrow().writes, ["turbo"]);
}

#[test]
fn r28_different_tables_revoke_tuning_but_keep_manual_turbo_selection() {
    let (mut a, mut s, _) = fixture(0, "verified");
    a.session.as_mut().unwrap().candidate = true;
    s.turbo_submode.supported = true;
    s.turbo_submode.variant_changed = true;
    assert!(!Command::PrepareCustomTurbo.candidate_for(&s));
    assert!(Command::Mode(3).apply(&s).is_err());
    assert!(Command::ApplyTuning(Tuning::default()).apply(&s).is_err());
    assert_eq!(
        send(&mut a, &mut s, Command::Mode(2)).outcome,
        ReadbackConfirmed
    );
    let pick = Command::TurboSubmode {
        target: openme_model::TurboSubmode::Silent,
        expected: s.revision,
    };
    assert_eq!(send(&mut a, &mut s, pick).outcome, ReadbackConfirmed);
    assert!(s.turbo_submode.supported && s.turbo_submode.variant_changed);
    assert_eq!(
        s.turbo_submode.active,
        Some(openme_model::TurboSubmode::Silent)
    );
}

#[test]
fn r28_partial_turbo_commit_keeps_main_mode_and_never_confirms_preference() {
    use openme_model::TurboSubmode::*;
    let (mut a, mut s, log) = fixture(0, "verified");
    a.session.as_mut().unwrap().candidate = true;
    s.turbo_submode.supported = true;
    s.turbo_submode.saved = Some(High);
    log.borrow_mut().turbo_timeout = true;
    let before = s.clone();
    let cmd = Command::TurboSubmode {
        target: Silent,
        expected: s.revision,
    };
    assert_eq!(send(&mut a, &mut s, cmd.clone()).outcome, Unknown);
    assert_eq!(s.mode, 2);
    assert!(s.turbo_submode.pending && s.turbo_submode.active.is_none());
    assert_eq!(s.turbo_submode.saved, Some(High));
    assert!(!log.borrow().writes.contains(&"save"));
    assert!(before.verify_turbo(&cmd, &s, Unknown).is_ok());
    assert!(before.verify_turbo(&cmd, &s, ReadbackConfirmed).is_err());
    let retry = Command::TurboSubmode {
        target: Silent,
        expected: s.revision,
    };
    assert!(!retry.candidate_for(&s));
    assert_eq!(
        send(&mut a, &mut s, Command::Mode(1)).outcome,
        ReadbackConfirmed
    );
    assert_eq!(s.mode, 1);
}

#[test]
fn r28_preparation_reads_firmware_but_normal_entry_applies_explicit_preference() {
    use openme_model::TurboSubmode::*;
    for (cmd, active, event) in [
        (Command::PrepareCustomTurbo, High, "sample"),
        (Command::Mode(2), Silent, "turbo"),
    ] {
        let (mut a, mut s, log) = fixture(0, "verified");
        a.session.as_mut().unwrap().candidate = true;
        s.turbo_submode.supported = true;
        s.turbo_submode.saved = Some(Silent);
        assert_eq!(send(&mut a, &mut s, cmd).outcome, ReadbackConfirmed);
        assert!(log.borrow().writes.contains(&event));
        assert_eq!(s.turbo_submode.active, Some(active));
        assert_eq!(s.turbo_submode.saved, Some(Silent));
    }
}

#[test]
fn candidate_pages_reject_bad_keys_and_updates_without_losing_the_session() {
    use openme_protocol::wire::Wire;
    let (mut a, s, log) = fixture(0, "");
    a.session.as_mut().unwrap().candidate = true;
    let rev = s.revision;
    let mut core = openme_core_domain::Core::new(KEY, s, a).unwrap();
    let seq = WakeSequence(1);
    for kind in [
        PageKind::Diagnostics,
        PageKind::Update,
        PageKind::Tuning,
        PageKind::Plugins,
    ] {
        let p = PageRequest {
            lease: KEY,
            request_id: RequestId(core.last_id().0 + 1),
            page_generation: 1,
            base_revision: rev,
            kind,
            part: 0,
        };
        for invalid in [
            PageRequest { part: 42, ..p },
            PageRequest {
                page_generation: 2,
                ..p
            },
            PageRequest {
                lease: OperationLease { serial: 3, ..KEY },
                ..p
            },
        ] {
            assert!(core.dispatch(KEY, seq, Wire::PageRequest(invalid)).is_err());
        }
        let Wire::PageData(data) = core.dispatch(KEY, seq, Wire::PageRequest(p)).unwrap() else {
            panic!()
        };
        data.check(KEY, &p).unwrap();
        if kind == PageKind::Update {
            let PagePayload::Update(v) = data.payload else {
                panic!()
            };
            assert_eq!(
                v,
                UpdateView {
                    scenario: Scenario::Offline,
                    stage: Stage::Unavailable,
                    sources: [Origin::Unreadable; 2],
                    percent: 0
                }
            );
        }
        assert!(core.dispatch(KEY, seq, Wire::PageRequest(p)).is_err());
    }
    for command in [
        Command::Update(UpdateOp::Check(Scenario::Current)),
        Command::Update(UpdateOp::Download),
        Command::Update(UpdateOp::Cancel),
        Command::Preference(Preference::Automatic),
    ] {
        let r = Request {
            command,
            revision: rev,
            request_id: RequestId(core.last_id().0 + 1),
        };
        assert!(
            matches!(core.dispatch(KEY,seq,Wire::Request(r)), Ok(Wire::Receipt(r)) if r.outcome == Rejected && r.snapshot.is_none())
        );
    }
    let r = Request {
        command: Command::TestOsd,
        revision: rev,
        request_id: RequestId(core.last_id().0 + 1),
    };
    assert!(
        matches!(core.dispatch(KEY,seq,Wire::Request(r)), Ok(Wire::Receipt(r)) if r.outcome == Applied)
    );
    assert!(log.borrow().writes.is_empty());
}

#[test]
fn revoke_never_retries_an_ambiguous_physical_restore() {
    use openme_protocol::wire::Wire;
    for timeout in [false, true] {
        let (a, s, log) = fixture(0, "lost-readback");
        let begin = request(
            &s,
            Command::BeginRefresh {
                display: s.display.clone(),
                expected_hz: s.refresh,
                target_hz: 60,
            },
        );
        let mut core = openme_core_domain::Core::new(KEY, s, a).unwrap();
        assert!(
            matches!(core.dispatch(KEY,WakeSequence(1),Wire::Request(begin)),Ok(Wire::Receipt(r)) if r.outcome == TrialStarted)
        );
        if timeout {
            assert!(core
                .expire_at(Instant::now() + Duration::from_millis(TRIAL_MS))
                .is_err());
        }
        assert!(core.revoke().is_err());
        assert!(core
            .rotate(OperationLease {
                generation: SessionGeneration(2),
                serial: 3
            })
            .is_err());
        assert!(core.current().trial.is_some());
        assert_eq!(log.borrow().writes, ["refresh", "refresh"]);
    }
}

fn check_mini_position_preferences(s: &Snapshot) {
    let pos = openme_protocol::MiniPosition {
        device: String::from(r"\\.\DISPLAY1").try_into().unwrap(),
        x: 100,
        y: 9950,
    };
    let save = Command::Preference(Preference::SaveMiniPosition(pos));
    assert!(!save.candidate_for(s));
    assert!(save.apply_request(s).is_err());
    let enable = Command::Preference(Preference::RememberMiniPosition(true));
    assert!(enable.candidate_for(s));
    let on = enable.apply_request(s).unwrap();
    assert!(save.candidate_for(&on));
    assert!(Command::Preference(Preference::SaveMiniPosition(
        openme_protocol::MiniPosition { x: 10001, ..pos }
    ))
    .apply_request(&on)
    .is_err());
    let moved = save.apply_request(&on).unwrap();
    let off = Command::Preference(Preference::RememberMiniPosition(false))
        .apply_request(&moved)
        .unwrap();
    assert_eq!(off.options.panel.mini_position, Some(pos));
    assert!(!save.candidate_for(&off));
    assert!(save.apply_request(&off).is_err());
}

#[test]
fn q63_declarative_rejects_devices_and_preserves_user_targets() {
    use crate::storage::{tests::exercise, Store};
    exercise(|root, data| {
        std::fs::remove_dir(data.join("profiles")).unwrap();
        let mut store = Store::open(root).unwrap();
        assert!(store.initialize_clean().unwrap());
        let mut original = store.load().unwrap().1.unwrap();
        original.mode = 2;
        original.filter = true;
        original.options.restore_filter = true;
        original.options.restore_mode = true;
        original.sleep_office = true;
        store.save(&original).unwrap();
        let owner = || HardwareAdapter {
            owner: ownership::simulated(),
            session: None,
        };
        let base = || {
            let mut s = fixture(2, "").1;
            s.profile = 0;
            s.mode = openme_model::MODE_UNKNOWN;
            s.mode_pending = true;
            s.brightness = -1;
            s.light = 0;
            s.rainbow = false;
            s.refresh = 0;
            s.power = PowerSnapshot::system(vec![], String::new(), false);
            s.toggle_caps = [false; 9];
            s
        };
        let mut actor =
            HardwareCore::assemble_panel(KEY, owner(), base(), store, None, None).unwrap();
        let s = actor.current().clone();
        assert!(s.declarative && s.valid() && !s.prefs.filter && s.mode_unknown());
        check_mini_position_preferences(&s);
        assert!(s.options.restore_mode && s.options.restore_filter);
        assert_eq!(s.power.supply[3].enabled, None);
        for key in [PolicyKey::Usb, PolicyKey::Recovery] {
            let command = Command::Power(PowerCommand::SetPowerPolicy {
                key,
                enabled: true,
                expected: String::new(),
            });
            let mut forged = s.clone();
            forged.power.supply[..2].copy_from_slice(&PowerSnapshot::default().supply[..2]);
            assert!(!command.candidate_for(&forged));
            assert_eq!(
                send(&mut actor.adapter, &mut actor.state, command).outcome,
                Rejected
            );
        }
        assert!(!s.switching.status.confirmed() && s.percent.is_none());
        assert!(actor.adapter.display_ready().is_err());
        assert!(!actor.adapter.owns_clocks());
        assert_eq!(actor.adapter.sync_charge(), Ok(None));
        assert!(actor.adapter.enter_sleep_office(&s).is_err());
        assert!(actor.adapter.restore_wake(&s).is_err());
        for cmd in [
            Command::Toggle(6),
            Command::Mode(1),
            Command::ReadGpu,
            Command::ReadTuningAuto,
            Command::Brightness(50),
            Command::ReadIcc,
            Command::RgbLevel(2),
            Command::Battery(80),
            Command::Power(PowerCommand::ReadPower),
            Command::Preference(Preference::RestoreMode),
            Command::Preference(Preference::Startup),
        ] {
            assert!(!cmd.candidate_for(&s));
            let denied = send(&mut actor.adapter, &mut actor.state, cmd.clone());
            assert_eq!(denied.outcome, Rejected);
            if matches!(cmd, Command::ReadGpu) {
                let facts = denied.result_facts.unwrap();
                assert!(facts.valid(&cmd) && facts.consistent(Rejected));
                assert_eq!((facts.device, facts.persistence.state), (1, 2));
            }
            assert_eq!(actor.current(), &s);
        }
        let mut resident = s.options.resident;
        resident.live = !resident.live;
        let cmd = Command::Preference(Preference::Resident(resident));
        assert_eq!(
            send(&mut actor.adapter, &mut actor.state, cmd).outcome,
            ConfigurationSaved
        );
        original.options.resident = resident;
        drop(actor);
        let mut store = Store::open(root).unwrap();
        assert_eq!(store.load().unwrap().1, Some(original));
        let actor = HardwareCore::assemble_panel(
            KEY,
            owner(),
            base(),
            store,
            Some(Box::new(|v| {
                assert_eq!(v, None);
                Some(true)
            })),
            None,
        )
        .unwrap();
        let core = actor.into_domain(KEY).unwrap();
        assert!(core.current().declarative && core.current().options.startup);
        assert_eq!(core.current().options.resident, resident);
        drop(core);
        use crate::board::{KeyboardChannel, KeyboardField};
        use std::cell::Cell;
        struct Keys(Rc<Cell<u8>>, Cell<bool>);
        impl KeyboardChannel for Keys {
            fn maximum(&self) -> u8 {
                2
            }
            fn read(&self, f: KeyboardField) -> Option<u8> {
                Some(match f {
                    KeyboardField::White => self.0.get(),
                    KeyboardField::FnLock => self.1.get() as u8,
                })
            }
            fn set(&self, f: KeyboardField, v: u8) -> bool {
                match f {
                    KeyboardField::White if v == 2 => (), // accepted by the transport, ignored by the device
                    KeyboardField::White => self.0.set(v),
                    KeyboardField::FnLock => self.1.set(v == 1),
                }
                true
            }
        }
        let raw = Rc::new(Cell::new(0));
        let keys = Keys(raw.clone(), Cell::new(false));
        let actor = HardwareCore::assemble_panel(
            KEY,
            owner(),
            base(),
            Store::open(root).unwrap(),
            None,
            Some(Box::new(keys)),
        )
        .unwrap();
        let s = actor.current();
        assert!(s.valid() && s.lighting.white() && s.toggle_caps[2]);
        for cmd in [
            Command::Mode(1),
            Command::White(-1),
            Command::White(3),
            Command::Toggle(1),
            Command::RgbLevel(1),
        ] {
            assert!(!cmd.candidate_for(s));
        }
        let mut core = actor.into_domain(KEY).unwrap();
        let mut ui = Session::attach(
            &core.attached(Target::Full, WakeSequence(1)).unwrap(),
            KEY,
            SessionGeneration(0),
        )
        .unwrap();
        let mut issue = |cmd| {
            let req = Frame::<Request>::decode(&ui.request(cmd).unwrap(), KEY, 1 << 20)
                .unwrap()
                .payload;
            let receipt = core.execute(core.enqueue(KEY, req).unwrap()).unwrap();
            let reply = ui
                .settle(&Frame::new(KEY, receipt).encode().unwrap())
                .unwrap();
            // The wire snapshot carries only the active preset.
            let mut projection = core.current().clone();
            projection.book = projection.book.selection();
            assert_eq!(ui.snapshot(), &projection);
            (reply.outcome, ui.snapshot().light, ui.snapshot().toggles[2])
        };
        assert_eq!(issue(Command::White(1)), (ReadbackConfirmed, 1, false));
        assert_eq!(issue(Command::Toggle(2)), (Applied, 1, true));
        raw.set(2);
        assert_eq!(issue(Command::White(0)), (Unknown, 1, true));
        assert_eq!(raw.get(), 2);
        raw.set(1);
        assert_eq!(issue(Command::White(2)), (Unknown, 1, true));
        assert_eq!(issue(Command::White(0)), (Unknown, 1, true));
        assert_eq!(raw.get(), 1);
        assert!(core.current().valid() && core.current().mode_unknown());
    });
}
#[test]
fn unconfirmed_candidate_rejects_direct_and_indirect_writes_before_driver() {
    let (mut a, mut s, log) = fixture(0, "");
    a.session.as_mut().unwrap().candidate = true;
    s.switching.writable = 0;
    s.toggle_caps[6] = false;
    let before = s.clone();
    for cmd in [
        Command::Mode(0),
        Command::Mode(1),
        Command::Mode(2),
        Command::Mode(3),
        Command::ApplyTuning(Tuning::default()),
        Command::Gpu {
            target: 0,
            expected: 1,
            running: 1,
            epoch: 0,
        },
        Command::Toggle(6),
        Command::White(1),
        Command::RgbLevel(1),
    ] {
        assert_eq!(send(&mut a, &mut s, cmd).outcome, Rejected);
        assert_eq!(s, before);
    }
    assert_eq!(send(&mut a, &mut s, Command::TestOsd).outcome, Applied);
    assert!(log.borrow().writes.is_empty());
    assert!(HardwareAdapter::default()
        .while_owned::<()>(|| panic!("unowned probe"))
        .is_err());
}
#[test]
fn admission_and_release_are_exclusive() {
    let (mut a, mut s, log) = fixture(0, "");
    let before = s.clone();
    a.release();
    assert!(a
        .execute_at(request(&s, Command::Mode(0)), &mut s, Instant::now())
        .is_err());
    assert_eq!(s, before);
    assert!(log.borrow().writes.is_empty());
    let (a, s, log) = fixture(0, "");
    let mut core = HardwareCore::new(KEY, s, a).unwrap();
    let first = core.reserve().unwrap();
    let next = core.reserve().unwrap();
    let req = || request(&before, Command::Mode(2));
    assert!(core.execute(next, KEY, req()).is_err());
    assert!(core
        .execute(
            core.reserve().unwrap(),
            OperationLease { serial: 8, ..KEY },
            req()
        )
        .is_err());
    assert_eq!(
        core.execute(first, KEY, req()).unwrap().outcome,
        ReadbackConfirmed
    );
    assert!(core.execute(core.reserve().unwrap(), KEY, req()).is_err());
    core.stop();
    assert!(core.reserve().is_err());
    assert_eq!(core.current().mode, 2);
    assert_eq!(log.borrow().writes, ["mode", "save"]);
}
#[test]
fn mode_readback_failure_and_unwind() {
    for (fault, want) in [
        ("sent", CommandSent),
        ("fail", Rejected),
        ("save", ConfigurationSaveFailed),
        ("", ReadbackConfirmed),
    ] {
        let (mut a, mut s, _) = fixture(0, fault);
        assert_eq!(send(&mut a, &mut s, Command::Mode(2)).outcome, want);
        assert_eq!(s.mode, if want.accepted() { 2 } else { 1 });
    }
    let (mut a, mut s, log) = fixture(0, "panic");
    let error = a
        .execute_at(request(&s, Command::Mode(2)), &mut s, Instant::now())
        .err()
        .unwrap();
    assert_eq!(
        openme_protocol::DomainError::from(error),
        openme_protocol::DomainError::Fatal("hardware boundary panic")
    );
    assert!(a.session.is_none());
    assert!(a.while_owned(|| Ok(())).is_err());
    assert!(a
        .execute_at(request(&s, Command::Mode(2)), &mut s, Instant::now())
        .is_err());
    assert_eq!(s.mode, 1);
    assert_eq!(log.borrow().writes, ["mode"]);
}
#[test]
fn panic_reaches_the_actor_as_a_fatal_fault() {
    use openme_protocol::{wire::Wire, DomainError, WakeSequence};
    let (a, s, log) = fixture(0, "panic");
    let r = request(&s, Command::Mode(2));
    let mut core = openme_core_domain::Core::new(KEY, s, a).unwrap();
    assert!(matches!(
        core.dispatch(KEY, WakeSequence(1), Wire::Request(r)),
        Err(DomainError::Fatal("hardware boundary panic"))
    ));
    assert_eq!(log.borrow().writes, ["mode"]);
}
#[test]
fn imported_color_replaces_one_preset_without_enabling_or_mutating_other_fields() {
    let (_, mut s, _) = fixture(0, "");
    s.prefs.filter = false;
    s.color_status = Default::default();
    let preset = s.prefs.color.selected;
    let mut values = *s.prefs.color.active();
    values[0] = 4800;
    let next = Command::ImportColor { preset, values }.apply(&s).unwrap();
    assert!(!next.prefs.filter);
    assert_eq!(*next.prefs.color.active(), values);
    assert_eq!(next.prefs.icc, s.prefs.icc);
    values[6] = i32::MAX;
    assert!(Command::ImportColor { preset, values }.apply(&s).is_err());
}
#[test]
fn candidate_color_settlements_bind_every_field_and_reject_failed_snapshots() {
    for fault in [
        "",
        "matrix",
        "save",
        "icc",
        "mode",
        "simulated",
        "failed_snapshot",
    ] {
        let (mut a, _, log) = fixture(0, fault);
        a.session.as_mut().unwrap().candidate = true;
        let mut core = SimHost::isolated(0, KEY).unwrap();
        core.revoke_gpu_grant().unwrap();
        let mut s = core.current().clone();
        let mut client = Session::attach(
            &core.attached(Target::Mini, WakeSequence(1)).unwrap(),
            KEY,
            SessionGeneration(0),
        )
        .unwrap();
        assert!(client.request(Command::SelectIcc(IccId(1))).is_err());
        let req = Frame::<Request>::decode(
            &client.request(Command::Filter(true)).unwrap(),
            KEY,
            1 << 20,
        )
        .unwrap()
        .payload;
        let mut r = a.execute_at(req, &mut s, Instant::now()).unwrap();
        assert_eq!(log.borrow().writes[0], "color");
        match fault {
            "matrix" => {
                assert_eq!(r.outcome, Unknown);
                assert!(r.snapshot.is_none());
                assert_eq!(log.borrow().writes.len(), 1);
            }
            "save" => {
                assert_eq!(r.outcome, ConfigurationSaveFailed);
                assert!(r.snapshot.is_none());
            }
            "icc" => {
                let p = &mut r.snapshot.as_mut().unwrap().prefs;
                p.icc = *openme_protocol::IccProfile::ALL
                    .iter()
                    .find(|i| **i != p.icc)
                    .unwrap();
            }
            "mode" => r.snapshot.as_mut().unwrap().mode ^= 1,
            "simulated" => {
                let c = &mut r.snapshot.as_mut().unwrap().color_status;
                c.matrix = openme_model::ColorStage::Simulated;
                c.gamma = c.matrix;
            }
            "failed_snapshot" => r.outcome = Unknown,
            _ => assert_eq!(r.outcome, Applied),
        }
        assert_eq!(
            client.settle(&Frame::new(KEY, r).encode().unwrap()).is_ok(),
            matches!(fault, "" | "matrix" | "save"),
            "{fault}"
        );
    }
}
#[test]
fn brightness_receipt_rejects_unmarked_rounding_and_unrelated_deltas() {
    for fault in ["no step", "outside", "other", "outcome"] {
        let (mut a, _, _) = fixture(0, "lcd-step");
        a.session.as_mut().unwrap().candidate = true;
        let mut core = SimHost::isolated(0, KEY).unwrap();
        core.revoke_gpu_grant().unwrap();
        let mut s = core.current().clone();
        let mut client = Session::attach(
            &core.attached(Target::Mini, WakeSequence(1)).unwrap(),
            KEY,
            SessionGeneration(0),
        )
        .unwrap();
        let req = Frame::<Request>::decode(
            &client.request(Command::Brightness(61)).unwrap(),
            KEY,
            1 << 20,
        )
        .unwrap()
        .payload;
        let mut r = a.execute_at(req, &mut s, Instant::now()).unwrap();
        let actual = r.snapshot.as_mut().unwrap();
        match fault {
            "no step" => r.message = None,
            "outside" => actual.brightness = 9,
            "other" => actual.mode = 0,
            _ => r.outcome = Outcome::Applied,
        }
        assert!(
            client
                .settle(&Frame::new(KEY, r).encode().unwrap())
                .is_err(),
            "{fault}"
        );
    }
}
#[test]
fn brightness_readback_tracks_only_the_observed_value() {
    use openme_protocol::wire::Wire;
    for (fault, want, value) in [
        ("", ReadbackConfirmed, 61),
        ("lcd-step", ReadbackConfirmed, 65),
        ("lcd-lost", Unknown, -1),
        ("lcd-other", Unknown, 8),
        ("lcd-read", Rejected, -1),
        ("lcd-table", Rejected, 4),
    ] {
        let (mut a, mut s, log) = fixture(0, fault);
        a.session.as_mut().unwrap().candidate = true;
        for n in -2..=101 {
            s.brightness = n;
            assert_eq!(s.valid(), (-1..=100).contains(&n));
        }
        s.brightness = 50;
        let mut core = openme_core_domain::Core::new(KEY, s, a).unwrap();
        core.revoke_gpu_grant().unwrap();
        let old = core.current().revision;
        assert!(core.refresh_brightness().unwrap());
        assert_eq!(core.current().brightness, 4);
        assert_eq!(core.current().revision.0, old.0 + 1);
        assert!(core.refresh_brightness().unwrap());
        assert_eq!(core.current().revision.0, old.0 + 1);
        let seq = WakeSequence(1);
        let mut client = Session::attach(
            &core.attached(Target::Full, seq).unwrap(),
            KEY,
            SessionGeneration(0),
        )
        .unwrap();
        for n in [-1, 0, 9, 101] {
            assert!(!Command::Brightness(n).candidate_allowed());
            assert!(client.request(Command::Brightness(n)).is_err());
        }
        let req = Frame::<Request>::decode(
            &client.request(Command::Brightness(61)).unwrap(),
            KEY,
            1 << 20,
        )
        .unwrap()
        .payload;
        let Wire::Receipt(r) = core.dispatch(KEY, seq, Wire::Request(req)).unwrap() else {
            panic!()
        };
        let result = client
            .settle(&Frame::new(KEY, r).encode().unwrap())
            .unwrap();
        assert_eq!(result.outcome, want);
        assert_eq!(client.snapshot().brightness, value);
        assert_eq!(core.current().brightness, value);
        if value < 0 {
            assert!(client.request(Command::Brightness(10)).is_err());
        }
        assert_eq!(log.borrow().writes, ["lcd"]);
    }
}
#[test]
fn q69_charge_receipts_survive_real_observations_and_follow_up_commands() {
    use openme_protocol::wire::Wire;
    use Signal::{Off, On};
    // Installed report: 80% reached, gate active, no override ownership.
    let initial = ChargeState {
        route: Battery::Confirmed,
        phase: ChargePhase::Observed,
        gate_active: On,
        reached: On,
        override_owned: Off,
        support6_bit3: On,
        nvram_modern: On,
    };
    for fault in ["", "save"] {
        let (mut a, mut s, log) = fixture(0, fault);
        a.session.as_mut().unwrap().candidate = true;
        s.percent = Some(80);
        s.charge = initial;
        let mut core = openme_core_domain::Core::new(KEY, s, a).unwrap();
        core.revoke_gpu_grant().unwrap();
        let seq = WakeSequence(1);
        let mut client = Session::attach(
            &core.attached(Target::Full, seq).unwrap(),
            KEY,
            SessionGeneration(0),
        )
        .unwrap();
        for (n, phase, gate_active, reached, override_owned) in [
            (80, ChargePhase::Observed, On, On, Off),
            (60, ChargePhase::Observing, Off, Off, On),
            (100, ChargePhase::Unknown, On, Off, Off),
            (100, ChargePhase::Unknown, Off, Off, Off),
            (80, ChargePhase::Observed, Off, On, Off),
        ] {
            let state = ChargeState {
                phase,
                gate_active,
                reached,
                override_owned,
                ..initial
            };
            log.borrow_mut().charge_state = Some(state);
            let old = client.snapshot().revision;
            let req = Frame::<Request>::decode(
                &client.request(Command::Battery(n)).unwrap(),
                KEY,
                1 << 20,
            )
            .unwrap()
            .payload;
            let Wire::Receipt(r) = core.dispatch(KEY, seq, Wire::Request(req)).unwrap() else {
                panic!()
            };
            let receipt = client
                .settle(&Frame::new(KEY, r).encode().unwrap())
                .unwrap();
            assert_eq!(receipt.outcome, ReadbackConfirmed);
            assert_eq!(
                receipt.result_facts.unwrap().persistence.state,
                if fault == "save" { 4 } else { 3 }
            );
            assert_eq!(client.snapshot().charge, state);
            assert_eq!(client.snapshot().percent, Some(n));
            assert_eq!(client.snapshot().revision.0, old.0 + 1);
            // The panel receives the selected tuning item, not the full book.
            let mut panel = core.current().clone();
            panel.book = panel.book.selection();
            assert_eq!(client.snapshot(), &panel);
        }
        assert_eq!(log.borrow().writes, ["battery", "save"].repeat(5));
    }
}
#[test]
fn observed_charge_does_not_authorize_writes() {
    for cap in [Battery::Pending, Battery::Confirmed] {
        let (mut a, mut s, log) = fixture(0, "");
        let engine = a.session.as_mut().unwrap();
        engine.battery = cap;
        engine.candidate = true;
        s.percent = Some(80);
        let r = send(&mut a, &mut s, Command::Battery(60));
        if cap == Battery::Pending {
            assert_eq!(
                r.message.as_deref(),
                Some("charge capability not confirmed")
            );
            assert_eq!(s.percent, Some(80));
            assert!(log.borrow().writes.is_empty());
        } else {
            assert_eq!(s.percent, Some(60));
            assert!(log.borrow().writes.contains(&"battery"));
        }
    }
}
#[test]
fn battery_never_guesses_or_conflates_save_and_device() {
    for (cap, fault) in [
        (Battery::Pending, ""),
        (Battery::Unsupported, ""),
        (Battery::Confirmed, "read"),
    ] {
        let (mut a, mut s, log) = fixture(0, fault);
        a.session.as_mut().unwrap().battery = cap;
        s.percent = None;
        let r = send(&mut a, &mut s, Command::Battery(60));
        assert_eq!(r.result_facts.unwrap().device, 5);
        assert!(log.borrow().writes.is_empty());
        assert_eq!(s.percent, None);
    }
    for (fault, state, attempt) in [
        ("save", 4, Some(true)),
        ("blocked", 4, Some(false)),
        ("", 3, None),
        ("sent", 1, None),
    ] {
        let (mut a, mut s, log) = fixture(0, fault);
        let r = send(&mut a, &mut s, Command::Battery(60));
        assert_eq!(log.borrow().writes.contains(&"save"), state != 1);
        if state == 4 {
            assert!(r.message.is_some());
        }
        let f = r.result_facts.unwrap();
        assert_eq!(
            (f.persistence.state, f.persistence.write_attempted),
            (state, attempt)
        );
        assert_eq!(
            (f.device, s.percent),
            if state == 1 {
                (6, Some(80))
            } else {
                (4, Some(60))
            }
        );
    }
}
#[test]
fn gpu_readback_pending_hot_and_balance_failures() {
    let (mut a, mut s, _) = fixture(0, "");
    assert_eq!(
        send(&mut a, &mut s, Command::ReadGpu)
            .result_facts
            .unwrap()
            .gpu_readback,
        Some(1)
    );
    let c = s.select_gpu(2);
    assert_eq!(
        send(&mut a, &mut s, c).result_facts.unwrap().gpu_readback,
        Some(1)
    );
    assert_eq!((s.gpu, s.prefs.running_gpu), (2, 1));
    for fault in ["", "fail", "save", "stale"] {
        let (mut a, mut s, log) = fixture(0, fault);
        s = Command::ApplyTuning(s.book.saved).apply(&s).unwrap();
        s.switching.paths = GpuSwitch::HYBRID;
        let c = s.select_gpu(0);
        let r = send(&mut a, &mut s, c);
        let f = r.result_facts.unwrap();
        assert_eq!(f.gpu_readback, (fault != "stale").then_some(2));
        if fault == "fail" || fault == "stale" {
            assert_eq!((r.outcome, s.mode), (Unknown, 3));
            assert_eq!(
                s.switching.status,
                if fault == "fail" {
                    GpuStatus::BalanceFailed
                } else {
                    GpuStatus::Unconfirmed
                }
            );
            assert!(!log.borrow().writes.contains(&"save"));
        } else {
            assert_eq!(
                (s.mode, s.gpu, s.prefs.running_gpu, s.switching.status),
                (1, 0, 0, GpuStatus::Balanced)
            );
            assert_eq!(
                (f.device, f.persistence.target, f.persistence.state),
                (4, Some(2), if fault == "save" { 4 } else { 3 })
            );
        }
    }
}
#[test]
fn tuning_partial_mismatch_and_suppressed_gpu() {
    for fault in ["", "partial", "fan", "bounds"] {
        let (mut a, mut s, log) = fixture(0, fault);
        if fault == "bounds" {
            a.session.as_mut().unwrap().limits.tgp = Some((1, 0));
        }
        let mut t = s.book.saved;
        t.custom_fans = true;
        let before = s.clone();
        let r = send(&mut a, &mut s, Command::ApplyTuning(t));
        if fault.is_empty() {
            assert_eq!(r.outcome, ReadbackConfirmed);
            let table = log.borrow().table.unwrap();
            assert_eq!(table[1], 30);
            assert_eq!(table[49], 30);
            assert_eq!(log.borrow().writes, ["cpu", "gpu", "fans", "mode", "save"]);
            send(&mut a, &mut s, Command::Mode(0));
            assert_eq!(
                send(&mut a, &mut s, Command::Mode(3)).outcome,
                ReadbackConfirmed
            );
            assert_eq!(
                log.borrow().writes.iter().filter(|v| **v == "cpu").count(),
                2
            );
        } else {
            assert_eq!(r.outcome, Unknown);
            assert_eq!(s, before);
            assert!(!log.borrow().writes.contains(&"mode"));
            if fault == "bounds" {
                assert!(log.borrow().writes.is_empty());
            }
        }
    }
    let (mut a, _, log) = fixture(0, "");
    let mut s = SimHost::sleeping_discrete(KEY).unwrap().current().clone();
    s.book.active = "preset_quiet".into();
    s.book.saved = s.book.current().factory().unwrap();
    s.fans = FanTopology::Single;
    let mut t = s.book.saved;
    t.custom_fans = true;
    assert_eq!(
        send(&mut a, &mut s, Command::ApplyTuning(t)).outcome,
        ReadbackConfirmed
    );
    assert_eq!(log.borrow().writes, ["cpu", "fans", "mode", "save"]);
    assert_eq!(log.borrow().table.unwrap()[48..], [7; 48]);
}
#[test]
fn white_and_rgb_require_fresh_readback() {
    for fault in ["sent", ""] {
        let (mut a, mut s, _) = fixture(1, fault);
        let f = send(&mut a, &mut s, Command::White(1))
            .result_facts
            .unwrap();
        assert_eq!(
            (f.device, f.readback_observed, s.light),
            if fault == "sent" {
                (3, Some(0), 3)
            } else {
                (4, None, 1)
            }
        );
    }
    let (mut a, mut s, _) = fixture(0, "");
    for c in [Command::Lighting(Effect::Rainbow), Command::RgbLevel(1)] {
        assert_eq!(send(&mut a, &mut s, c).outcome, ReadbackConfirmed);
    }
}
#[test]
fn refresh_binds_panel_clock_and_restoration() {
    for fault in ["swap", "", "expire"] {
        let (mut a, mut s, log) = fixture(0, fault);
        let begin = Command::BeginRefresh {
            display: s.display.clone(),
            expected_hz: s.refresh,
            target_hz: 60,
        };
        let start = Instant::now();
        let r = a.execute_at(request(&s, begin), &mut s, start).unwrap();
        if fault == "swap" {
            assert_eq!(r.outcome, Rejected);
            assert!(log.borrow().writes.is_empty());
            continue;
        }
        assert_eq!(r.outcome, TrialStarted);
        let ticket = r.trial.unwrap();
        assert!(a
            .execute_at(
                request(&s, ticket.finish(true)),
                &mut s,
                start - Duration::from_millis(1)
            )
            .is_err());
        let now = if fault == "expire" {
            start + Duration::from_millis(TRIAL_MS)
        } else {
            start
        };
        let r = a
            .execute_at(request(&s, ticket.finish(true)), &mut s, now)
            .unwrap();
        assert!(s.trial.is_none());
        assert_eq!(
            (s.refresh, r.outcome),
            if fault == "expire" {
                (165, Rejected)
            } else {
                (60, ReadbackConfirmed)
            }
        );
    }
}
#[test]
fn projection_preserves_unknowns_and_real_bounds() {
    let (_, s, _) = fixture(0, "");
    let f = projection::Facts {
        limits: Limits {
            turbo: s.book.turbo,
            ceilings: Some(s.book.ceilings),
            tgp: None,
        },
        battery: Battery::Unsupported,
        charge: Some(100),
        fans: Some(FanTopology::Single),
        panel_only: false,
        selected: Some(Route::Discrete),
        running: Some(Route::Hybrid),
        hot_paths: Some(0),
        writable: 0,
        igpu_lock: IgpuLock::None,
        soft_hot: false,
        lights: Some(s.lighting),
    };
    let value = projection::project(&s, f).unwrap();
    assert_eq!(
        (
            value.gpu,
            value.prefs.running_gpu,
            value.fans,
            value.percent
        ),
        (2, 1, FanTopology::Single, None)
    );
    assert_eq!(
        projection::project(
            &s,
            projection::Facts {
                battery: Battery::Pending,
                charge: Some(80),
                ..f
            }
        )
        .unwrap()
        .percent,
        Some(80)
    );
    assert_eq!(value.switching.paths, 0);
    assert!(projection::project(
        &s,
        projection::Facts {
            hot_paths: Some(GpuSwitch::HYBRID),
            ..f
        }
    )
    .is_err());
    // A confirmed cold route does not establish (or require) a second fan.
    let mut no_slot = s.clone();
    no_slot.native_modes = true;
    no_slot.book.turbo = None;
    assert!(projection::project(
        &no_slot,
        projection::Facts {
            fans: Some(FanTopology::Dual),
            ..f
        }
    )
    .is_ok());
    for fans in [Some(FanTopology::Single), None] {
        let cold = projection::Facts {
            writable: 7,
            fans,
            ..f
        };
        let projected = projection::project(&s, cold).unwrap();
        assert_eq!(projected.fans, fans.unwrap_or(FanTopology::Unknown));
        assert_eq!((projected.gpu, projected.prefs.running_gpu), (2, 1));
        assert_eq!(projected.switching.paths, 0);
        assert!(projected.select_gpu(1).candidate_for(&projected));
        let running_only = projection::project(
            &s,
            projection::Facts {
                selected: None,
                fans,
                ..f
            },
        )
        .unwrap();
        assert_eq!(running_only.switching.status, GpuStatus::RunningOnly);
        assert!(!running_only.select_gpu(2).candidate_for(&running_only));
        assert!(projection::project(&no_slot, projection::Facts { fans, ..f }).is_ok());
        for invalid in [
            projection::Facts {
                writable: 8,
                ..cold
            },
            projection::Facts {
                writable: 1,
                ..cold
            },
            projection::Facts {
                selected: None,
                ..cold
            },
            projection::Facts {
                running: None,
                ..cold
            },
            projection::Facts {
                igpu_lock: IgpuLock::Hard,
                ..cold
            },
        ] {
            assert!(projection::project(&s, invalid).is_err());
        }
    }
    assert!(projection::project(
        &s,
        projection::Facts {
            limits: Limits::default(),
            ..f
        }
    )
    .is_err());
}

#[test]
fn hardware_core_store_cold_restart_and_failed_save() {
    use crate::storage::{tests::exercise, State, Store};
    use std::fs;
    for scenario in ["ok", "locked", "blocked", "future"] {
        exercise(|root, data| {
            let dest = data.join("openme-config.json");
            let old = br#"{"battery_limit":80,"power_mode":2}"#;
            fs::write(data.join("config.json"), old).unwrap();
            let future = br#"{"Version":11,"new":42}"#;
            if scenario == "future" {
                fs::write(&dest, future).unwrap();
            }
            let mut store = Store::open(root).unwrap();
            let (state, _) = store.load().unwrap();
            assert_eq!(
                state,
                if scenario == "future" {
                    State::ReadOnly(11)
                } else {
                    State::Migrated
                }
            );
            if scenario == "locked" {
                fs::write(data.join("battery-limit.pending"), b"busy").unwrap();
            }
            if scenario == "blocked" {
                fs::write(data.join("battery-limit.json"), [0; 1025]).unwrap();
            }
            let (a, s, _) = disk_fixture(0, "", Some(store));
            let mut core = HardwareCore::new(KEY, s, a).unwrap();
            let r = core
                .execute(
                    core.reserve().unwrap(),
                    KEY,
                    request(core.current(), Command::Battery(60)),
                )
                .unwrap();
            let f = r.result_facts.unwrap();
            assert_eq!(
                (r.outcome, f.device, core.current().percent),
                (ReadbackConfirmed, 4, Some(60))
            );
            assert_eq!(
                (f.persistence.state, f.persistence.write_attempted),
                match scenario {
                    "ok" | "future" => (3, None),
                    "locked" => (4, Some(true)),
                    _ => (4, Some(false)),
                }
            );
            if scenario != "future" {
                let r = core
                    .execute(
                        core.reserve().unwrap(),
                        KEY,
                        request(core.current(), Command::Mode(2)),
                    )
                    .unwrap();
                assert_eq!(r.outcome, ReadbackConfirmed);
            }
            drop(core);
            let (state, x) = Store::open(root).unwrap().load().unwrap();
            if scenario == "future" {
                assert_eq!(state, State::ReadOnly(11));
                assert_eq!(fs::read(dest).unwrap(), future);
            } else {
                let x = x.unwrap();
                assert_eq!((x.mode, x.battery_limit), (2, 80));
            }
            assert_eq!(
                Store::open(root)
                    .unwrap()
                    .battery_limit(&"a".repeat(64), [161, 148])
                    .map(|(_, n)| n.percent),
                matches!(scenario, "ok" | "future").then_some(60)
            );
            assert_eq!(fs::read(data.join("config.json")).unwrap(), old);
        })
    }
}

#[test]
fn firmware_reset_after_mode_cannot_confirm_or_save() {
    let (mut a, mut s, log) = fixture(0, "reset");
    let before = s.clone();
    let t = s.book.saved;
    let r = send(&mut a, &mut s, Command::ApplyTuning(t));
    assert_eq!(r.outcome, Unknown);
    assert_eq!(s, before);
    assert!(!log.borrow().writes.contains(&"save"));
}
#[test]
fn domain_transfer_retains_the_store_and_rejects_old_lease() {
    use crate::storage::{tests::exercise, Store};
    use openme_protocol::wire::Wire;
    exercise(|root, data| {
        std::fs::write(data.join("config.json"), br#"{"battery_limit":80}"#).unwrap();
        let mut store = Store::open(root).unwrap();
        store.load().unwrap();
        let (a, s, _) = disk_fixture(0, "", Some(store));
        let mut domain = HardwareCore::new(KEY, s, a)
            .unwrap()
            .into_domain(KEY)
            .unwrap();
        let next = OperationLease {
            generation: SessionGeneration(2),
            serial: 9,
        };
        domain.rotate(next).unwrap();
        let req = |s: &Snapshot| Wire::Request(request(s, Command::Battery(60)));
        assert!(domain
            .dispatch(KEY, WakeSequence(1), req(domain.current()))
            .is_err());
        let reply = domain
            .dispatch(next, WakeSequence(1), req(domain.current()))
            .unwrap();
        assert!(matches!(reply,Wire::Receipt(r) if r.outcome==ReadbackConfirmed));
        drop(domain);
        assert_eq!(
            Store::open(root)
                .unwrap()
                .load()
                .unwrap()
                .1
                .unwrap()
                .battery_limit,
            80
        );
        assert_eq!(
            Store::open(root)
                .unwrap()
                .battery_limit(&"a".repeat(64), [161, 148])
                .map(|(_, n)| n.percent),
            Some(60)
        );
    })
}

#[test]
fn physical_trials_through_domain_wire_and_deadline() {
    use openme_protocol::wire::Wire;
    for action in ["confirm", "timeout", "restore", "revoke", "failed"] {
        let (a, s, log) = fixture(0, action);
        let mut core = openme_core_domain::Core::new(KEY, s, a).unwrap();
        let s = core.current();
        let cmd = Command::BeginRefresh {
            display: s.display.clone(),
            expected_hz: s.refresh,
            target_hz: 60,
        };
        let Wire::Receipt(r) = core
            .dispatch(KEY, WakeSequence(1), Wire::Request(request(s, cmd)))
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(r.outcome, TrialStarted);
        let t = r.trial.unwrap();
        assert!(core.wait_ms().is_some());
        match action {
            "timeout" => {
                assert!(core
                    .expire_at(Instant::now() + Duration::from_millis(TRIAL_MS))
                    .unwrap());
                assert_eq!(core.current().last_trial, Some((t.id, TrialEnd::Expired)));
            }
            "failed" => {
                assert!(core
                    .expire_at(Instant::now() + Duration::from_millis(TRIAL_MS))
                    .is_err());
                assert_eq!(core.current().trial.as_ref(), Some(&t));
                assert!(core.wait_ms().is_some());
                continue;
            }
            "revoke" => {
                core.revoke().unwrap();
            }
            _ => {
                let r = request(core.current(), t.finish(action == "confirm"));
                assert!(
                    matches!(core.dispatch(KEY,WakeSequence(1),Wire::Request(r)).unwrap(),Wire::Receipt(v) if v.outcome==ReadbackConfirmed)
                );
            }
        }
        assert_eq!(
            core.current().refresh,
            if action == "confirm" { 60 } else { 165 }
        );
        assert_eq!(
            log.borrow().writes.len(),
            if action == "confirm" { 1 } else { 2 }
        );
        assert!(core.wait_ms().is_none());
    }
}

#[test]
fn standard_only_actor_cannot_reach_tuning_driver() {
    let (mut a, mut s, log) = fixture(0, "verified");
    let engine = a.session.as_mut().unwrap();
    engine.candidate = true;
    engine.limits = Limits::default();
    s.book.turbo = None;
    let read = send(&mut a, &mut s, Command::ReadTuning);
    assert!(read.outcome == Applied && read.tuning.unwrap().valid());
    assert_eq!(
        log.borrow().discrete_reads,
        [s.tuning_access().discrete && s.switching.status.confirmed()]
    );
    for c in [Command::ApplyTuning(Tuning::default()), Command::Mode(3)] {
        assert_eq!(send(&mut a, &mut s, c).outcome, Rejected);
    }
    assert!(log.borrow().writes.is_empty());
    s.book.turbo = None;
    for index in 0..=2 {
        assert_eq!(
            send(&mut a, &mut s, Command::Mode(index)).outcome,
            ReadbackConfirmed
        );
        assert_eq!(s.mode, index);
        assert!(s.book.turbo.is_none());
    }
}
#[test]
fn custom_rgb_only_compares_an_active_stream() {
    for (gap, interrupt) in [(599, false), (600, false), (601, false), (100, true)] {
        let (mut a, mut s, log) = fixture(0, "verified");
        a.session.as_mut().unwrap().candidate = true;
        let boot = Image::decode([0, 0, 0, 50, 50, 0]).unwrap();
        boot.project(&mut s);
        log.borrow_mut().rgb = Some(boot);
        let start = Instant::now();
        let mut run = |cmd, ms| {
            let req = request(&s, cmd);
            a.execute_at(req, &mut s, start + Duration::from_millis(ms))
                .unwrap()
                .outcome
        };
        assert_eq!(run(Command::CustomRgb(0xff0000), 0), ReadbackConfirmed);
        assert_eq!(run(Command::CustomRgb(0x00ff00), 100), ReadbackConfirmed);
        if interrupt {
            assert_eq!(run(Command::RgbLevel(4), 150), ReadbackConfirmed);
        }
        log.borrow_mut().rgb = Some(boot);
        assert_eq!(
            run(Command::CustomRgb(0x0000ff), gap + 100),
            if gap <= 600 && !interrupt {
                Rejected
            } else {
                ReadbackConfirmed
            }
        );
        assert!(!s.prefs.can_undo);
    }
}
#[test]
fn custom_rgb_conflict_or_revocation_ends_the_group() {
    let (mut a, mut s, log) = fixture(0, "verified");
    a.session.as_mut().unwrap().candidate = true;
    let boot = Image::decode([0, 0, 0, 50, 50, 0]).unwrap();
    boot.project(&mut s);
    log.borrow_mut().rgb = Some(boot);
    let start = Instant::now();
    for (ms, expected) in [
        (0, ReadbackConfirmed),
        (100, Rejected),
        (200, ReadbackConfirmed),
    ] {
        if ms == 100 {
            log.borrow_mut().rgb = Some(boot);
        }
        let req = request(
            &s,
            Command::CustomRgb(if ms == 0 { 0xff0000 } else { 0x00ff00 }),
        );
        let r = a
            .execute_at(req, &mut s, start + Duration::from_millis(ms))
            .unwrap();
        assert_eq!(r.outcome, expected);
        assert!(!s.prefs.can_undo);
        assert_eq!(a.session.as_ref().unwrap().drag_check.is_some(), ms != 100);
    }
    assert_eq!(log.borrow().writes, vec!["rgb"; 2]);
    a.session.as_mut().unwrap().clear_rgb(&mut s);
    assert!(!s.prefs.can_undo && a.session.as_ref().unwrap().drag_check.is_none());
}
#[test]
fn single_zone_receipts_without_undo_and_rotation() {
    let (mut a, mut s, log) = fixture(0, "verified");
    a.session.as_mut().unwrap().candidate = true;
    let boot = Image::decode([0, 0, 0, 50, 50, 0]).unwrap();
    boot.project(&mut s);
    log.borrow_mut().rgb = Some(boot);
    let mut core = openme_core_domain::Core::new(KEY, s, a).unwrap();
    core.revoke_gpu_grant().unwrap();
    let mut ui = Session::attach(
        &core.attached(Target::Full, WakeSequence(1)).unwrap(),
        KEY,
        SessionGeneration(0),
    )
    .unwrap();
    for (index, cmd) in [
        Command::Swatch(4),
        Command::CustomRgb(0xffffff),
        Command::RgbLevel(4),
        Command::Lighting(Effect::Off),
        Command::Lighting(Effect::Static),
        Command::Color(2),
        Command::CustomRgb(0),
        Command::Lighting(Effect::Rainbow),
        Command::Lighting(Effect::Static),
    ]
    .into_iter()
    .enumerate()
    {
        let bytes = ui.request(cmd).unwrap();
        let req = Frame::<Request>::decode(&bytes, KEY, 1 << 20)
            .unwrap()
            .payload;
        let reply = core.execute(core.enqueue(KEY, req).unwrap()).unwrap();
        assert_eq!(reply.outcome, ReadbackConfirmed);
        ui.settle(&Frame::new(KEY, reply).encode().unwrap())
            .unwrap();
        let state = ui.snapshot();
        assert!(!state.prefs.can_undo);
        assert!(!Command::UndoRgb.candidate_for(state));
        assert_eq!(state.rainbow, index == 7);
        if index == 2 {
            assert_eq!(state.prefs.custom_rgb, Some(0xffffff));
        }
        if index == 6 {
            assert_eq!(state.light, 0);
        }
    }
    core.rotate(OperationLease {
        generation: SessionGeneration(2),
        serial: 3,
    })
    .unwrap();
    assert!(!core.current().prefs.can_undo);
    assert_eq!(log.borrow().writes, vec!["rgb"; 9]);
}
#[test]
fn single_zone_refuses_wrong_keyboard_invalid_commands_and_legacy_undo() {
    let (mut a, mut s, log) = fixture(0, "");
    a.session.as_mut().unwrap().candidate = true;
    let boot = Image::decode([0, 0, 0, 50, 50, 0]).unwrap();
    for key in [
        KeyboardCapability::Unknown,
        KeyboardCapability::FourZone,
        KeyboardCapability::PerKey,
        KeyboardCapability::White,
        KeyboardCapability::None,
    ] {
        let mut other = s.clone();
        other.lighting.keyboard = key;
        for c in [
            Command::Lighting(Effect::Off),
            Command::RgbLevel(1),
            Command::Color(0),
            Command::Swatch(0),
            Command::CustomRgb(0),
            Command::UndoRgb,
        ] {
            assert!(!c.candidate_for(&other));
        }
    }
    boot.project(&mut s);
    for cmd in [
        Command::RgbLevel(-1),
        Command::RgbLevel(5),
        Command::Color(8),
        Command::Swatch(8),
        Command::CustomRgb(1 << 24),
        Command::UndoRgb,
    ] {
        assert_eq!(send(&mut a, &mut s, cmd).outcome, Rejected);
    }
    log.borrow_mut().rgb = Some(boot);
    assert_eq!(
        send(&mut a, &mut s, Command::RgbLevel(3)).outcome,
        ReadbackConfirmed
    );
    log.borrow_mut().rgb = Some(boot);
    assert_eq!(send(&mut a, &mut s, Command::UndoRgb).outcome, Rejected);
    assert!(!s.prefs.can_undo && a.session.as_ref().unwrap().drag_check.is_none());
    assert_eq!(log.borrow().writes, vec!["rgb"]);
}
#[test]
fn q52_office_reopens_from_disk_without_changing_the_saved_mode() {
    use crate::storage::{tests::exercise, Store};
    exercise(|root, data| {
        std::fs::remove_dir(data.join("profiles")).unwrap();
        let mut store = Store::open(root).unwrap();
        assert!(store.initialize_clean().unwrap());
        let mut original = store.load().unwrap().1.unwrap();
        for enabled in [true, false] {
            let (mut a, mut s, _) = disk_fixture(0, "verified", Some(store));
            a.session.as_mut().unwrap().candidate = true;
            s.power.supply[3].enabled = Some(!enabled);
            s.power.supply[2].enabled = Some(!enabled);
            let link = Command::Power(PowerCommand::SetPowerPolicy {
                key: PolicyKey::Link,
                enabled,
                expected: s.power.active_plan.clone(),
            });
            assert_eq!(send(&mut a, &mut s, link).outcome, Applied);
            original.performance_link = enabled;
            let cmd = Command::Power(PowerCommand::SetPowerPolicy {
                key: PolicyKey::Office,
                enabled,
                expected: s.power.active_plan.clone(),
            });
            assert_eq!(send(&mut a, &mut s, cmd).outcome, Applied);
            drop(a);
            store = Store::open(root).unwrap();
            original.sleep_office = enabled;
            assert_eq!(store.load().unwrap().1.unwrap(), original);
        }
    })
}

#[test]
fn q52_office_local_save_is_atomic_and_bound_to_support() {
    for fault in ["verified", "save", "blocked"] {
        let (mut a, mut s, log) = fixture(0, fault);
        a.session.as_mut().unwrap().candidate = true;
        s.power = PowerSnapshot::system(vec![Scheme::Balanced.plan()], "balanced".into(), false);
        let op = PowerCommand::SetPowerPolicy {
            key: PolicyKey::Office,
            enabled: true,
            expected: s.power.active_plan.clone(),
        };
        let cmd = Command::Power(op.clone());
        assert!(!cmd.candidate_for(&s));
        s.power.supply[3] = PowerSnapshot::default().supply[3];
        let original = s.clone();
        let r = send(&mut a, &mut s, cmd);
        assert_eq!(log.borrow().writes, ["save"]);
        if fault == "verified" {
            assert_eq!(r.outcome, Applied);
            assert!(op.confirmed_delta(&original.power, &s.power));
            s.power.supply[2].enabled = Some(true);
            assert!(!op.confirmed_delta(&original.power, &s.power));
        } else {
            assert_eq!(r.outcome, Rejected);
            assert_eq!(original, s);
        }
    }
}
#[test]
fn candidate_sleep_receipts_bind_the_original_set_and_other_fields() {
    for key in [PolicyKey::Master, PolicyKey::DisconnectNet] {
        for fault in ["verified", "sleep-lost", "sleep-stale"] {
            let (mut a, mut s, log) = fixture(0, fault);
            a.session.as_mut().unwrap().candidate = true;
            s.power =
                PowerSnapshot::system(vec![Scheme::Balanced.plan()], "balanced".into(), false);
            for p in &mut s.power.sleep[..2] {
                p.supported = true;
                p.enabled = Some(false);
            }
            let command = |key| {
                Command::Power(PowerCommand::SetPowerPolicy {
                    key,
                    enabled: true,
                    expected: "balanced".into(),
                })
            };
            for k in [PolicyKey::Usb, PolicyKey::Recovery] {
                let mut bad = s.clone();
                assert!(!bad.power.policy(k).unwrap().supported);
                assert!(!command(k).candidate_for(&bad));
                assert_eq!(send(&mut a, &mut bad, command(k)).outcome, Rejected);
            }
            assert!(log.borrow().writes.is_empty());
            let mut core = openme_core_domain::Core::new(KEY, s.clone(), a).unwrap();
            let mut ui = Session::attach(
                &core.attached(Target::Full, WakeSequence(1)).unwrap(),
                KEY,
                SessionGeneration(0),
            )
            .unwrap();
            let cmd = command(key);
            let req = Frame::<Request>::decode(&ui.request(cmd.clone()).unwrap(), KEY, 1 << 20)
                .unwrap()
                .payload;
            let r = core.execute(core.enqueue(KEY, req).unwrap()).unwrap();
            let expected = match fault {
                "sleep-stale" => Rejected,
                "sleep-lost" => Unknown,
                _ => Applied,
            };
            assert_eq!(r.outcome, expected);
            assert_eq!(r.snapshot.is_some(), expected == Applied);
            let bytes = Frame::new(KEY, r).encode().unwrap();
            for i in 0..6 {
                let mut bad = Frame::<Receipt>::decode(&bytes, KEY, 1 << 20)
                    .unwrap()
                    .payload;
                if expected == Applied {
                    let x = bad.snapshot.as_mut().unwrap();
                    match i {
                        0 => x.power.supply[2].enabled = Some(true),
                        1 => x.power.plans[0].name = "changed".into(),
                        2 => x.low = !x.low,
                        3 => {
                            x.power.sleep[1].supported = false;
                            x.power.sleep[1].enabled = None;
                        }
                        4 => {
                            x.power.sleep[2].supported = true;
                            x.power.sleep[2].enabled = Some(true);
                        }
                        _ => x.power.sleep[1].enabled = Some(key != PolicyKey::Master),
                    }
                } else {
                    bad.snapshot = Some(cmd.apply(&s).unwrap());
                }
                assert!(ui.settle(&Frame::new(KEY, bad).encode().unwrap()).is_err());
                if expected != Applied {
                    break;
                }
            }
            ui.settle(&bytes).unwrap();
            assert_eq!(log.borrow().writes, ["sleep"]);
        }
    }
}

#[test]
fn q68_native_policy_commits_only_confirmed_bit_without_save() {
    for (i, key, name) in [
        (0, PolicyKey::Usb, "usb"),
        (1, PolicyKey::Recovery, "recovery"),
    ] {
        for fault in ["verified", "supply-missing", "supply-drift"] {
            let (mut a, mut s, log) = fixture(0, fault);
            a.session.as_mut().unwrap().candidate = true;
            let cmd = Command::Power(PowerCommand::SetPowerPolicy {
                key,
                enabled: true,
                expected: s.power.active_plan.clone(),
            });
            assert!(cmd.candidate_for(&s));
            let mut expected = cmd.apply(&s).unwrap();
            expected.power.supply[i].enabled = Some(true);
            let r = send(&mut a, &mut s, cmd);
            if fault == "verified" {
                assert_eq!(r.outcome, Applied);
                assert_eq!(r.snapshot.as_ref(), Some(&expected));
            } else {
                assert_eq!(r.outcome, Unknown);
                assert!(r.snapshot.is_none());
            }
            assert_eq!(log.borrow().writes, [name]);
        }
    }
}

#[test]
fn q68_supply_writes_leave_config_bytes_unchanged() {
    use crate::storage::{tests::exercise, Store};
    exercise(|root, data| {
        std::fs::remove_dir(data.join("profiles")).unwrap();
        let mut store = Store::open(root).unwrap();
        assert!(store.initialize_clean().unwrap());
        let config = data.join("openme-config.json");
        let before = std::fs::read(&config).unwrap();
        let (mut a, mut s, _) = disk_fixture(0, "verified", Some(store));
        a.session.as_mut().unwrap().candidate = true;
        for key in [PolicyKey::Usb, PolicyKey::Recovery] {
            for enabled in [true, false] {
                let cmd = Command::Power(PowerCommand::SetPowerPolicy {
                    key,
                    enabled,
                    expected: s.power.active_plan.clone(),
                });
                assert_eq!(send(&mut a, &mut s, cmd).outcome, Applied);
                assert_eq!(std::fs::read(&config).unwrap(), before);
            }
        }
        drop(a);
        assert_eq!(std::fs::read(&config).unwrap(), before);
    });
}

#[test]
fn q68_plan_change_keeps_native_rows_and_read_can_revoke_them() {
    let (mut a, mut s, log) = fixture(0, "verified");
    a.session.as_mut().unwrap().candidate = true;
    s.power.supply[0].enabled = Some(true);
    let base = s.power.clone();
    let select = Command::Power(PowerCommand::SelectPowerPlan {
        scheme: "performance".into(),
        expected: base.active_plan.clone(),
    });
    let changed = send(&mut a, &mut s, select).snapshot.unwrap();
    assert_eq!(changed.power.supply, base.supply);
    let read = send(&mut a, &mut s, Command::Power(PowerCommand::ReadPower))
        .snapshot
        .unwrap();
    assert!(read.power.supply[..2]
        .iter()
        .all(|p| !p.supported && p.enabled.is_none()));
    assert_eq!(read.power.supply[2..], base.supply[2..]);
    assert!(log.borrow().writes.is_empty());
}

#[test]
fn candidate_read_and_select_refresh_sleep_but_not_supply() {
    let base = PowerSnapshot::default();
    let mut next = base.clone();
    next.active_plan = "performance".into();
    next.sleep[0].supported = true;
    for cmd in [
        PowerCommand::ReadPower,
        PowerCommand::SelectPowerPlan {
            scheme: "performance".into(),
            expected: "balanced".into(),
        },
    ] {
        assert!(cmd.confirmed_delta(&base, &next));
        let mut bad = next.clone();
        bad.supply[2].enabled = Some(true);
        assert!(!cmd.confirmed_delta(&base, &bad));
    }
}

#[test]
fn candidate_admission_keeps_overlay_opt_in_and_tuning_transactional() {
    let (mut a, mut s, log) = fixture(0, "verified");
    a.session.as_mut().unwrap().candidate = true;
    assert_eq!(
        send(&mut a, &mut s, Command::Mode(2)).outcome,
        ReadbackConfirmed
    );
    assert!(!log.borrow().writes.contains(&"overlay"));
    let expected = s.power.active_plan.clone();
    let cmd = Command::Power(PowerCommand::SetPowerPolicy {
        key: PolicyKey::Link,
        enabled: true,
        expected,
    });
    assert_eq!(send(&mut a, &mut s, cmd).outcome, Applied);
    assert_eq!(
        send(&mut a, &mut s, Command::Mode(1)).outcome,
        ReadbackConfirmed
    );
    assert!(log.borrow().writes.contains(&"overlay"));
    assert_eq!(
        send(&mut a, &mut s, Command::ApplyTuning(Tuning::default())).outcome,
        Rejected
    );
    assert_eq!(s.mode, 1);
    assert_eq!(
        log.borrow().writes.iter().filter(|k| **k == "ec").count(),
        2
    );
}

#[test]
fn panel_descriptor_and_restore_receipts_roundtrip() {
    use openme_protocol::wire::Wire;
    for fault in ["suspend", "no-save"] {
        let (mut a, mut s, log) = fixture(0, fault);
        a.session.as_mut().unwrap().candidate = true;
        s.display = "lcd:1:BOE0A1F:2560:1600".into();
        for invalid in [
            "lcd:0:-:10:10",
            "lcd:1:BOE0A1F:01:1",
            "lcd:1:..:10:10",
            "lcd:1:BOE0000:10:10:",
        ] {
            let mut bad = s.clone();
            bad.display = invalid.into();
            assert!(!bad.valid());
        }
        let mut begin = Command::BeginRefresh {
            display: PANEL.into(),
            expected_hz: 165,
            target_hz: 60,
        };
        assert!(begin.apply(&s).is_err());
        if let Command::BeginRefresh { display, .. } = &mut begin {
            *display = s.display.clone();
        }
        let mut core = openme_core_domain::Core::new(KEY, s, a).unwrap();
        core.revoke_gpu_grant().unwrap();
        let seq = WakeSequence(1);
        let mut client = Session::attach(
            &core.attached(Target::Mini, seq).unwrap(),
            KEY,
            SessionGeneration(0),
        )
        .unwrap();
        for i in 0..2 {
            let cmd = if i == 0 {
                begin.clone()
            } else {
                client.trial().unwrap().finish(true)
            };
            let request = Frame::<Request>::decode(&client.request(cmd).unwrap(), KEY, 1 << 20)
                .unwrap()
                .payload;
            let Wire::Receipt(reply) = core.dispatch(KEY, seq, Wire::Request(request)).unwrap()
            else {
                panic!()
            };
            let result = client
                .settle(&Frame::new(KEY, reply).encode().unwrap())
                .unwrap();
            if i == 0 {
                assert_eq!(result.outcome, TrialStarted);
                assert!(core.evaluate_display().is_err());
                if fault == "suspend" {
                    assert!(core.interrupt_trial(Instant::now()).unwrap());
                    assert!(!core.interrupt_trial(Instant::now()).unwrap());
                    assert!(core.evaluate_display().is_err());
                }
            } else {
                assert_eq!(
                    result.outcome,
                    if fault == "suspend" {
                        Rejected
                    } else {
                        Unknown
                    }
                );
                assert_eq!(client.snapshot().refresh, 165);
                assert!(client.trial().is_none());
            }
        }
        assert_eq!(log.borrow().writes, ["refresh", "refresh"]);
    }
}
#[test]
fn low_preference_only_after_save_and_no_rate_in_receipt() {
    for fault in ["save", "blocked", ""] {
        let (mut a, mut s, log) = fixture(0, fault);
        a.session.as_mut().unwrap().candidate = true;
        s.low = false;
        let old = s.clone();
        let r = send(&mut a, &mut s, Command::LowRefresh(true));
        assert_eq!(log.borrow().writes, ["save"]);
        if fault.is_empty() {
            assert_eq!(r.outcome, Applied);
            assert_eq!(s, Command::LowRefresh(true).apply(&old).unwrap());
        } else {
            assert_eq!(r.outcome, ConfigurationSaveFailed);
            assert_eq!(s, old);
        }
    }
}
#[test]
fn display_notification_crossing_a_write_never_replays_it() {
    use openme_protocol::wire::Wire;
    let (mut a, s, log) = fixture(0, "");
    a.session.as_mut().unwrap().candidate = true;
    let mut core = openme_core_domain::Core::new(KEY, s, a).unwrap();
    core.revoke_gpu_grant().unwrap();
    let seq = WakeSequence(1);
    let mut client = Session::attach(
        &core.attached(Target::Mini, seq).unwrap(),
        KEY,
        SessionGeneration(0),
    )
    .unwrap();
    let req = Frame::<Request>::decode(
        &client.request(Command::LowRefresh(true)).unwrap(),
        KEY,
        1 << 20,
    )
    .unwrap()
    .payload;
    core.evaluate_display().unwrap();
    let mut bad = core.current().clone();
    bad.low = !bad.low;
    assert!(client
        .adopt(&Frame::new(KEY, bad).encode().unwrap())
        .is_err());
    let bytes = Frame::new(KEY, core.current().clone()).encode().unwrap();
    client.adopt(&bytes).unwrap();
    assert!(client.adopt(&bytes).is_err());
    let Wire::Receipt(r) = core.dispatch(KEY, seq, Wire::Request(req)).unwrap() else {
        panic!()
    };
    assert_eq!(
        client
            .settle(&Frame::new(KEY, r).encode().unwrap())
            .unwrap()
            .outcome,
        Busy
    );
    assert_eq!(client.snapshot().refresh, 60);
    assert!(log.borrow().writes.is_empty());
}

#[test]
fn display_update_while_returning_is_bound_to_the_echo() {
    use openme_protocol::wire::Wire;
    let (mut a, s, _) = fixture(0, "");
    a.session.as_mut().unwrap().candidate = true;
    let mut core = openme_core_domain::Core::new(KEY, s, a).unwrap();
    core.revoke_gpu_grant().unwrap();
    let seq = WakeSequence(1);
    let mut client = Session::attach(
        &core.attached(Target::Mini, seq).unwrap(),
        KEY,
        SessionGeneration(0),
    )
    .unwrap();
    let ret = client.begin_return(false, None).unwrap();
    core.evaluate_display().unwrap();
    client
        .adopt(&Frame::new(KEY, core.current().clone()).encode().unwrap())
        .unwrap();
    let Wire::Released(ack, _) = core.dispatch(KEY, seq, Wire::ReleasePage(ret)).unwrap() else {
        panic!()
    };
    client.returned(ack).unwrap();
    assert_eq!(client.snapshot().refresh, 60);
}
#[test]
fn dynamic_extreme_and_restore_defaults_use_verified_inputs() {
    use openme_model::baseline::{GpuRange, GpuSample, LimitsSample};
    let mut book = openme_protocol::TuneBook::default();
    let turbo = Some([140, 165, 250]);
    let mut sample = TuningBaseline::simulated(1, turbo).sample.unwrap();
    sample.office = LimitsSample::Observed([45, 45, 100]);
    sample.balance = LimitsSample::Observed([75, 75, 125]);
    sample.gpu = GpuSample::Awake(GpuRange {
        floor: 80,
        base_max: 115,
        boost_max: 25,
        configurable_base: true,
        base: None,
        boost: None,
    });
    book.project_turbo(turbo, None);
    book.project_factory(Some(sample));
    for (id, expected) in [
        ("preset_quiet", [45, 45, 100]),
        ("preset_silent_beast", [108, 140, 175]),
        ("preset_balance", [75, 75, 125]),
        ("preset_extreme", [140, 165, 250]),
    ] {
        book.active = id.to_owned();
        let old = book.current().factory().unwrap();
        assert!(book.restore());
        assert_eq!(book.saved.values[..3], expected);
        assert_eq!(book.saved, book.project_saved(old));
        assert!(sample.permits_draft(&book.saved, &old));
        assert_eq!(
            (book.saved.turbo, book.saved.boost),
            (id != "preset_quiet", id == "preset_quiet")
        );
    }
    while book.remove_selected() {}
    assert!(book.restore_defaults());
    assert_eq!(book.saved.values[..3], [108, 140, 175]);
    assert_eq!(book.items.len(), 4);
    assert!(book.valid());
}
#[test]
fn candidate_tuning_page_and_receipts_reject_foreign_changes() {
    use openme_protocol::wire::Wire;
    let (mut a, mut s, log) = fixture(0, "editor");
    a.session.as_mut().unwrap().candidate = true;
    s.book.project_turbo(None, None);
    let mut core = openme_core_domain::Core::new(KEY, s, a).unwrap();
    let seq = WakeSequence(1);
    let mut ui = Session::attach(
        &core.attached(Target::Full, seq).unwrap(),
        KEY,
        SessionGeneration(0),
    )
    .unwrap();
    let page = ui.request_page(PageKind::Tuning, 0).unwrap();
    let Wire::PageData(d) = core.dispatch(KEY, seq, Wire::PageRequest(page)).unwrap() else {
        panic!()
    };
    let payload = Wire::PageData(d).bytes(KEY).unwrap();
    let Wire::PageData(d) = Wire::parse(&payload, KEY, 1 << 20).unwrap() else {
        panic!()
    };
    ui.receive_page(KEY, d).unwrap();
    for step in 0..4 {
        let cmd = match step {
            0 => Command::ReadTuningAuto,
            3 => Command::Manage {
                active: ui.snapshot().book.active.clone(),
                edit: TuneEdit::Restore,
            },
            1 => Command::Manage {
                active: ui.snapshot().book.active.clone(),
                edit: TuneEdit::Ceilings([180, 180, 255]),
            },
            _ => Command::ReadTuning,
        };
        let r = Frame::<Request>::decode(&ui.request(cmd).unwrap(), KEY, 1 << 20)
            .unwrap()
            .payload;
        let reply = core.execute(core.enqueue(KEY, r).unwrap()).unwrap();
        assert!(reply.outcome.accepted());
        let bytes = Frame::new(KEY, reply).encode().unwrap();
        for i in 0..3 {
            let mut bad = Frame::<Receipt>::decode(&bytes, KEY, 1 << 20)
                .unwrap()
                .payload;
            match i {
                0 => bad.snapshot.as_mut().unwrap().mode = 2,
                1 => bad.outcome = ConfigurationSaveFailed,
                _ if step == 3 => bad.snapshot.as_mut().unwrap().book.saved.values[3] = 89,
                _ if step == 1 => bad.outcome = Applied,
                _ => bad.snapshot.as_mut().unwrap().book.turbo = None,
            }
            assert!(ui.settle(&Frame::new(KEY, bad).encode().unwrap()).is_err());
        }
        ui.settle(&bytes).unwrap();
        assert!(ui.snapshot().book.valid());
        assert_eq!(ui.snapshot().book.turbo, Some([130, 130, 200]));
    }
    assert_eq!(ui.snapshot().book.ceilings, [180, 180, 255]);
    assert_eq!(log.borrow().writes, ["save", "save"]);
    assert_eq!(ui.snapshot().book.saved.values[..3], [75, 75, 125]);
}
#[test]
fn q47_saved_offsets_survive_a_new_core_and_apply_only_on_click() {
    saved_offsets_reopen(false, false);
}
#[test]
fn q61_prepared_custom_requires_exact_record_and_a_second_fresh_grant() {
    let (mut a, mut s, log) = fixture(0, "q40-ok");
    a.session.as_mut().unwrap().candidate = true;
    s.options.restore_mode = true;
    s.custom.choice = Choice::Selected(s.book.active.clone());
    let _ = send(&mut a, &mut s, Command::ReadTuning);
    let row = crate::storage::CustomRestore {
        id: s.book.active.clone(),
        running: s.prefs.running_gpu,
        tuning: s.book.saved,
        gpu: GpuPower::Keep,
        thermal: CpuThermal::Keep,
        curve: false,
        owner: None,
    };
    s.mode = 2;
    s.mode_pending = false;
    log.borrow_mut().retained = true;
    a.restore_startup_custom(&mut s, &row, false, true).unwrap();
    assert!(log.borrow().writes.is_empty() && s.mode == 2);
    log.borrow_mut().retained = false;
    a.restore_startup_custom(&mut s, &row, false, true).unwrap();
    assert_eq!(s.mode, 3);
    assert_eq!(
        log.borrow()
            .writes
            .iter()
            .filter(|&&w| w == "cpu-fans")
            .count(),
        1
    );
    assert!(!log.borrow().writes.contains(&"ec"));
}
#[test]
fn q61_missing_custom_baseline_does_not_abort_startup() {
    let (mut a, mut s, log) = fixture(0, "verified");
    a.session.as_mut().unwrap().candidate = true;
    s.options.restore_mode = true;
    s.custom.choice = Choice::Selected(s.book.active.clone());
    let record = crate::storage::CustomRestore {
        id: s.book.active.clone(),
        running: s.prefs.running_gpu,
        tuning: s.book.saved,
        gpu: GpuPower::Keep,
        thermal: CpuThermal::Keep,
        curve: false,
        owner: None,
    };
    let before = s.mode;
    a.restore_custom(&mut s, &record, false).unwrap();
    assert_eq!(log.borrow().discrete_reads.len(), 1);
    assert!(log.borrow().writes.is_empty());
    assert_eq!(s.mode, before);
    assert!(s.valid());
}
#[test]
fn q60_unknown_does_not_replace_the_last_confirmed_restore_target() {
    use crate::storage::{tests::exercise, Store};
    exercise(|root, data| {
        std::fs::remove_dir(data.join("profiles")).unwrap();
        let mut disk = Store::open(root).unwrap();
        assert!(disk.initialize_clean().unwrap());
        disk.load().unwrap();
        let key = "a".repeat(64);
        let ctrl = [11, 0, 1, 2];
        assert_eq!(disk.save_factory(&key, ctrl, 2), Save::Saved);
        let mut s = SimHost::isolated(0, KEY).unwrap().current().clone();
        s.mode = openme_model::MODE_UNKNOWN;
        s.mode_pending = true;
        assert_eq!(disk.save_factory(&key, ctrl, s.mode), Save::Blocked);
        s.low = true;
        assert_eq!(disk.persist(&Command::LowRefresh(true), &s), Save::Saved);
        drop(disk);
        let mut reopened = Store::open(root).unwrap();
        assert!(reopened.load().unwrap().1.unwrap().low_refresh);
        assert_eq!(reopened.factory_mode(&key, ctrl).unwrap().1, 2);
    });
}
#[test]
fn q48_restart_restores_exact_profile_on_battery_only_when_allowed() {
    saved_offsets_reopen(true, false);
}
#[test]
fn r31_legacy_fixed_restore_still_requires_the_exact_fresh_envelope() {
    saved_offsets_reopen(true, true);
}
fn saved_offsets_reopen(restore: bool, legacy: bool) {
    use crate::storage::{tests::exercise, Store};
    use openme_protocol::Choice;
    exercise(|root, data| {
        std::fs::remove_dir(data.join("profiles")).unwrap();
        let mut store = Store::open(root).unwrap();
        assert!(store.initialize_clean().unwrap());
        let original = store.load().unwrap().1.unwrap();
        let (mut a, mut s, log) = disk_fixture(0, "q40-clock", Some(store));
        a.session.as_mut().unwrap().candidate = true;
        s.book = original.book.clone();
        s.custom = Default::default();
        s.book.project_turbo(None, None);
        assert_eq!(send(&mut a, &mut s, Command::ReadTuning).outcome, Applied);
        let active = s.book.active.clone();
        let mut t = s.book.saved;
        t.values[4..8].copy_from_slice(&[115, 25, 1, 5]);
        t.turbo = true;
        t.boost = false;
        t.custom_fans = false;
        let save = Command::Manage {
            active: active.clone(),
            edit: TuneEdit::Save(t),
        };
        let saved = send(&mut a, &mut s, save);
        assert_eq!(saved.outcome, ConfigurationSaved, "{:?}", saved.message);
        assert!(log.borrow().writes.is_empty());
        drop(a);
        let mut disk = Store::open(root).unwrap();
        let row = disk.load().unwrap().1.unwrap();
        assert_eq!(row.book.saved, t);
        assert_eq!(row.custom.choice, Choice::Selected(active.clone()));
        assert_eq!(row.mode, original.mode);
        assert_eq!(row.applied, original.applied);
        let (mut a, mut s, log) = disk_fixture(0, "q40-clock", Some(disk));
        a.session.as_mut().unwrap().candidate = true;
        s.custom = Default::default();
        s.custom.choice = row.custom.choice;
        s.book = row.book;
        s.book.project_turbo(None, None);
        s.mode = 1;
        assert_eq!(send(&mut a, &mut s, Command::ReadTuning).outcome, Applied);
        assert_eq!(s.custom.blocked(&s.book, s.tuning_access()), None);
        assert!(log.borrow().writes.is_empty());
        assert_eq!(s.book.saved, t);
        assert_eq!(
            send(&mut a, &mut s, Command::Mode(2)).outcome,
            ReadbackConfirmed
        );
        let read = send(&mut a, &mut s, Command::ReadTuning).tuning.unwrap();
        let apply = Command::ApplyCpuFans {
            active: active.clone(),
            baseline_id: read.id,
            pl1: t.values[0] as u8,
            pl2: t.values[1] as u8,
            pl4: t.values[2] as u8,
            thermal: CpuThermal::Keep,
            fans: CpuFans::KeepFactory,
            offsets: t.offsets(),
            gpu_power: GpuPower::Super.as_ranged(),
            ramp_smooth: t.smooth,
            ramp_ms: t.values[8] as u16,
        };
        let result = send(&mut a, &mut s, apply);
        assert_eq!(result.outcome, ReadbackConfirmed, "{:?}", result.message);
        assert_eq!(s.mode, 3);
        if !restore {
            assert_eq!(
                send(&mut a, &mut s, Command::Mode(1)).outcome,
                ReadbackConfirmed
            );
            assert_eq!(s.mode, 1);
        }
        assert_eq!(s.custom.choice, Choice::Selected(active));
        assert_eq!(s.book.saved, t);
        if restore {
            drop(a);
            let mut disk = Store::open(root).unwrap();
            let saved = disk.load().unwrap().1.unwrap();
            let (pin, mode, row) = disk.factory_mode(&"a".repeat(64), [11, 0, 1, 2]).unwrap();
            assert_eq!(mode, 3);
            drop(pin);
            let mut record = row.unwrap();
            assert_eq!(record.gpu, GpuPower::Super.as_ranged());
            if legacy {
                record.gpu = GpuPower::Super;
            }
            let (mut a, mut s, log) = disk_fixture(0, "q40-clock-dc", Some(disk));
            a.session.as_mut().unwrap().candidate = true;
            s.custom = Default::default();
            s.custom.choice = saved.custom.choice;
            s.book = saved.book;
            s.book.project_turbo(None, None);
            s.mode = 1;
            assert!(!s.options.restore_mode && !s.options.battery_performance);
            a.restore_custom(&mut s, &record, false).unwrap();
            assert!(log.borrow().discrete_reads.is_empty());
            s.options.restore_mode = true;
            a.restore_custom(&mut s, &record, false).unwrap();
            assert!(log.borrow().writes.is_empty());
            s.options.battery_performance = true;
            // An exact device-bound record is a target, never evidence after EC drift.
            let mut unknown = s.clone();
            unknown.mode = openme_model::MODE_UNKNOWN;
            unknown.mode_pending = true;
            a.restore_custom(&mut unknown, &record, false).unwrap();
            assert!(a.restore_wake(&unknown).is_err());
            assert!(unknown.mode_unknown() && unknown.mode_pending);
            assert!(log.borrow().writes.is_empty());
            let mut changed = record.clone();
            changed.tuning.values[6] += 1;
            a.restore_custom(&mut s, &changed, false).unwrap();
            assert!(log.borrow().writes.is_empty());
            a.restore_custom(&mut s, &record, false).unwrap();
            assert_eq!(s.mode, 3);
            assert_eq!(s.prefs.tuning.offsets(), Some([1, 5]));
            assert_eq!(s.book.saved, t);
            assert!(a.session.as_ref().unwrap().editor.is_none());
            assert_eq!(
                log.borrow()
                    .writes
                    .iter()
                    .filter(|&&e| e == "cpu-fans")
                    .count(),
                1
            );
            // Same resident, no cold-start permission. Re-apply from the
            // confirmed transaction even after sleep withdrew applied.
            s.custom.applied = None;
            s.options.restore_mode = false;
            log.borrow_mut().writes.clear();
            s.power.supply[3].enabled = Some(true);
            let original = s.clone();
            let mut stale = s.clone();
            stale.custom.choice = Default::default();
            assert!(a.enter_sleep_office(&stale).is_err());
            assert_eq!(a.enter_sleep_office(&s), Ok(()));
            assert_eq!(log.borrow().writes, ["office"]);
            assert_eq!(s, original);
            assert_eq!(a.restore_wake(&s), Ok(3));
            assert!(log.borrow().writes.contains(&"cpu-fans"));
            log.borrow_mut().writes.clear();
            log.borrow_mut().retained = true;
            assert_eq!(a.restore_wake(&s), Ok(3));
            assert_eq!(log.borrow().writes, ["offsets"]);
            log.borrow_mut().writes.clear();
            log.borrow_mut().offsets_present = true;
            assert_eq!(a.restore_wake(&s), Ok(3));
            assert!(log.borrow().writes.is_empty());
            s.book.saved.values[6] += 1;
            assert!(a.enter_sleep_office(&s).is_err());
            assert!(a.restore_wake(&s).is_err());
            assert!(log.borrow().writes.is_empty());
            log.borrow_mut().retained = false;
            log.borrow_mut().reset_curve = true;
            let mut curve = record.clone();
            curve.curve = true;
            curve.tuning.custom_fans = true;
            s.book.saved = curve.tuning;
            s.toggles[6] = false;
            a.remember_active(Some(curve));
            s.toggles[6] = true;
            assert!(a.restore_wake(&s).is_err());
            assert!(log.borrow().writes.is_empty());
            s.toggles[6] = false;
            s.power.supply[3].enabled = Some(true);
            let original = s.clone();
            let mut stale = s.clone();
            stale.custom.choice = Default::default();
            assert!(a.enter_sleep_office(&stale).is_err());
            assert_eq!(a.enter_sleep_office(&s), Ok(()));
            assert_eq!(log.borrow().writes, ["office"]);
            assert_eq!(s, original);
            assert_eq!(a.restore_wake(&s), Ok(3));
            assert!(log.borrow().writes.contains(&"cpu-fans"));
            drop(a);
            for (fault, expected) in [("q40-clock-foreign", 1), ("q40-clock", 3)] {
                let mut disk = Store::open(root).unwrap();
                let saved = disk.load().unwrap().1.unwrap();
                let (mut a, mut s, log) = disk_fixture(0, fault, Some(disk));
                a.session.as_mut().unwrap().candidate = true;
                s.custom = Default::default();
                s.custom.choice = saved.custom.choice;
                s.book = saved.book;
                s.book.project_turbo(None, None);
                s.mode = 1;
                s.options.restore_mode = true;
                a.restore_custom(&mut s, &record, false).unwrap();
                assert_eq!(s.mode, expected);
                if expected == 1 {
                    assert!(log.borrow().writes.is_empty())
                }
            }
        }
    });
}
#[test]
fn local_tuning_crud_roundtrip_and_stale_baseline() {
    use crate::storage::{tests::exercise, Store};
    fn edit(a: &mut HardwareAdapter, s: &mut Snapshot, edit: TuneEdit) -> Receipt {
        let active = s.book.active.clone();
        send(a, s, Command::Manage { active, edit })
    }
    exercise(|root, data| {
        std::fs::remove_dir(data.join("profiles")).unwrap();
        let mut store = Store::open(root).unwrap();
        assert!(store.initialize_clean().unwrap());
        let original = store.load().unwrap().1.unwrap();
        let (mut a, mut s, log) = disk_fixture(0, "editor", Some(store));
        s.book = original.book.clone();
        s.book.project_turbo(None, None);
        a.session.as_mut().unwrap().candidate = true;
        assert_eq!(edit(&mut a, &mut s, TuneEdit::Delete).outcome, Rejected);
        assert_eq!(send(&mut a, &mut s, Command::ReadTuning).outcome, Applied);
        assert_eq!(s.book.ceilings, [155, 155, 250]);
        let first = s.book.active.clone();
        let mut t = openme_model::TuningAccess::creation_seed(s.prefs.tuning);
        t.values[..3].copy_from_slice(&[130, 130, 200]);
        assert_eq!(
            edit(&mut a, &mut s, TuneEdit::Create("本地".into(), t)).outcome,
            ConfigurationSaved
        );
        let id = s.book.active.clone();
        t.values[0] = 110;
        for op in [
            TuneEdit::Rename("方案甲".into()),
            TuneEdit::Save(t),
            TuneEdit::Ceilings([180, 180, 255]),
            TuneEdit::Select(first.clone()),
            TuneEdit::Restore,
            TuneEdit::Select(id),
        ] {
            assert_eq!(edit(&mut a, &mut s, op).outcome, ConfigurationSaved);
        }
        assert_eq!(s.book.saved, t);
        assert_eq!(
            edit(&mut a, &mut s, TuneEdit::Delete).outcome,
            ConfigurationSaved
        );
        assert_eq!(
            edit(&mut a, &mut s, TuneEdit::Delete).outcome,
            ConfigurationSaved
        );
        assert_eq!(
            edit(&mut a, &mut s, TuneEdit::RestoreDefaults).outcome,
            ConfigurationSaved
        );
        assert_eq!(
            edit(&mut a, &mut s, TuneEdit::Ceilings([181, 180, 255])).outcome,
            Rejected
        );
        s.revision.0 += 1;
        assert_eq!(edit(&mut a, &mut s, TuneEdit::Delete).outcome, Rejected);
        assert!(log.borrow().writes.is_empty());
        drop(a);
        let mut store = Store::open(root).unwrap();
        let saved = store.load().unwrap().1.unwrap();
        assert_eq!(saved.mode, original.mode);
        assert_eq!(saved.applied, original.applied);
        assert_eq!(saved.book, s.book.persistent());
        assert!(!saved.book.has_factory_inputs());
        let (mut a, mut s, _) = disk_fixture(0, "editor", Some(store));
        a.session.as_mut().unwrap().candidate = true;
        s.book = saved.book;
        s.book.project_turbo(None, None);
        assert!(s.valid());
        send(&mut a, &mut s, Command::ReadTuning);
        assert_eq!(s.book.ceilings, [180, 180, 255]);
    });
    let (mut a, mut s, _) = fixture(0, "save");
    a.session.as_mut().unwrap().candidate = true;
    send(&mut a, &mut s, Command::ReadTuning);
    let before = s.clone();
    let fail = edit(&mut a, &mut s, TuneEdit::Rename("方案乙".into()));
    assert!(fail.outcome == ConfigurationSaveFailed && fail.snapshot.is_none());
    assert_eq!(s, before);
}

#[test]
fn candidate_layouts_reopen_independently_and_require_save_receipts() {
    use crate::storage::{tests::exercise, Store};
    use openme_protocol::wire::Wire;

    exercise(|root, data| {
        std::fs::remove_dir(data.join("profiles")).unwrap();
        let mut store = Store::open(root).unwrap();
        assert!(store.initialize_clean().unwrap());
        let mut expected = store.load().unwrap().1.unwrap();
        expected.options.panel.motion = 2;
        store.save(&expected).unwrap();

        let (mut a, s, log) = disk_fixture(0, "", Some(store));
        a.session.as_mut().unwrap().candidate = true;
        let mut core = openme_core_domain::Core::new(KEY, s, a).unwrap();
        let seq = WakeSequence(1);
        let mut ui = Session::attach(
            &core.attached(Target::Full, seq).unwrap(),
            KEY,
            SessionGeneration(0),
        )
        .unwrap();
        expected.tiles = TileOrder::try_from(vec![TileId::Fan, TileId::Cpu]).unwrap();
        expected.mini.top.reverse();
        expected.mini.quick.swap(0, 5);
        expected.mini.quick[2] = None;
        expected.mini_saved = true;
        for cmd in [
            Command::Layout(expected.tiles.clone()),
            Command::SaveMini {
                layout: expected.mini.clone(),
                replace: None,
            },
        ] {
            assert!(cmd.candidate_for(ui.snapshot()));
            // The panel receives only the selected tuning preset, Core retains the full book.
            let panel_after = cmd.apply(ui.snapshot()).unwrap();
            let core_after = cmd.apply(core.current()).unwrap();
            let req = Frame::<Request>::decode(&ui.request(cmd).unwrap(), KEY, 1 << 20)
                .unwrap()
                .payload;
            let Wire::Receipt(mut reply) = core.dispatch(KEY, seq, Wire::Request(req)).unwrap()
            else {
                panic!()
            };
            assert_eq!(reply.outcome, ConfigurationSaved);
            reply.outcome = Applied;
            assert!(ui
                .settle(&Frame::new(KEY, &reply).encode().unwrap())
                .is_err());
            reply.outcome = ConfigurationSaved;
            ui.settle(&Frame::new(KEY, reply).encode().unwrap())
                .unwrap();
            assert_eq!(ui.snapshot(), &panel_after);
            assert_eq!(core.current(), &core_after);
        }
        assert_eq!(ui.snapshot().tiles, expected.tiles);
        assert_eq!(ui.snapshot().mini.effective, expected.mini);
        assert_eq!(ui.snapshot().mini.source, MiniSource::Saved);
        assert!(log.borrow().writes.is_empty());
        drop(core);
        assert_eq!(
            Store::open(root).unwrap().load().unwrap().1.unwrap(),
            expected
        );
    });
}

#[test]
fn q45_automatic_update_is_an_installed_preference_only() {
    let (mut a, mut s, log) = fixture(0, "");
    a.session.as_mut().unwrap().candidate = true;
    let automatic = || Command::Preference(Preference::Automatic);
    s.startup_access = StartupAccess::NotInstalled;
    assert_eq!(send(&mut a, &mut s, automatic()).outcome, Rejected);
    assert!(log.borrow().writes.is_empty());
    let before = s.options;
    s.startup_access = StartupAccess::Ready;
    assert_eq!(
        send(&mut a, &mut s, automatic()).outcome,
        ConfigurationSaved
    );
    assert_ne!(s.options.automatic, before.automatic);
    assert_eq!(s.options.startup, before.startup);
    assert_eq!(log.borrow().writes, ["save"]);
}
#[test]
fn q44_startup_requires_authority_and_keeps_tray_independent() {
    for fault in ["", "save"] {
        let (mut a, mut s, log) = fixture(0, fault);
        a.session.as_mut().unwrap().candidate = true;
        let startup = || Command::Preference(Preference::Startup);
        for access in [StartupAccess::NotInstalled, StartupAccess::Unconfirmed] {
            s.startup_access = access;
            assert_eq!(send(&mut a, &mut s, startup()).outcome, Rejected);
        }
        assert!(log.borrow().writes.is_empty());
        s.startup_access = StartupAccess::Ready;
        let before = s.options;
        let result = send(&mut a, &mut s, startup());
        if fault == "save" {
            assert_eq!(result.outcome, ConfigurationSaveFailed);
            assert_eq!(s.options, before);
            continue;
        }
        assert_eq!(result.outcome, ConfigurationSaved);
        assert_ne!(s.options.startup, before.startup);
        let mut tray = s.options.resident;
        tray.live = true;
        let toggle = Command::Preference(Preference::Resident(tray));
        assert_eq!(send(&mut a, &mut s, toggle).outcome, ConfigurationSaved);
        assert!(s.options.resident.live);
        assert_ne!(s.options.startup, before.startup);
        assert_eq!(send(&mut a, &mut s, startup()).outcome, ConfigurationSaved);
        assert!(s.options.resident.live);
        assert_eq!(s.options.startup, before.startup);
    }
}

#[test]
fn candidate_layouts_reject_invalid_edits_and_preserve_state_on_failure() {
    use openme_model::plugins::PluginId;
    let (mut a, mut s, log) = fixture(0, "save");
    a.session.as_mut().unwrap().candidate = true;
    let original = s.clone();
    let mut duplicate = MiniLayoutV1::default();
    duplicate.quick[1] = duplicate.quick[0];
    for cmd in [
        Command::Layout(s.tiles.add(PluginId::Mint.tile()).unwrap()),
        Command::SaveMini {
            layout: duplicate,
            replace: None,
        },
        Command::SaveMini {
            layout: MiniLayoutV1::default(),
            replace: Some(2),
        },
    ] {
        assert!(!cmd.candidate_for(&s));
        assert_eq!(send(&mut a, &mut s, cmd).outcome, Rejected);
    }
    assert!(log.borrow().writes.is_empty());
    for cmd in [
        Command::Layout(TileOrder::try_from(vec![]).unwrap()),
        Command::SaveMini {
            layout: MiniLayoutV1 {
                top: vec![],
                quick: [None; 6],
                version: 1,
            },
            replace: None,
        },
    ] {
        let reply = send(&mut a, &mut s, cmd);
        assert_eq!(reply.outcome, ConfigurationSaveFailed);
        assert!(reply.snapshot.is_none());
        assert_eq!(s, original);
    }
    assert_eq!(log.borrow().writes, ["save", "save"]);
}

#[test]
fn low_refresh_reopens_without_modifying_other_settings() {
    use crate::storage::{tests::exercise, Store};
    exercise(|root, data| {
        std::fs::remove_dir(data.join("profiles")).unwrap();
        let mut store = Store::open(root).unwrap();
        assert!(store.initialize_clean().unwrap());
        let mut expected = store.load().unwrap().1.unwrap();
        expected.low_refresh = !expected.low_refresh;
        let (mut a, mut s, _) = disk_fixture(0, "", Some(store));
        a.session.as_mut().unwrap().candidate = true;
        s.low = !expected.low_refresh;
        assert_eq!(
            send(&mut a, &mut s, Command::LowRefresh(expected.low_refresh)).outcome,
            Applied
        );
        drop(a);
        assert_eq!(
            Store::open(root).unwrap().load().unwrap().1.unwrap(),
            expected
        );
    });
}

#[test]
fn candidate_gpu_refresh_is_exact_recoverable_and_never_writes() {
    for fault in ["gpu-stage", "gpu-missing"] {
        let (mut a, mut s, log) = fixture(0, fault);
        a.session.as_mut().unwrap().candidate = true;
        s.switching.paths = 0;
        s.switching.epoch = 9;
        s.switching.writable = 0;
        if fault == "gpu-stage" {
            s.switching.status = GpuStatus::Unconfirmed
        }
        let mut core = openme_core_domain::Core::new(KEY, s.clone(), a).unwrap();
        let mut ui = Session::attach(
            &core.attached(Target::Full, WakeSequence(1)).unwrap(),
            KEY,
            SessionGeneration(0),
        )
        .unwrap();
        let req = Frame::<Request>::decode(&ui.request(Command::ReadGpu).unwrap(), KEY, 1 << 20)
            .unwrap()
            .payload;
        let pending = core.begin_display(KEY, req).unwrap();
        assert!(core
            .begin_display(KEY, request(&s, Command::ReadGpu))
            .is_err());
        let r = core.complete_display(pending).unwrap();
        let expected = if fault == "gpu-stage" {
            s.gpu_observation(Some((2, 1))).unwrap()
        } else {
            s.gpu_observation(None).unwrap()
        };
        assert_eq!(expected.switching.epoch, 10);
        assert_eq!(
            r.outcome,
            if fault == "gpu-stage" {
                ReadbackConfirmed
            } else {
                Unknown
            }
        );
        assert_eq!(core.current(), &expected);
        assert!(ui
            .adopt(&Frame::new(KEY, expected.clone()).encode().unwrap())
            .is_err());
        let bytes = Frame::new(KEY, r).encode().unwrap();
        for i in 0..5 {
            let mut bad = Frame::<Receipt>::decode(&bytes, KEY, 1 << 20)
                .unwrap()
                .payload;
            let x = bad.snapshot.as_mut().unwrap();
            match i {
                0 => x.low = !x.low,
                1 => x.switching.epoch -= 1,
                2 => x.revision = s.revision,
                3 => bad.result_facts.as_mut().unwrap().gpu_readback = Some(2),
                _ => x.brightness = 27,
            }
            assert!(ui.settle(&Frame::new(KEY, bad).encode().unwrap()).is_err());
        }
        ui.settle(&bytes).unwrap();
        assert_eq!(ui.snapshot().switching, expected.switching);
        assert!(!s.select_gpu(0).candidate_for(&s));
        assert!(log.borrow().writes.is_empty());
    }
}

#[test]
fn r31_gpu_switch_is_independent_of_unknown_performance_mode() {
    for (fault, target, hot) in [("hot-ok", 0, true), ("stage-ok", 2, false)] {
        let (mut adapter, mut s, log) = fixture(0, fault);
        adapter.session.as_mut().unwrap().candidate = true;
        s.mode = openme_model::MODE_UNKNOWN;
        s.mode_pending = true;
        s.native_modes = true;
        s.toggle_caps[6] = false;
        s.book.project_turbo(None, None);
        s.switching.writable = if hot { 7 } else { 6 };
        s.switching.igpu_lock = if hot { IgpuLock::None } else { IgpuLock::Hard };
        s.switching.paths = if hot { GpuSwitch::HYBRID } else { 0 };
        s.fans = FanTopology::Dual;
        assert!(s.valid());
        let mut exit = s.clone();
        assert!(exit.select_gpu(target).candidate_for(&exit));
        exit.switching = GpuSwitch::soft(false, true);
        assert!(Command::SetIgpuUnlock(true).apply(&exit).is_ok());
        let mut core = openme_core_domain::Core::new(KEY, s.clone(), adapter).unwrap();
        let mut ui = Session::attach(
            &core.attached(Target::Full, WakeSequence(1)).unwrap(),
            KEY,
            SessionGeneration(0),
        )
        .unwrap();
        let req =
            Frame::<Request>::decode(&ui.request(s.select_gpu(target)).unwrap(), KEY, 1 << 20)
                .unwrap()
                .payload;
        let pending = core.begin_display(KEY, req).unwrap();
        let receipt = core.complete_display(pending).unwrap();
        assert_eq!(receipt.outcome, ReadbackConfirmed);
        ui.settle(&Frame::new(KEY, receipt).encode().unwrap())
            .unwrap();
        let next = ui.snapshot();
        assert!(next.mode_unknown() && next.mode_pending && next.tuning_read_only());
        assert_eq!(
            (next.gpu, next.prefs.running_gpu),
            (target, if hot { 0 } else { 1 })
        );
        let summary = openme_protocol::diagnostics::Summary::capture(&"a".repeat(32), next);
        assert_eq!(summary.gpu_switch_mask, s.switching.writable);
        assert_eq!(summary.mode, None);
        assert!(log.borrow().writes.is_empty());
    }
}

#[test]
fn cold_stage_grants_are_authenticated_and_receipts_single_use() {
    for fault in ["stage-ok", "stage-failed"] {
        let (mut adapter, mut s, log) = fixture(0, fault);
        adapter.session.as_mut().unwrap().candidate = true;
        s.switching.writable = 6;
        s.switching.igpu_lock = IgpuLock::Hard;
        let mut core = openme_core_domain::Core::new(KEY, s.clone(), adapter).unwrap();
        let mut ui = Session::attach(
            &core.attached(Target::Full, WakeSequence(1)).unwrap(),
            KEY,
            SessionGeneration(0),
        )
        .unwrap();
        for target in [0, 3, usize::MAX] {
            let bad = s.select_gpu(target);
            assert!(ui.request(bad.clone()).is_err());
            assert!(core.begin_display(KEY, request(&s, bad)).is_err());
        }
        for mask in [1, 5, 128] {
            let mut forged = s.clone();
            forged.switching.writable = mask;
            assert!(!forged.select_gpu(0).candidate_for(&forged));
            assert!(s
                .gpu_evidence(
                    Some((1, 1)),
                    GpuSwitch {
                        writable: mask,
                        ..Default::default()
                    }
                )
                .is_err());
        }
        let original = s.select_gpu(2);
        for target in [2, 1] {
            let command = ui.snapshot().select_gpu(target);
            let req = Frame::<Request>::decode(&ui.request(command).unwrap(), KEY, 1 << 20)
                .unwrap()
                .payload;
            let pending = core.begin_display(KEY, req).unwrap();
            let receipt = core.complete_display(pending).unwrap();
            let bytes = Frame::new(KEY, receipt).encode().unwrap();
            let receipt = Frame::<Receipt>::decode(&bytes, KEY, 1 << 20)
                .unwrap()
                .payload;
            let mut forged = Frame::<Receipt>::decode(&bytes, KEY, 1 << 20)
                .unwrap()
                .payload;
            forged.snapshot.as_mut().unwrap().switching.writable = 7;
            assert!(ui
                .settle(&Frame::new(KEY, forged).encode().unwrap())
                .is_err());
            ui.settle(&bytes).unwrap();
            assert!(ui.settle(&bytes).is_err());
            assert!(ui.request(original.clone()).is_err());
            let f = receipt.result_facts.unwrap();
            assert_eq!(ui.snapshot().prefs.running_gpu, 1);
            if fault == "stage-failed" {
                assert_eq!(
                    (receipt.outcome, f.device, f.gpu_readback),
                    (Unknown, 6, None)
                );
                assert_eq!(ui.snapshot().switching.writable, 0);
                assert_eq!(ui.snapshot().switching.status, GpuStatus::Unconfirmed);
                break;
            }
            assert_eq!(
                (receipt.outcome, f.device, f.gpu_readback),
                (ReadbackConfirmed, 4, Some(1))
            );
            assert_eq!(ui.snapshot().gpu, target);
        }
        if fault == "stage-ok" {
            assert!(core.revoke_gpu_grant().unwrap());
            ui.adopt(&Frame::new(KEY, core.current().clone()).encode().unwrap())
                .unwrap();
            let mut forged = core.current().clone();
            forged.switching.writable = 6;
            forged.revision.0 += 1;
            assert!(ui
                .adopt(&Frame::new(KEY, forged).encode().unwrap())
                .is_err());
            let req =
                Frame::<Request>::decode(&ui.request(Command::ReadGpu).unwrap(), KEY, 1 << 20)
                    .unwrap()
                    .payload;
            let pending = core.begin_display(KEY, req).unwrap();
            let r = core.complete_display(pending).unwrap();
            ui.settle(&Frame::new(KEY, r).encode().unwrap()).unwrap();
            assert_eq!(ui.snapshot().switching.writable, 6);
        }
        assert!(log.borrow().writes.is_empty());
    }
}

#[test]
fn candidate_live_transition_requires_runtime_receipt_and_clears_both_grants_on_failure() {
    for fault in ["hot-ok", "hot-failed"] {
        let (mut adapter, mut s, log) = fixture(0, fault);
        adapter.session.as_mut().unwrap().candidate = true;
        for (mask, paths) in [
            (0, GpuSwitch::HYBRID),
            (6, GpuSwitch::HYBRID),
            (7, GpuSwitch::ALL),
            (7, 2),
        ] {
            assert!(s
                .gpu_evidence(
                    Some((1, 1)),
                    GpuSwitch {
                        writable: mask,
                        paths,
                        ..Default::default()
                    }
                )
                .is_err());
        }
        s.switching.writable = 7;
        s.switching.paths = GpuSwitch::HYBRID;
        let custom = Command::ApplyTuning(s.book.saved).apply(&s).unwrap();
        assert!(!custom.select_gpu(0).candidate_for(&custom));
        let mut core = openme_core_domain::Core::new(KEY, s, adapter).unwrap();
        let mut ui = Session::attach(
            &core.attached(Target::Mini, WakeSequence(1)).unwrap(),
            KEY,
            SessionGeneration(0),
        )
        .unwrap();
        for target in [0, 1] {
            let cmd = ui.snapshot().select_gpu(target);
            let req = Frame::<Request>::decode(&ui.request(cmd).unwrap(), KEY, 1 << 20)
                .unwrap()
                .payload;
            let p = core.begin_display(KEY, req).unwrap();
            let receipt = core.complete_display(p).unwrap();
            let facts = receipt.result_facts.as_ref().unwrap();
            if fault == "hot-ok" {
                assert_eq!(
                    (receipt.outcome, facts.device, facts.gpu_readback),
                    (ReadbackConfirmed, 4, Some(2))
                );
            } else {
                assert_eq!(
                    (receipt.outcome, facts.device, facts.gpu_readback),
                    (Unknown, 6, None)
                );
            }
            let bytes = Frame::new(KEY, receipt).encode().unwrap();
            let mut bad = Frame::<Receipt>::decode(&bytes, KEY, 1 << 20)
                .unwrap()
                .payload;
            bad.result_facts.as_mut().unwrap().gpu_readback = Some(1);
            assert!(ui.settle(&Frame::new(KEY, bad).encode().unwrap()).is_err());
            ui.settle(&bytes).unwrap();
            let v = ui.snapshot();
            if fault == "hot-failed" {
                assert_eq!(
                    (v.switching.status, v.switching.writable, v.switching.paths),
                    (GpuStatus::Unconfirmed, 0, 0)
                );
                assert_eq!((v.gpu, v.prefs.running_gpu), (1, 1));
                break;
            }
            assert_eq!((v.gpu, v.prefs.running_gpu), (target, target));
        }
        if fault == "hot-ok" {
            assert!(core.revoke_gpu_grant().unwrap());
            ui.adopt(&Frame::new(KEY, core.current().clone()).encode().unwrap())
                .unwrap();
            assert_eq!(
                (
                    ui.snapshot().switching.paths,
                    ui.snapshot().switching.writable
                ),
                (0, 0)
            );
            let r = Frame::<Request>::decode(&ui.request(Command::ReadGpu).unwrap(), KEY, 1 << 20)
                .unwrap()
                .payload;
            let p = core.begin_display(KEY, r).unwrap();
            ui.settle(
                &Frame::new(KEY, core.complete_display(p).unwrap())
                    .encode()
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(
                (
                    ui.snapshot().switching.paths,
                    ui.snapshot().switching.writable
                ),
                (GpuSwitch::HYBRID, 7)
            );
        }
        assert!(log.borrow().writes.is_empty());
    }
}

#[test]
fn switches_require_caps_and_confirmed_results() {
    for i in 0..9 {
        let (mut a, mut s, log) = fixture(0, "switch");
        a.session.as_mut().unwrap().candidate = true;
        s.toggle_caps[i] = false;
        let before = s.clone();
        assert!(!Command::Toggle(i).candidate_for(&s));
        assert!(Command::Toggle(i).apply(&s).is_err());
        assert_eq!(send(&mut a, &mut s, Command::Toggle(i)).outcome, Rejected);
        assert_eq!(s, before);
        assert!(log.borrow().writes.is_empty());
        s.toggle_caps[i] = true;
        let expected = Command::Toggle(i).apply(&s).unwrap();
        assert_eq!(send(&mut a, &mut s, Command::Toggle(i)).outcome, Applied);
        assert_eq!(s, expected);
        assert!(!s.toggles[8]);
        assert_eq!(
            log.borrow().writes,
            [if i == 5 { "save" } else { "switch" }]
        );
        if i == 5 {
            assert_eq!(send(&mut a, &mut s, Command::TestOsd).outcome, Rejected)
        }
    }
    for i in 0..9 {
        let (mut a, mut s, _) = fixture(0, "save");
        a.session.as_mut().unwrap().candidate = true;
        let old = s.clone();
        assert_eq!(
            send(&mut a, &mut s, Command::Toggle(i)).outcome,
            if i == 5 {
                ConfigurationSaveFailed
            } else {
                Unknown
            }
        );
        assert_eq!(s, old)
    }
}
#[test]
fn q64_unconfirmed_factory_switch_does_not_publish_or_save_a_target() {
    let (mut a, mut s, log) = fixture(0, "factory-unconfirmed");
    a.session.as_mut().unwrap().candidate = true;
    let before = s.clone();
    let reply = send(&mut a, &mut s, Command::Mode(2));
    assert_eq!(reply.outcome, Unknown);
    assert!(reply.snapshot.is_none());
    assert_eq!(s, before);
    assert_eq!(log.borrow().writes, ["ec"]);
}

#[test]
fn confirmed_mode_updates_clamp_even_when_save_fails() {
    let (mut a, mut s, _) = fixture(0, "save-mode");
    a.session.as_mut().unwrap().candidate = true;
    let r = send(&mut a, &mut s, Command::Mode(2));
    assert_eq!(r.outcome, ReadbackConfirmed);
    assert!(r.message.is_some());
    assert!(s.toggles[6]);
    assert_eq!(s.mode, 2);
}

#[test]
fn icc_and_acm_require_directory_then_confirmed_stop_and_save() {
    for select in [Command::SelectIcc(IccId(1)), Command::SetAcm(true)] {
        for fault in ["matrix", "save", "stale-icc", ""] {
            let (mut adapter, mut state, log) = fixture(0, fault);
            adapter.session.as_mut().unwrap().candidate = true;

            assert!(send(&mut adapter, &mut state, select.clone())
                .snapshot
                .is_none());
            assert!(log.borrow().writes.is_empty());
            state.prefs.filter = true;
            state.color_status = openme_model::ColorStatus {
                matrix: openme_model::ColorStage::Confirmed,
                gamma: openme_model::ColorStage::Unavailable,
            };
            assert!(send(&mut adapter, &mut state, Command::ReadIcc)
                .icc_catalog
                .is_some());
            let reply = send(&mut adapter, &mut state, select.clone());
            let writes = &log.borrow().writes;
            match fault {
                "stale-icc" => assert_eq!(*writes, ["icc"]),
                "matrix" => assert_eq!(*writes, ["icc", "color"]),
                "save" => assert_eq!(*writes, ["icc", "color", "save"]),
                _ => {
                    assert_eq!(*writes, ["icc", "color", "save", "icc"]);
                    assert!(state.icc_status.filter_forced_off && !state.prefs.filter);
                }
            }
            assert_eq!(reply.snapshot.is_some(), fault.is_empty());
        }
    }
}

#[test]
fn q40_wire_settlements_bind_read_and_reject_replay() {
    use openme_protocol::wire::Wire;
    for (fault, outcome) in [
        ("q40-ok", ReadbackConfirmed),
        ("q40-gpu", ReadbackConfirmed),
        ("q40-clock", ReadbackConfirmed),
        ("q40-clock-restore", ReadbackConfirmed),
        ("q40-clock-lost", ReadbackConfirmed),
        ("q40-busy", Busy),
        ("q40-reject", Rejected),
        ("q40-unknown", Unknown),
    ] {
        let (mut a, mut s, log) = fixture(0, fault);
        a.session.as_mut().unwrap().candidate = true;
        if outcome != ReadbackConfirmed {
            s.mode = 2;
        }
        if outcome == ReadbackConfirmed {
            s.book.saved.custom_fans = true;
            if fault.starts_with("q40-clock") {
                s.book.saved.values[4..8].copy_from_slice(&[115, 25, 1, 5]);
                s.book.saved.turbo = true;
                s.book.saved.boost = false;
            } else if fault == "q40-gpu" {
                s.book.saved.values[4..8].copy_from_slice(&[115, 10, 55, 100]);
                s.book.saved.turbo = false;
                s.book.saved.boost = true;
            }
        }
        s.book.project_turbo(None, None);
        let mut core = openme_core_domain::Core::new(KEY, s, a).unwrap();
        let seq = WakeSequence(1);
        let mut ui = Session::attach(
            &core.attached(Target::Full, seq).unwrap(),
            KEY,
            SessionGeneration(0),
        )
        .unwrap();
        let page = ui.request_page(PageKind::Tuning, 0).unwrap();
        let Wire::PageData(data) = core.dispatch(KEY, seq, Wire::PageRequest(page)).unwrap() else {
            panic!()
        };
        ui.receive_page(KEY, data).unwrap();
        let request = |ui: &mut Session, cmd| {
            Frame::<Request>::decode(&ui.request(cmd).unwrap(), KEY, 1 << 20)
                .unwrap()
                .payload
        };
        if outcome == ReadbackConfirmed {
            for cmd in [Command::ReadTuning, Command::Mode(2)] {
                let r = request(&mut ui, cmd);
                let reply = core.execute(core.enqueue(KEY, r).unwrap()).unwrap();
                assert!(reply.outcome.accepted());
                ui.settle(&Frame::new(KEY, reply).encode().unwrap())
                    .unwrap();
            }
            assert_eq!(ui.snapshot().mode, 2);
            assert_eq!(log.borrow().writes.first(), Some(&"ec"));
            log.borrow_mut().writes.clear();
        }
        let r = request(&mut ui, Command::ReadTuning);
        let baseline_id = r.request_id.0;
        let reply = core.execute(core.enqueue(KEY, r).unwrap()).unwrap();
        ui.settle(&Frame::new(KEY, reply).encode().unwrap())
            .unwrap();
        let saved = ui.snapshot().book.saved;
        let cmd = Command::ApplyCpuFans {
            active: ui.snapshot().book.active.clone(),
            baseline_id,
            pl1: saved.values[0] as u8,
            pl2: saved.values[1] as u8,
            pl4: saved.values[2] as u8,
            thermal: CpuThermal::Keep,
            fans: CpuFans::KeepFactory,
            offsets: saved.offsets(),
            gpu_power: if fault.starts_with("q40-clock") {
                GpuPower::Super.as_ranged()
            } else if fault == "q40-gpu" {
                GpuPower::Dynamic(10).as_ranged()
            } else {
                GpuPower::Keep
            },
            ramp_smooth: saved.smooth,
            ramp_ms: saved.values[8] as u16,
        };
        assert!(
            cmd.candidate_for(ui.snapshot()),
            "first request {fault}, mode={}, base/boost={:?}",
            ui.snapshot().mode,
            &saved.values[4..=5]
        );
        let r = request(&mut ui, cmd.clone());
        let reply = if outcome == Busy {
            core.busy_operation(KEY, r).unwrap()
        } else {
            core.execute(core.enqueue(KEY, r).unwrap()).unwrap()
        };
        assert_eq!(reply.outcome, outcome, "{fault} {:?}", reply.message);
        let bytes = Frame::new(KEY, reply).encode().unwrap();
        let decoded = || {
            Frame::<Receipt>::decode(&bytes, KEY, 1 << 20)
                .unwrap()
                .payload
        };
        let mut bad = decoded();
        if let Some(snapshot) = &mut bad.snapshot {
            snapshot.prefs.tuning.values[6] += 5;
        } else {
            bad.snapshot = Some(ui.snapshot().clone());
        }
        assert!(ui.settle(&Frame::new(KEY, bad).encode().unwrap()).is_err());
        if outcome != Busy {
            for field in 0..7 {
                let mut bad = decoded();
                let f = bad.result_facts.as_mut().unwrap().tuning.as_mut().unwrap();
                match field {
                    0 => f.baseline_id += 1,
                    1 => f.fans ^= 1,
                    2 => f.thermal ^= 1,
                    3 => {
                        f.gpu_power = if f.gpu_power == GpuPower::Super {
                            GpuPower::Keep
                        } else {
                            GpuPower::Super
                        }
                    }
                    6 => {
                        f.clocks = if f.clocks == ClockResult::Idle {
                            ClockResult::Confirmed
                        } else {
                            ClockResult::Idle
                        }
                    }
                    4 => {
                        f.failed_stage = if outcome == Unknown {
                            None
                        } else {
                            Some(TuningStage::Gpu)
                        }
                    }
                    _ => f.recovery = 9,
                }
                assert!(ui.settle(&Frame::new(KEY, bad).encode().unwrap()).is_err());
            }
        }
        ui.settle(&bytes).unwrap();
        assert_eq!(core.tuning_uncertain(), outcome == Unknown);
        if fault == "q40-gpu" {
            let actual = ui.snapshot().prefs.tuning;
            assert_eq!(&actual.values[4..6], &[115, 10]);
            assert_eq!(actual.values[6..8], [0, 0]);
            assert!(actual.boost && !actual.turbo);
        }
        if outcome == ReadbackConfirmed {
            assert!(ui.snapshot().book.saved.custom_fans);
            assert!(!ui.snapshot().prefs.tuning.custom_fans);
        }
        if fault.starts_with("q40-clock") {
            let live = ui.snapshot();
            assert_eq!(live.custom_targets.tgp, Some(140));
            assert_eq!(live.custom_targets.pl1, Some(saved.values[0] as u8));
            assert_eq!(live.custom.applied.is_some(), fault == "q40-clock");
            assert_eq!(
                live.prefs.tuning.offsets(),
                (fault == "q40-clock").then_some([1, 5])
            );
            if fault == "q40-clock" {
                assert!(core.forget_clocks().unwrap());
                ui.adopt(&Frame::new(KEY, core.current().clone()).encode().unwrap())
                    .unwrap();
                assert!(ui.snapshot().custom.applied.is_none());
                assert_eq!(ui.snapshot().custom_targets.tgp, Some(140));
            }
        }
        if fault == "q40-gpu" || fault.starts_with("q40-clock") {
            // An in-place edit needs a fresh read. Both the client and the
            // owning queue reject replay of the previous powered request.
            assert_eq!(ui.snapshot().mode, 3);
            assert!(ui.request(cmd.clone()).is_err());
            let r = Request {
                command: cmd,
                revision: core.current().revision,
                request_id: RequestId(core.last_id().0 + 1),
            };
            assert!(core.enqueue(KEY, r).is_err());
        } else {
            let r = request(&mut ui, cmd);
            let replay = core.execute(core.enqueue(KEY, r).unwrap()).unwrap();
            assert_eq!(replay.outcome, Rejected);
            ui.settle(&Frame::new(KEY, replay).encode().unwrap())
                .unwrap();
        }
        assert_eq!(log.borrow().writes.len(), usize::from(outcome != Busy));
        if outcome == Unknown {
            assert_ne!(core.current().mode, 3);
            assert!(core.unplug_protect().unwrap());
            assert_eq!(core.current().mode, 1);
            ui.adopt(&Frame::new(KEY, core.current().clone()).encode().unwrap())
                .unwrap();
            assert!(!core.tuning_uncertain());
        }
    }
}
#[test]
fn q41_igpu_requires_confirmed_balance_and_valid_original_grant() {
    let (_, initial, _) = fixture(0, "");
    let mut s = Command::ApplyTuning(initial.book.saved)
        .apply(&initial)
        .unwrap();
    s.switching = GpuSwitch::soft(true, true);
    s.gpu = 1;
    s.prefs.running_gpu = 1;
    let cmd = Command::Gpu {
        target: 0,
        expected: 1,
        running: 1,
        epoch: s.switching.epoch,
    };
    assert!(s.valid());
    assert!(!cmd.candidate_for(&s));
    assert!(cmd.balance_before_igpu(&s));
    let balanced = Command::Mode(1).apply(&s).unwrap();
    assert!(cmd.candidate_for(&balanced));
    assert!(!cmd.balance_before_igpu(&balanced));
    s.switching.epoch += 1;
    assert!(!cmd.balance_before_igpu(&s));
    s.switching = GpuSwitch::soft(false, true);
    assert!(!cmd.balance_before_igpu(&s));
}

#[test]
fn v71_cpu_only_requires_a_slot_and_blocks_failed_balance() {
    let (_, s, _) = fixture(0, "");
    let mut s = Command::ApplyTuning(s.book.saved).apply(&s).unwrap();
    assert!(s.custom.needs_discrete());
    s.gpu = 0;
    s.prefs.running_gpu = 0;
    s.switching = GpuSwitch {
        epoch: 1,
        status: GpuStatus::BalanceFailed,
        ..Default::default()
    };
    assert!(s.valid());
    let select = Command::Manage {
        active: s.book.active.clone(),
        edit: TuneEdit::Select("preset_quiet".into()),
    };
    let mut s = select.apply(&s).unwrap();
    s.book.saved = Tuning::preset(0);
    let cmd = Command::ApplyCpuFans {
        active: s.book.active.clone(),
        baseline_id: 1,
        pl1: 25,
        pl2: 40,
        pl4: 75,
        thermal: CpuThermal::Keep,
        fans: CpuFans::KeepFactory,
        offsets: None,
        gpu_power: GpuPower::Keep,
        ramp_smooth: true,
        ramp_ms: 2000,
    };
    assert!(s.valid() && !s.book.current().needs_discrete());
    let recovered = Command::Mode(1).apply(&s).unwrap();
    assert!(recovered.valid() && cmd.candidate_for(&recovered));
    assert!(cmd.apply(&recovered).unwrap().valid());
    for status in [GpuStatus::BalanceFailed, GpuStatus::Unconfirmed] {
        let mut blocked = if status == GpuStatus::BalanceFailed {
            s.clone()
        } else {
            recovered.clone()
        };
        blocked.switching.status = status;
        assert!(blocked.valid());
        assert_eq!(
            cmd.candidate_for(&blocked),
            status == GpuStatus::Unconfirmed
        );
        if status == GpuStatus::BalanceFailed {
            assert!(matches!(
                cmd.apply_request(&blocked),
                Err(DomainError::Peer("GPU readback required"))
            ));
        } else {
            assert!(cmd.apply(&blocked).is_ok());
        }
        assert!(Command::Manage {
            active: blocked.book.active.clone(),
            edit: TuneEdit::Save(blocked.book.saved)
        }
        .apply(&blocked)
        .is_ok());
    }
}

#[test]
fn pending_clock_after_asleep_mode_change_rechecks_before_applying() {
    for (blocked, cooling) in [
        (false, None),
        (true, None),
        (false, Some(true)),
        (false, Some(false)),
    ] {
        let (mut a, mut s, log) = fixture(
            0,
            if blocked {
                "q40-clock-blocked"
            } else {
                "q40-clock"
            },
        );
        a.session.as_mut().unwrap().candidate = true;
        s.mode = 3;
        s.book.saved.values[4..8].copy_from_slice(&[115, 25, 1, 5]);
        s.book.saved.turbo = true;
        s.book.saved.boost = false;
        s.book.saved.custom_fans = true;
        s.book.project_turbo(None, None);
        log.borrow_mut().pending_clock = true;
        let mode = send(&mut a, &mut s, Command::Mode(2));
        assert_eq!(mode.outcome, ReadbackConfirmed);
        assert!(a.restore_clocks(false).is_err());
        assert_eq!(s.mode, 2);
        log.borrow_mut().writes.clear();
        let read = send(&mut a, &mut s, Command::ReadTuning);
        let baseline = read.tuning.unwrap();
        assert!(baseline.sample.unwrap().gpu_power_ready);
        let t = s.book.saved;
        assert_eq!(t.offsets(), Some([1, 5]));
        let cmd = Command::ApplyCpuFans {
            active: s.book.active.clone(),
            baseline_id: baseline.id,
            pl1: t.values[0] as u8,
            pl2: t.values[1] as u8,
            pl4: t.values[2] as u8,
            thermal: CpuThermal::Keep,
            fans: CpuFans::KeepFactory,
            offsets: t.offsets(),
            gpu_power: GpuPower::Super.as_ranged(),
            ramp_smooth: t.smooth,
            ramp_ms: t.values[8] as u16,
        };
        log.borrow_mut().refused_cooling = cooling;
        let reply = send(&mut a, &mut s, cmd.clone());
        let facts = reply
            .result_facts
            .as_ref()
            .unwrap()
            .tuning
            .as_ref()
            .unwrap();
        if let Some(ok) = cooling {
            assert_eq!(reply.outcome, Rejected);
            assert_eq!(facts.prior_clocks_restored, Some(true));
            assert_eq!(facts.recovery, if ok { 1 } else { 2 });
            assert!(!facts.attempted && facts.failed_stage.is_none());
            assert_eq!(log.borrow().writes, ["restore"]);
            assert_eq!(s.mode, 2);
        } else if blocked {
            assert_eq!(facts.prior_clocks_restored, Some(false));
            assert_eq!(reply.outcome, Rejected);
            let e = a.session.as_ref().unwrap();
            assert!(e.editor.is_some(), "rejection lost editing permissions");
            assert!(e.write_baseline.is_none());
            assert_eq!(send(&mut a, &mut s, cmd).outcome, Rejected);
            assert!(log.borrow().writes.is_empty());
            assert_eq!(s.mode, 2);
        } else {
            assert_eq!(reply.outcome, ReadbackConfirmed, "{:?}", reply.message);
            assert_eq!(log.borrow().writes, ["restore", "cpu-fans"]);
            assert_eq!(s.mode, 3);
        }
    }
}

#[test]
fn q72_handoff_filter_preflight_and_failed_recheck() {
    use openme_protocol::wire::{Quick, Wire};
    for fault in ["", "filter", "inflight", "save", "matrix", "identity"] {
        let (mut a, mut s, log) = fixture(0, fault);
        a.session.as_mut().unwrap().candidate = true;
        if matches!(fault, "filter" | "inflight" | "save" | "matrix") {
            s.prefs.filter = true;
            s.color_status.matrix = openme_model::ColorStage::Confirmed;
            s.color_status.gamma = openme_model::ColorStage::Confirmed;
            s.options.restore_filter = true;
        }
        let mut wire = serde_json::to_value(&s).unwrap();
        assert_eq!(wire["Options"]["panel"]["sample_ms"], 1000);
        assert!(serde_json::from_value::<Snapshot>(wire.clone()).is_ok());
        wire["Options"]["panel"]
            .as_object_mut()
            .unwrap()
            .remove("sample_ms");
        assert!(serde_json::from_value::<Snapshot>(wire).is_err());
        let mut core = openme_core_domain::Core::new(KEY, s, a).unwrap();
        let seq = WakeSequence(1);
        let mut client = Session::attach(
            &core.attached(Target::Full, seq).unwrap(),
            KEY,
            SessionGeneration(0),
        )
        .unwrap();
        for active in [false, true] {
            let q = Quick::Hardware {
                active,
                expected: client.snapshot().revision,
            };
            let cmd = q.command(client.snapshot()).unwrap();
            let req = Frame::<Request>::decode(&client.request(cmd).unwrap(), KEY, 1 << 20)
                .unwrap()
                .payload;
            let Wire::Receipt(r) = core.dispatch(KEY, seq, Wire::Request(req)).unwrap() else {
                panic!()
            };
            let outcome = client
                .settle(&Frame::new(KEY, r).encode().unwrap())
                .unwrap()
                .outcome;
            let s = client.snapshot();
            assert_eq!(s.hardware, core.current().hardware);
            let calls = &log.borrow().writes;
            if !active && matches!(fault, "inflight" | "matrix" | "save") {
                assert!(!s.released() && !outcome.accepted());
                assert_eq!(s.prefs.filter, fault != "save");
                assert_eq!(
                    calls.len(),
                    match fault {
                        "inflight" => 0,
                        "matrix" => 1,
                        _ => 2,
                    }
                );
                break;
            }
            assert!(q.command(s).is_err());
            if !active {
                assert!(s.released() && !s.prefs.filter);
                assert_eq!(log.borrow().key_returns, 1);
                if fault == "filter" {
                    assert_eq!(calls, &["color", "save", "relinquish"]);
                    assert!(s.options.restore_filter);
                } else {
                    assert_eq!(calls, &["relinquish"]);
                }
                for c in [
                    Command::Mode(0),
                    Command::Battery(60),
                    Command::Toggle(8),
                    Command::Toggle(6),
                    Command::Filter(true),
                    Command::ReadTuning,
                    Command::ReadTuningAuto,
                    Command::Brightness(50),
                    Command::LowRefresh(true),
                    Command::ReadGpu,
                ] {
                    assert!(!c.candidate_for(s) && c.apply(s).is_err());
                }
                for c in [
                    Command::ReadIcc,
                    Command::Toggle(5),
                    Command::Toggle(7),
                    Command::LowRefresh(false),
                    Command::Preference(Preference::SampleInterval(500)),
                    Command::Power(PowerCommand::ReadPower),
                ] {
                    assert!(c.released_allowed());
                }
                check_mini_position_preferences(s);
                assert_eq!(s.switching.writable, 0);
                let mut bad = Command::Hardware {
                    active: true,
                    expected: s.revision,
                }
                .apply(s)
                .unwrap();
                assert!(s.verify_control(true, ReadbackConfirmed, &bad).is_ok());
                bad.options.panel.sample_ms = 5000;
                assert!(s.verify_control(true, ReadbackConfirmed, &bad).is_err());
            } else {
                assert_eq!(s.released(), fault == "identity");
                assert_eq!(outcome.accepted(), fault != "identity");
                assert!(calls.contains(&"observe"));
                assert!(!calls.contains(&"battery"));
            }
        }
    }
}

#[test]
fn q72_active_recheck_rejects_filter_and_withdraws_on_identity_loss() {
    for fault in ["filter", "identity", ""] {
        let (mut a, mut s, log) = fixture(0, fault);
        a.session.as_mut().unwrap().candidate = true;
        if fault == "filter" {
            s.prefs.filter = true;
            s.color_status.matrix = openme_model::ColorStage::Confirmed;
            s.color_status.gamma = openme_model::ColorStage::Confirmed;
        } else {
            s.mode = openme_model::MODE_UNKNOWN;
            s.mode_pending = true;
        }
        let cmd = Command::Hardware {
            active: true,
            expected: s.revision,
        };
        let outcome = send(&mut a, &mut s, cmd).outcome;
        assert_eq!(log.borrow().key_returns, usize::from(fault == "identity"));
        match fault {
            "filter" => {
                assert_eq!(outcome, Rejected);
                assert!(!s.released() && log.borrow().writes.is_empty());
            }
            "identity" => {
                assert_eq!(outcome, Unknown);
                assert!(s.released() && s.mode_unknown());
                assert_eq!(log.borrow().writes, ["relinquish", "observe", "relinquish"]);
            }
            _ => {
                assert_eq!(outcome, ReadbackConfirmed);
                assert!(!s.released() && !s.mode_pending && s.mode == 1);
                assert_eq!(log.borrow().writes, ["relinquish", "observe"]);
            }
        }
    }
}

#[test]
fn q72_local_edits_after_release_never_reissue_write_authority() {
    let (mut a, mut s, log) = fixture(0, "editor");
    a.session.as_mut().unwrap().candidate = true;
    assert_eq!(send(&mut a, &mut s, Command::ReadTuning).outcome, Applied);
    let expected = s.revision;
    assert_eq!(
        send(
            &mut a,
            &mut s,
            Command::Hardware {
                active: false,
                expected
            }
        )
        .outcome,
        ReadbackConfirmed
    );
    let dc = Command::Preference(Preference::BatteryPerformance);
    assert!(!dc.candidate_for(&s));
    assert_eq!(send(&mut a, &mut s, dc).outcome, Rejected);
    let mut draft = openme_model::TuningAccess::creation_seed(s.prefs.tuning);
    draft.values[..3].copy_from_slice(&[130, 130, 200]);
    for edit in [
        TuneEdit::Create("只存本地".into(), draft),
        TuneEdit::Rename("本地乙".into()),
        TuneEdit::Ceilings([180, 180, 255]),
        TuneEdit::Save(draft),
    ] {
        let active = s.book.active.clone();
        assert_eq!(
            send(&mut a, &mut s, Command::Manage { active, edit }).outcome,
            ConfigurationSaved
        );
        let engine = a.session.as_ref().unwrap();
        assert!(s.released() && engine.editor.is_none() && engine.write_baseline.is_none());
    }
    draft.values[6] = 10;
    let active = s.book.active.clone();
    assert_eq!(
        send(
            &mut a,
            &mut s,
            Command::Manage {
                active,
                edit: TuneEdit::Save(draft)
            }
        )
        .outcome,
        Rejected
    );
    assert_eq!(
        log.borrow().writes,
        ["relinquish", "save", "save", "save", "save"]
    );
}

#[test]
fn dc_power_native_persistence_requires_policy_and_atomic_config_success() {
    use crate::storage::{tests::exercise, DcChange, Store};
    use std::{fs, io, path::Path};
    thread_local! { static EVENTS: RefCell<Vec<(bool,bool)>> = const { RefCell::new(Vec::new()) }; }
    fn fake(_: &Path, enabled: bool) -> io::Result<DcChange> {
        Ok(DcChange::new(
            enabled.then_some("仅电池子项"),
            move |committed| {
                EVENTS.with(|v| v.borrow_mut().push((enabled, committed)));
            },
        ))
    }
    exercise(|root, data| {
        fs::remove_dir(data.join("profiles")).unwrap();
        let mut store = Store::open(root).unwrap();
        assert!(store.initialize_clean().unwrap());
        store.bind_dc_policy(fake);
        let mut s = fixture(0, "").1;
        s.options.battery_performance = false;
        store.start_dc_policy(&s);
        let cmd = Command::Preference(Preference::BatteryPerformance);
        let next = cmd.apply(&s).unwrap();
        assert_eq!(s.low, next.low);
        let pending = data.join("openme-config.pending");
        fs::write(&pending, b"busy").unwrap();
        assert_eq!(store.persist(&cmd, &next), Save::Failed);
        assert!(!store.committed().unwrap().options.battery_performance);
        fs::remove_file(pending).unwrap();
        assert_eq!(store.persist(&cmd, &next), Save::Saved);
        assert_eq!(store.dc_notice, Some("仅电池子项"));
        store.start_dc_policy(&next);
        assert!(store.committed().unwrap().options.battery_performance);
        store.bind_dc_policy(|_, _| Err(io::Error::other("rollback required")));
        assert_eq!(store.persist(&cmd, &s), Save::Failed);
        assert!(store.committed().unwrap().options.battery_performance);
        EVENTS.with(|v| {
            assert_eq!(
                *v.borrow(),
                [(false, true), (true, false), (true, true), (true, true)]
            )
        });
    });
}
#[test]
fn q74_panel_full_protocol_and_separate_channels() {
    use crate::{
        board::PanelChannel,
        storage::{tests::exercise, Store},
    };
    use std::cell::Cell;
    #[derive(Default)]
    struct Trace {
        mode: Cell<Option<usize>>,
        other_device: Cell<bool>,
        no_supply: Cell<bool>,
        drift: Cell<bool>,
        camera: Cell<Option<bool>>,
        ac: Cell<bool>,
        writes: Cell<u8>,
        timeout: Cell<bool>,
        ptp: Cell<bool>,
        ptp_fail: Cell<bool>,
        attempts: Cell<u8>,
        changed: Cell<bool>,
        mux: Cell<bool>,
        missing: Cell<bool>,
        sent: Cell<usize>,
        filter: Cell<bool>,
        fail_close: Cell<bool>,
    }
    struct Fake(PanelRoute, Rc<Trace>);
    impl PanelChannel for Fake {
        fn inspect_camera(&mut self) -> Result<bool, openme_protocol::CameraProbe> {
            self.1
                .camera
                .get()
                .ok_or(openme_protocol::CameraProbe::NoCamera)
        }
        fn set_camera(&self, old: bool) -> Result<(), &'static str> {
            if self.1.camera.get() != Some(old) || self.1.timeout.get() {
                return Err("camera unavailable");
            }
            self.1.camera.set(Some(!old));
            Ok(())
        }
        fn prepare(&mut self) -> openme_protocol::PanelRead {
            let mut read = openme_protocol::PanelRead::default();
            if self.0 == PanelRoute::External && self.1.ac.get() {
                read.display = openme_protocol::DisplayTopology::Integrated;
            }
            read
        }
        fn mux(&self) -> PanelMux {
            PanelMux {
                selected_discrete: (!self.1.missing.get()).then(|| self.1.mux.get()),
                running_discrete: Some(false),
            }
        }
        fn send(&self, action: PanelAction) -> bool {
            assert_eq!(self.0, PanelRoute::Mrid6);
            self.1.sent.set(self.1.sent.get() + 1);
            if let PanelAction::SetMux(target) = action {
                if !self.1.timeout.get() {
                    self.1.mux.set(target);
                }
            }
            true
        }
        fn family(&self) -> PanelRoute {
            self.0
        }
        fn valid(&self) -> bool {
            !self.1.changed.get()
        }
        fn t140_restore_key(&self) -> Option<String> {
            (self.0 == PanelRoute::T140 && self.valid()).then(|| {
                if self.1.other_device.get() {
                    "b".repeat(64)
                } else {
                    "a".repeat(64)
                }
            })
        }
        fn live_mode(&self) -> Option<usize> {
            let mode = self.1.mode.get();
            if self.1.drift.replace(false) {
                self.1.mode.set(Some(1));
            }
            mode
        }
        fn select_mode(&self, n: usize) -> bool {
            self.1.writes.set(self.1.writes.get() + 1);
            if self.1.timeout.get() {
                return false;
            }
            self.1.mode.set(Some(n));
            true
        }
        fn online(&self) -> Option<bool> {
            (!self.1.no_supply.get()).then(|| self.1.ac.get())
        }
        fn state(&self, i: usize) -> Option<bool> {
            match i {
                0 => Some(self.1.ptp.get()),
                1 | 4 | 7 => Some(false),
                _ => None,
            }
        }
        fn set(&self, i: usize, on: bool) -> bool {
            if i == 0 {
                self.1.attempts.set(self.1.attempts.get() + 1);
                if !self.1.ptp_fail.get() {
                    self.1.ptp.set(on);
                }
            }
            true
        }
        fn drain(&mut self) {}
        fn observe(&mut self, _: Demand) -> BoardValues {
            BoardValues {
                rpm: [Some(0), None],
                battery: Some(82),
                plugged: Some(true),
                ..Default::default()
            }
        }
    }
    struct Os {
        high: Cell<bool>,
        index: RefCell<Vec<(PolicyKey, bool, u32)>>,
    }
    impl crate::board::Switches for Os {
        fn state(&self, _: usize) -> Option<bool> {
            None
        }
        fn set(&self, _: usize, _: bool) -> bool {
            false
        }
        fn camera(&self) -> Option<(String, bool)> {
            panic!("no EC camera")
        }
        fn enable_camera(&self, _: &str) -> bool {
            unreachable!()
        }
        fn power(&self, link: bool) -> Option<PowerSnapshot> {
            let scheme = if self.high.get() {
                Scheme::Performance
            } else {
                Scheme::Balanced
            };
            Some(PowerSnapshot::system(
                Scheme::ALL.map(Scheme::plan).into(),
                scheme.id().into(),
                link,
            ))
        }
        fn active_is(&self, id: &str) -> bool {
            self.power(false).unwrap().active_plan == id
        }
        fn activate(&self, id: &str, expected: &str) -> bool {
            if !self.active_is(expected) {
                return false;
            }
            self.high.set(id == Scheme::Performance.id());
            true
        }
        fn index(&self, _: &str, k: PolicyKey, ac: bool) -> Option<u32> {
            Some(
                self.index
                    .borrow()
                    .iter()
                    .rev()
                    .find(|v| v.0 == k && v.1 == ac)
                    .map_or(0, |v| v.2),
            )
        }
        fn write_index(&self, _: &str, k: PolicyKey, ac: bool, v: u32) -> bool {
            self.index.borrow_mut().push((k, ac, v));
            true
        }
    }
    struct Rates(u32);
    impl RateControl for Rates {
        fn panel(&mut self) -> Option<Panel> {
            Some(Panel {
                name: "lcd:1:BOE0A1F:2560:1600".into(),
                hz: self.0,
                rates: vec![60, 165],
            })
        }
        fn change(&mut self, _: &Panel, hz: u32) -> Checked<bool> {
            self.0 = hz;
            Ok(true)
        }
        fn keep(&mut self, _: &Panel, _: Instant) -> Commit {
            Commit::Saved
        }
        fn evaluate(&mut self, low: bool) -> Checked<openme_core_domain::DisplayUpdate> {
            self.0 = if low { 60 } else { 165 };
            Ok(openme_core_domain::DisplayUpdate {
                rates: vec![60, 165],
                display: self.panel().unwrap().name,
                hz: self.0 as u16,
                retry: None,
            })
        }
    }
    struct Color(Rc<Trace>);
    impl ColorControl for Color {
        fn active(&self) -> bool {
            self.0.filter.get()
        }
        fn settled(&self) -> bool {
            true
        }
        fn invalidate(&mut self) {}
        fn apply(&mut self, values: Option<[i32; 7]>) -> openme_model::ColorStatus {
            if values.is_some() || !self.0.fail_close.get() {
                self.0.filter.set(values.is_some());
            }
            if self.active() {
                openme_model::ColorStatus {
                    matrix: openme_model::ColorStage::Confirmed,
                    gamma: openme_model::ColorStage::Unavailable,
                }
            } else {
                Default::default()
            }
        }
    }
    struct Icc;
    impl IccControl for Icc {
        fn ready(&self, _: &Command) -> bool {
            true
        }
        fn invalidate(&mut self) {}
        fn execute(&mut self, cmd: &Command) -> IccResult {
            let mut model = SimHost::isolated(0, KEY).unwrap().current().clone();
            let mut cat = simulated_icc(&mut model);
            cat.scope = IccScope::User;
            let mut status = model.icc_status;
            status.scope = IccScope::User;
            if let Command::SetAcm(on) = cmd {
                status.acm.enabled = *on;
                status.acm.mode = if *on { ColorMode::Wcg } else { ColorMode::Sdr };
                return Ok((status, None));
            }
            Ok((status, Some(cat)))
        }
    }
    for r in [
        PanelRoute::T140,
        PanelRoute::Mrid6,
        PanelRoute::Ip3,
        PanelRoute::P916,
        PanelRoute::External,
        PanelRoute::Windows,
    ] {
        exercise(|root, data| {
            std::fs::remove_dir(data.join("profiles")).unwrap();
            let mut store = Store::open(root).unwrap();
            store.initialize_clean().unwrap();
            store.bind_dc_policy(|_, on| {
                Ok(crate::storage::DcChange::new(
                    on.then_some("电池电源模式未接管"),
                    |_| {},
                ))
            });
            let log = Rc::new(Trace::default());
            log.mode.set(Some(1));
            let mut s = fixture(2, "").1;
            let battery = match r {
                PanelRoute::T140 | PanelRoute::Mrid6 => {
                    Battery::ExternalPlugin(PluginSlot::Baolongda)
                }
                PanelRoute::Ip3 => Battery::ExternalPlugin(PluginSlot::Ip3),
                PanelRoute::P916 => Battery::ExternalPlugin(PluginSlot::Xingyao),
                _ => Battery::Unsupported,
            };
            s.charge = ChargeState::for_route(battery);
            s.brightness = -1;
            s.light = 0;
            s.rainbow = false;
            s.refresh = 0;
            s.toggle_caps = [false; 9];
            s.power = PowerSnapshot::system(vec![], String::new(), false);
            let owner = HardwareAdapter {
                owner: ownership::simulated(),
                session: None,
            };
            let base = s.clone();
            let actor = HardwareCore::assemble_channels(
                KEY,
                owner,
                s,
                store,
                None,
                None,
                Some(Box::new(Fake(r, log.clone()))),
                Some(crate::board::WindowsPanel {
                    switches: Box::new(Os {
                        high: Cell::new(false),
                        index: Default::default(),
                    }),
                    brightness: Box::new(|v| Brightness::Verified(v.unwrap_or(45))),
                    observe_brightness: Box::new(|| Ok(45)),
                    busy: Box::new(|| false),
                    rates: Box::new(Rates(165)),
                    icc: Box::new(Icc),
                    color: Box::new(Color(log.clone())),
                }),
            )
            .unwrap();
            let s = actor.current();
            assert!(s.valid() && s.declarative && s.hardware == HardwareControl::Active);
            assert_eq!(s.profile == 2, r.integrated());
            assert_eq!(s.charge.route, battery);
            assert_eq!(s.mode_unknown(), !r.wmi());
            let restore = Command::Preference(Preference::RestoreMode);
            assert_eq!(restore.candidate_for(s), r == PanelRoute::T140);
            for i in [1, 4, 5, 7, 8] {
                assert!(Command::Toggle(i).candidate_for(s));
            }
            for cmd in [
                Command::PrepareCustomTurbo,
                Command::ReadGpu,
                Command::Toggle(3),
                Command::Toggle(6),
                Command::Mode(3),
                Command::Battery(60),
                Command::ReadTuning,
            ] {
                assert!(!cmd.candidate_for(s));
            }
            let grant = s.permission(Target::Full, Demand(Demand::ALL), 1);
            assert!(
                grant.fields.has(Demand::CPU_TEMP)
                    && grant.fields.has(Demand::BATTERY)
                    && !grant.sample_gpu
            );
            assert_eq!(grant.fields.has(Demand::GPU_FIELDS), r.integrated());
            assert_eq!(grant.fields.has(Demand::CPU_FAN), r.rpm());
            if r == PanelRoute::External {
                let mut v = s.clone();
                v.panel_read = openme_protocol::PanelRead {
                    display: openme_protocol::DisplayTopology::Integrated,
                    vendor: openme_protocol::VendorProtocol::T140Read,
                    mode: Some(2),
                    white: Some(3),
                    fn_lock: Some(false),
                    mux: None,
                };
                assert!(
                    v.valid() && v.profile == 0 && v.switching.writable == 0 && v.mode_unknown()
                );
                for cmd in [
                    Command::Toggle(0),
                    Command::Toggle(2),
                    Command::White(1),
                    Command::Mode(1),
                    Command::Preference(openme_protocol::Preference::RestoreMode),
                    Command::Preference(openme_protocol::Preference::BatteryPerformance),
                ] {
                    assert!(!cmd.candidate_for(&v));
                }
                let a = v.permission(Target::Full, Demand(Demand::ALL), 1);
                assert!(
                    a.allow_gpu
                        && !a.sample_gpu
                        && a.fields.has(Demand::SECOND_FAN)
                        && a.fields.has(Demand::GPU_FIELDS)
                );
                let mut report = diagnostics::SupportReport {
                    summary: diagnostics::Summary::capture(&"a".repeat(32), &v),
                    machine: Default::default(),
                    audit: vec![],
                    debug: vec![],
                    dropped: 0,
                };
                assert!(diagnostics::SupportReport::jsonl(
                    report.page().unwrap(),
                    report.summary.full
                )
                .is_ok());
                report.summary.integrated_telemetry = false;
                assert!(report.page().is_err());
                v.panel_read.mux = Some(false);
                assert!(!v.valid());
                v.panel_read.mux = None;
                v.panel_read.display = openme_protocol::DisplayTopology::Nvidia;
                assert!(!v.valid());
            }
            assert!(!grant.fields.has(Demand::FACTORY));
            let report = diagnostics::SupportReport {
                summary: diagnostics::Summary::capture(&"a".repeat(32), s),
                machine: Default::default(),
                audit: vec![],
                debug: vec![],
                dropped: 0,
            };
            assert!(report.page().is_ok());
            let mut core = actor.into_domain(KEY).unwrap();
            let mut ui = Session::attach(
                &core.attached(Target::Full, WakeSequence(1)).unwrap(),
                KEY,
                SessionGeneration(0),
            )
            .unwrap();
            macro_rules! issue {
                ($cmd:expr) => {{
                    let bytes = ui.request($cmd).unwrap();
                    let request = Frame::<Request>::decode(&bytes, KEY, 1 << 20)
                        .unwrap()
                        .payload;
                    let is_dc = matches!(
                        request.command,
                        Command::Preference(Preference::BatteryPerformance)
                    );
                    let receipt = core.execute(core.enqueue(KEY, request).unwrap()).unwrap();
                    if is_dc
                        && receipt.outcome == ConfigurationSaved
                        && !ui.snapshot().options.battery_performance
                    {
                        assert_eq!(receipt.message.as_deref(), Some("电池电源模式未接管"));
                    }
                    ui.settle(&Frame::new(KEY, receipt).encode().unwrap())
                        .unwrap()
                        .outcome
                }};
            }
            macro_rules! own {
                ($active:expr) => {{
                    let expected = ui.snapshot().revision;
                    issue!(Command::Hardware {
                        active: $active,
                        expected
                    })
                }};
            }
            assert_eq!(
                ui.snapshot().windows_camera,
                openme_protocol::CameraProbe::NoCamera
            );
            log.camera.set(Some(true));
            assert_eq!(own!(true), ReadbackConfirmed);
            assert!(ui.snapshot().toggle_caps[3] && ui.snapshot().toggles[3]);
            let mut forged = ui.snapshot().clone();
            forged.windows_camera = openme_protocol::CameraProbe::Ambiguous;
            assert!(!forged.valid());
            let mut cam_report = diagnostics::SupportReport {
                summary: diagnostics::Summary::capture(&"b".repeat(32), ui.snapshot()),
                machine: Default::default(),
                audit: vec![],
                debug: vec![],
                dropped: 0,
            };
            assert_eq!(cam_report.summary.camera_enabled, Some(true));
            assert!(cam_report.page().is_ok());
            cam_report.summary.camera_control = diagnostics::CameraControl::NativeEc;
            assert!(cam_report.page().is_err());
            assert_eq!(own!(false), ReadbackConfirmed);
            assert!(!Command::Toggle(3).candidate_for(ui.snapshot()));
            assert_eq!(own!(true), ReadbackConfirmed);
            log.timeout.set(true);
            assert_eq!(issue!(Command::Toggle(3)), Unknown);
            assert!(ui.snapshot().toggles[3]);
            log.timeout.set(false);
            assert_eq!(issue!(Command::Toggle(3)), Applied);
            assert!(!ui.snapshot().toggles[3]);
            assert_eq!(issue!(Command::Toggle(3)), Applied);
            assert_eq!(log.camera.get(), Some(true));
            assert_eq!(log.writes.get(), 0);
            assert_eq!(log.attempts.get(), 0);
            log.camera.set(None);
            assert_eq!(own!(true), ReadbackConfirmed);
            assert!(!Command::Toggle(3).candidate_for(ui.snapshot()));
            assert_eq!(issue!(Command::Brightness(55)), ReadbackConfirmed);
            assert_eq!(ui.snapshot().brightness, 55);
            assert_eq!(issue!(Command::LowRefresh(true)), Applied);
            let display = ui.snapshot().display.clone();
            assert_eq!(
                issue!(Command::BeginRefresh {
                    display,
                    expected_hz: 165,
                    target_hz: 60
                }),
                TrialStarted
            );
            let ticket = ui.snapshot().trial.clone().unwrap();
            assert!(!Command::Hardware {
                active: false,
                expected: ui.snapshot().revision
            }
            .candidate_for(ui.snapshot()));
            assert_eq!(issue!(ticket.finish(false)), ReadbackConfirmed);
            assert_eq!(ui.snapshot().refresh, 165);
            core.evaluate_display().unwrap();
            ui.adopt(&Frame::new(KEY, core.current().clone()).encode().unwrap())
                .unwrap();
            assert_eq!(ui.snapshot().refresh, 60);
            assert!(issue!(Command::Power(PowerCommand::ReadPower)).accepted());
            let expected = ui.snapshot().power.active_plan.clone();
            assert!(issue!(Command::Power(PowerCommand::SelectPowerPlan {
                scheme: Scheme::Performance.id().into(),
                expected
            }))
            .accepted());
            let expected = ui.snapshot().power.active_plan.clone();
            for key in [
                PolicyKey::Usb,
                PolicyKey::Recovery,
                PolicyKey::Office,
                PolicyKey::Link,
            ] {
                assert!(!Command::Power(PowerCommand::SetPowerPolicy {
                    key,
                    enabled: true,
                    expected: expected.clone()
                })
                .candidate_for(ui.snapshot()));
            }
            assert!(issue!(Command::Power(PowerCommand::SetPowerPolicy {
                key: PolicyKey::Master,
                enabled: true,
                expected
            }))
            .accepted());
            assert!(issue!(Command::ReadIcc).accepted());
            assert!(issue!(Command::SetAcm(true)).accepted());
            assert!(issue!(Command::Filter(true)).accepted());
            assert!(log.filter.get());
            log.fail_close.set(true);
            assert_eq!(own!(false), Rejected);
            assert!(!ui.snapshot().released() && log.filter.get());
            log.fail_close.set(false);
            if r == PanelRoute::Mrid6 {
                macro_rules! panel {
                    ($op:expr) => {{
                        let expected = ui.snapshot().panel_mux;
                        issue!(Command::Panel {
                            action: $op,
                            expected
                        })
                    }};
                }
                for op in [
                    PanelAction::FnLock(true),
                    PanelAction::Cooling(false),
                    PanelAction::Fixed(0x3210ff),
                    PanelAction::Level(3),
                ] {
                    let old = ui.snapshot().clone();
                    assert_eq!(panel!(op), CommandSent);
                    assert_eq!(ui.snapshot(), &old);
                }
                assert_eq!(panel!(PanelAction::SetMux(true)), ReadbackConfirmed);
                assert_eq!(
                    ui.snapshot().panel_mux,
                    PanelMux {
                        selected_discrete: Some(true),
                        running_discrete: Some(false)
                    }
                );
                log.mux.set(false);
                assert_eq!(panel!(PanelAction::SetMux(false)), Rejected);
                assert_eq!(log.sent.get(), 5);
                assert_eq!(panel!(PanelAction::ReadMux), ReadbackConfirmed);
                log.timeout.set(true);
                assert_eq!(panel!(PanelAction::SetMux(true)), Unknown);
                assert_eq!(ui.snapshot().panel_mux, PanelMux::default());
                log.missing.set(true);
                assert_eq!(panel!(PanelAction::ReadMux), Unknown);
                assert_eq!(ui.snapshot().panel_mux, PanelMux::default());
                log.missing.set(false);
                assert_eq!(panel!(PanelAction::ReadMux), ReadbackConfirmed);
                assert_eq!(panel!(PanelAction::SetMux(true)), Rejected);
                log.timeout.set(false);
                assert_eq!(log.sent.get(), 6);
            } else {
                assert!(!Command::Panel {
                    action: PanelAction::Cooling(true),
                    expected: Default::default()
                }
                .candidate_for(ui.snapshot()));
            }
            assert_eq!(own!(false), ReadbackConfirmed);
            assert!(!ui.snapshot().prefs.filter && !log.filter.get());
            assert!(core.evaluate_display().is_err());
            assert!(ui.snapshot().released() && !Command::Mode(1).candidate_for(ui.snapshot()));
            let snap = ui.snapshot();
            let plan = SamplingPlan {
                id: 1,
                previous: None,
                target: Target::Full,
                profile: snap.profile,
                revision: snap.revision,
                fields: grant.fields,
            };
            let openme_protocol::wire::Wire::Board(frame) = core.plan_board(KEY, plan).unwrap()
            else {
                panic!("missing telemetry")
            };
            frame.validate(snap, plan).unwrap();
            assert_eq!(frame.values.rpm[0], r.rpm().then_some(0));
            assert_eq!(
                (frame.values.battery, frame.values.plugged),
                (Some(82), Some(true))
            );
            core.drain_sampling(KEY, Some((KEY.generation, 1))).unwrap();
            if r == PanelRoute::External {
                log.ac.set(true);
            }
            assert_eq!(own!(true), ReadbackConfirmed);
            if r == PanelRoute::External {
                assert!(ui.snapshot().panel_read.integrated());
                log.ac.set(false);
                assert_eq!(own!(true), ReadbackConfirmed);
                assert!(!ui.snapshot().panel_read.integrated());
            }
            if !r.wmi() {
                assert!(!Command::Mode(0).candidate_for(ui.snapshot()));
                return;
            }
            for enabled in [true, false] {
                assert_eq!(
                    issue!(Command::Preference(Preference::BatteryPerformance)),
                    ConfigurationSaved
                );
                assert_eq!(ui.snapshot().options.battery_performance, enabled);
            }
            if r == PanelRoute::T140 {
                assert!(!ui.snapshot().options.restore_mode);
                assert_eq!(issue!(restore.clone()), ConfigurationSaved);
                assert!(ui.snapshot().options.restore_mode);
                assert_eq!(own!(false), ReadbackConfirmed);
                assert_eq!(issue!(restore.clone()), ConfigurationSaved);
                assert!(!restore.candidate_for(ui.snapshot()));
                assert_eq!(own!(true), ReadbackConfirmed);
                assert_eq!(issue!(restore.clone()), ConfigurationSaved);
            }
            assert_eq!(issue!(Command::Mode(2)), Rejected);
            assert_eq!(log.writes.get(), 0);
            log.ac.set(true);
            assert_eq!(issue!(Command::Mode(2)), ReadbackConfirmed);
            log.ac.set(false);
            assert!(core.unplug_protect().unwrap());
            assert_eq!(core.current().mode, 1);
            ui.adopt(&Frame::new(KEY, core.current().clone()).encode().unwrap())
                .unwrap();
            if r.bld() {
                assert_eq!(issue!(Command::Toggle(0)), Applied);
                log.ptp_fail.set(true);
                assert_eq!(issue!(Command::Toggle(0)), Unknown);
                assert_eq!(issue!(Command::Toggle(0)), Unknown);
                assert_eq!(log.attempts.get(), 2);
            }
            log.mode.set(Some(0));
            assert_eq!(issue!(Command::Mode(1)), Rejected);
            assert_eq!(log.writes.get(), 2);
            assert_eq!(own!(true), ReadbackConfirmed);
            assert_eq!(ui.snapshot().mode, 0);
            log.timeout.set(true);
            assert_eq!(issue!(Command::Mode(1)), Unknown);
            assert_eq!(issue!(Command::Mode(1)), Rejected);
            assert_eq!(log.writes.get(), 3);
            log.changed.set(true);
            assert_eq!(own!(true), Unknown);
            assert!(ui.snapshot().released());
            if r != PanelRoute::T140 {
                return;
            }
            drop(core);
            log.changed.set(false);
            log.timeout.set(false);
            // Only the confirmed manual choice (2) survives DC protection, reacquire and a failed write.
            let boot = |ac: bool, start: Option<usize>, writes: u8| {
                log.ac.set(ac);
                log.mode.set(start);
                log.writes.set(0);
                let owner = HardwareAdapter {
                    owner: ownership::simulated(),
                    session: None,
                };
                let actor = HardwareCore::assemble_channels(
                    KEY,
                    owner,
                    base.clone(),
                    Store::open(root).unwrap(),
                    None,
                    None,
                    Some(Box::new(Fake(r, log.clone()))),
                    None,
                )
                .unwrap();
                assert_eq!(log.writes.get(), writes);
                actor.current().clone()
            };
            assert_eq!(boot(true, Some(0), 1).mode, 2);
            assert_eq!(boot(true, Some(2), 0).mode, 2);
            assert_eq!(boot(false, Some(0), 1).mode, 1);
            let unknown = boot(true, None, 0);
            assert!(unknown.mode_unknown() && unknown.options.restore_mode);
            assert!(restore.candidate_for(&unknown));
            log.other_device.set(true);
            assert!(!boot(true, Some(0), 0).options.restore_mode);
            log.other_device.set(false);
            log.no_supply.set(true);
            assert_eq!(boot(true, Some(0), 0).mode, 0);
            log.no_supply.set(false);
            log.drift.set(true);
            assert!(boot(true, Some(0), 0).mode_unknown());
            log.timeout.set(true);
            assert!(boot(true, Some(0), 1).mode_unknown());
            log.timeout.set(false);
            let path = data.join("t140-mode.json");
            std::fs::write(&path, b"{}").unwrap();
            assert!(!boot(true, Some(0), 0).options.restore_mode);
            std::fs::remove_file(path).unwrap();
            assert!(!boot(true, Some(0), 0).options.restore_mode);
        });
    }
}

#[test]
fn q74c_family_can_apply_cpu_only_without_gpu_or_fan_reading() {
    use openme_protocol::wire::Wire;
    let (mut adapter, mut s, log) = fixture(0, "q40-ok");
    adapter.session.as_mut().unwrap().candidate = true;
    s.native_modes = true;
    s.custom_slot = true;
    s.fans = FanTopology::Unknown;
    s.gpu = 0;
    s.prefs.running_gpu = 0;
    s.switching = GpuSwitch {
        epoch: 1,
        status: GpuStatus::Unconfirmed,
        ..Default::default()
    };
    let select = Command::Manage {
        active: s.book.active.clone(),
        edit: TuneEdit::Select("preset_quiet".into()),
    };
    let mut s = select.apply(&s).unwrap();
    s.book.saved = Tuning::preset(0);
    assert!(s.valid());
    let mut core = openme_core_domain::Core::new(KEY, s, adapter).unwrap();
    let seq = WakeSequence(1);
    let mut ui = Session::attach(
        &core.attached(Target::Full, seq).unwrap(),
        KEY,
        SessionGeneration(0),
    )
    .unwrap();
    let page = ui.request_page(PageKind::Tuning, 0).unwrap();
    let Wire::PageData(data) = core.dispatch(KEY, seq, Wire::PageRequest(page)).unwrap() else {
        panic!()
    };
    ui.receive_page(KEY, data).unwrap();
    let mut issue = |ui: &mut Session, cmd| {
        let req = Frame::<Request>::decode(&ui.request(cmd).unwrap(), KEY, 1 << 20)
            .unwrap()
            .payload;
        let id = req.request_id.0;
        let receipt = core.execute(core.enqueue(KEY, req).unwrap()).unwrap();
        assert!(receipt.outcome.accepted(), "{:?}", receipt.message);
        ui.settle(&Frame::new(KEY, receipt).encode().unwrap())
            .unwrap();
        id
    };
    issue(&mut ui, Command::Mode(2));
    let baseline_id = issue(&mut ui, Command::ReadTuning);
    let s = ui.snapshot();
    let saved = s.book.saved;
    let cmd = Command::ApplyCpuFans {
        active: s.book.active.clone(),
        baseline_id,
        pl1: saved.values[0] as u8,
        pl2: saved.values[1] as u8,
        pl4: saved.values[2] as u8,
        thermal: CpuThermal::Keep,
        fans: CpuFans::KeepFactory,
        offsets: None,
        gpu_power: GpuPower::Keep,
        ramp_smooth: saved.smooth,
        ramp_ms: saved.values[8] as u16,
    };
    assert!(cmd.candidate_for(s));
    issue(&mut ui, cmd);
    assert_eq!(ui.snapshot().mode, 3);
    issue(&mut ui, Command::Mode(1));
    assert_eq!(ui.snapshot().mode, 1);
    assert_eq!(ui.snapshot().switching.status, GpuStatus::Unconfirmed);
    assert_eq!(log.borrow().discrete_reads, [false]);
}

#[test]
fn q74d_reject_list_drift_before_trial() {
    let (mut a, mut s, log) = fixture(0, "");
    a.session.as_mut().unwrap().candidate = true;
    s.display = "lcd:1:BOE0A1F:2560:1600".into();
    s.rates = vec![60, 144, 165];
    let cmd = Command::BeginRefresh {
        display: s.display.clone(),
        expected_hz: 165,
        target_hz: 60,
    };
    assert!(cmd.candidate_for(&s));
    assert_eq!(send(&mut a, &mut s, cmd).outcome, Rejected);
    assert!(log.borrow().writes.is_empty());
}

#[test]
fn q74d_list_only_notification_revises_and_supersedes_a_pending_trial_request() {
    use openme_protocol::wire::Wire;
    let (mut a, mut s, log) = fixture(0, "new-rates");
    a.session.as_mut().unwrap().candidate = true;
    s.display = "lcd:1:BOE0A1F:2560:1600".into();
    s.refresh = 60;
    let cmd = Command::BeginRefresh {
        display: s.display.clone(),
        expected_hz: 60,
        target_hz: 165,
    };
    let mut core = openme_core_domain::Core::new(KEY, s, a).unwrap();
    core.revoke_gpu_grant().unwrap();
    let seq = WakeSequence(1);
    let mut client = Session::attach(
        &core.attached(Target::Mini, seq).unwrap(),
        KEY,
        SessionGeneration(0),
    )
    .unwrap();
    let req = Frame::<Request>::decode(&client.request(cmd).unwrap(), KEY, 1 << 20)
        .unwrap()
        .payload;
    core.evaluate_display().unwrap();
    let next = core.current().clone();
    assert_eq!(next.refresh, 60);
    assert_eq!(next.rates, [60, 144, 165]);
    assert_eq!(next.revision.0, req.revision.0 + 1);
    client
        .adopt(&Frame::new(KEY, next).encode().unwrap())
        .unwrap();
    let Wire::Receipt(r) = core.dispatch(KEY, seq, Wire::Request(req)).unwrap() else {
        panic!()
    };
    assert_eq!(
        client
            .settle(&Frame::new(KEY, r).encode().unwrap())
            .unwrap()
            .outcome,
        Busy
    );
    assert!(client.trial().is_none() && log.borrow().writes.is_empty());
}

#[test]
fn v71_slot_does_not_authorize_unknown_or_released_writes() {
    let (_, mut s, _) = fixture(0, "");
    s.native_modes = true;
    s.custom_slot = false;
    assert!(!Command::PrepareCustomTurbo.candidate_for(&s));
    s.mode = openme_model::MODE_UNKNOWN;
    s.mode_pending = true;
    for n in 0..=3 {
        assert!(!Command::Mode(n).candidate_for(&s));
    }
    s.hardware = openme_protocol::HardwareControl::Released;
    assert!(!Command::Mode(0).candidate_for(&s));
    s.native_modes = false;
    s.custom_slot = true;
    assert!(!s.valid());
}

#[test]
fn r27_reacquire_refreshes_loaded_and_projected_catalogues() {
    use openme_protocol::wire::Wire;
    for loaded in [false, true] {
        let (mut a, mut s, _) = fixture(0, "r27");
        a.session.as_mut().unwrap().candidate = true;
        s.native_modes = true;
        s.book.project_turbo(None, None);
        let mut core = openme_core_domain::Core::new(KEY, s, a).unwrap();
        let seq = WakeSequence(1);
        let mut ui = Session::attach(
            &core.attached(Target::Full, seq).unwrap(),
            KEY,
            SessionGeneration(0),
        )
        .unwrap();
        if loaded {
            let req = ui.request_page(PageKind::Tuning, 0).unwrap();
            let Wire::PageData(d) = core.dispatch(KEY, seq, Wire::PageRequest(req)).unwrap() else {
                panic!()
            };
            ui.receive_page(KEY, d).unwrap();
        }
        let items = ui.snapshot().book.items.clone();
        let cmd = Command::Hardware {
            active: true,
            expected: ui.snapshot().revision,
        };
        let req = Frame::<Request>::decode(&ui.request(cmd).unwrap(), KEY, 1 << 20)
            .unwrap()
            .payload;
        let Wire::Receipt(r) = core.dispatch(KEY, seq, Wire::Request(req)).unwrap() else {
            panic!()
        };
        ui.settle(&Frame::new(KEY, r).encode().unwrap()).unwrap();
        assert_eq!(ui.snapshot().book.items, items);
        assert_eq!(ui.snapshot().book.turbo, Some([75, 85, 145]));
        assert!(ui.snapshot().native_modes && ui.snapshot().custom_slot);
        assert_eq!(ui.snapshot().switching.writable, 0);
    }
}

#[test]
fn r27_legacy_release_and_reacquire_preserves_monitoring_only() {
    let (mut a, mut s, log) = fixture(0, "r27-legacy");
    a.session.as_mut().unwrap().candidate = true;
    s.charge = ChargeState::for_route(ChargeRoute::LegacyBlocked);
    s.percent = None;
    s.native_modes = false;
    s.custom_slot = false;
    s.book.project_turbo(None, None);
    assert!(s.valid());
    for active in [false, true] {
        let expected = s.revision;
        let r = send(&mut a, &mut s, Command::Hardware { active, expected });
        assert_eq!(r.outcome, ReadbackConfirmed, "{:?}", r.message);
        assert_eq!(s.released(), !active);
        assert!(!s.native_modes);
        assert!(s.book.turbo.is_none());
        assert_eq!(s.switching.writable, 0);
        assert_eq!(s.charge.route, ChargeRoute::LegacyBlocked);
    }
    assert_eq!(log.borrow().writes, ["relinquish", "relinquish", "observe"]);
}

#[test]
fn r29_running_only_attachment_and_refresh_without_fan_evidence() {
    let (mut a, mut s, log) = fixture(0, "running-only");
    a.session.as_mut().unwrap().candidate = true;
    s.fans = FanTopology::Unknown;
    s.native_modes = true;
    s.gpu = s.prefs.running_gpu;
    s.switching = GpuSwitch {
        epoch: 1,
        status: GpuStatus::RunningOnly,
        ..Default::default()
    };
    let mut core = openme_core_domain::Core::new(KEY, s.clone(), a).unwrap();
    let mut ui = Session::attach(
        &core.attached(Target::Full, WakeSequence(1)).unwrap(),
        KEY,
        SessionGeneration(0),
    )
    .unwrap();
    let req = Frame::<Request>::decode(&ui.request(Command::ReadGpu).unwrap(), KEY, 1 << 20)
        .unwrap()
        .payload;
    let pending = core.begin_display(KEY, req).unwrap();
    let receipt = core.complete_display(pending).unwrap();
    ui.settle(&Frame::new(KEY, receipt).encode().unwrap())
        .unwrap();
    let next = ui.snapshot();
    assert_eq!(next.switching.status, GpuStatus::RunningOnly);
    assert_eq!(next.switching.epoch, 2);
    assert_eq!(next.prefs.running_gpu, 1);
    for i in 0..3 {
        assert!(!next.select_gpu(i).candidate_for(next));
    }
    assert!(log.borrow().writes.is_empty());
}

#[test]
fn r30_panel_telemetry_cannot_survive_release_and_reacquire() {
    let (mut a, mut s, _) = fixture(0, "r27");
    a.session.as_mut().unwrap().candidate = true;
    s.gpu = 0;
    s.prefs.running_gpu = 0;
    s.switching = GpuSwitch {
        epoch: 1,
        status: GpuStatus::PanelOnly,
        ..Default::default()
    };
    for active in [false, true] {
        let expected = s.revision;
        let r = send(&mut a, &mut s, Command::Hardware { active, expected });
        assert_eq!(r.outcome, ReadbackConfirmed, "{:?}", r.message);
        assert_eq!(s.released(), !active);
        assert!(!s.discrete_telemetry());
        assert_eq!(s.switching.status, GpuStatus::Unconfirmed);
        assert_eq!(s.switching.writable, 0);
    }
}

#[test]
fn r30_panel_only_read_and_revocation_cross_authenticated_session() {
    let (mut a, mut s, log) = fixture(0, "panel-only");
    a.session.as_mut().unwrap().candidate = true;
    s.native_modes = true;
    let mut core = openme_core_domain::Core::new(KEY, s, a).unwrap();
    let mut ui = Session::attach(
        &core.attached(Target::Full, WakeSequence(1)).unwrap(),
        KEY,
        SessionGeneration(0),
    )
    .unwrap();
    let req = Frame::<Request>::decode(&ui.request(Command::ReadGpu).unwrap(), KEY, 1 << 20)
        .unwrap()
        .payload;
    let pending = core.begin_display(KEY, req).unwrap();
    let receipt = core.complete_display(pending).unwrap();
    ui.settle(&Frame::new(KEY, receipt).encode().unwrap())
        .unwrap();
    let s = ui.snapshot();
    assert_eq!(s.switching.status, GpuStatus::PanelOnly);
    let epoch = s.switching.epoch;
    assert!(!s.can_set_igpu_unlock(true) && !s.tuning_access().discrete);
    for i in 0..3 {
        assert!(!s.select_gpu(i).candidate_for(s));
    }
    let mut bad = s.clone();
    bad.switching.writable = 7;
    assert!(!bad.valid());
    bad = s.clone();
    bad.prefs.running_gpu = 2;
    assert!(!bad.valid());
    let old = openme_protocol::SamplingPlan {
        target: Target::Full,
        profile: s.profile,
        id: 1,
        previous: None,
        revision: s.revision,
        fields: openme_protocol::Demand(openme_protocol::Demand::GPU_FIELDS),
    };
    assert!(core.revoke_gpu_grant().unwrap());
    assert!(!core.revoke_gpu_grant().unwrap());
    let mut bad = old;
    bad.revision = core.current().revision;
    assert!(core.plan_board(KEY, bad).is_err());
    bad = old;
    bad.fields.0 |= openme_protocol::Demand::FACTORY;
    assert!(core.plan_board(KEY, bad).is_err());
    let closed = core.plan_board(KEY, old).unwrap();
    assert!(
        matches!(closed, openme_protocol::wire::Wire::PlanAck(a) if a.id == 1 && a.fields.0 == 0 && !a.sample_gpu)
    );
    assert_eq!(core.sampling(), None);
    assert!(core.plan_board(KEY, old).is_err());
    ui.adopt(&Frame::new(KEY, core.current().clone()).encode().unwrap())
        .unwrap();
    assert_eq!(ui.snapshot().switching.status, GpuStatus::Unconfirmed);
    assert_eq!(ui.snapshot().switching.epoch, epoch + 1);
    assert!(!core.renew_panel(epoch).unwrap());
    assert!(core.renew_panel(epoch + 1).unwrap());
    let mut forged = core.current().clone();
    forged.switching.writable = 7;
    assert!(!ui.display_update(&forged));
    ui.adopt(&Frame::new(KEY, core.current().clone()).encode().unwrap())
        .unwrap();
    assert_eq!(ui.snapshot().switching.epoch, epoch + 2);
    assert!(ui.snapshot().discrete_telemetry() && !ui.snapshot().tuning_access().discrete);
    assert!(!core.renew_panel(epoch + 1).unwrap());
    assert!(log.borrow().writes.is_empty());
}

#[test]
fn r30_unknown_custom_flags_allow_reads_but_no_editor_or_gpu_wake_on_auto() {
    use openme_protocol::wire::Wire;
    let (mut a, mut s, log) = fixture(0, "q40-clock");
    a.session.as_mut().unwrap().candidate = true;
    s.mode = openme_model::MODE_UNKNOWN;
    s.mode_pending = true;
    s.toggle_caps[6] = false;
    s.native_modes = true;
    s.book.project_turbo(None, None);
    assert!(s.tuning_access().discrete && s.switching.status.confirmed());
    let mut core = openme_core_domain::Core::new(KEY, s, a).unwrap();
    let seq = WakeSequence(1);
    let mut ui = Session::attach(
        &core.attached(Target::Full, seq).unwrap(),
        KEY,
        SessionGeneration(0),
    )
    .unwrap();
    let page = ui.request_page(PageKind::Tuning, 0).unwrap();
    let Wire::PageData(data) = core.dispatch(KEY, seq, Wire::PageRequest(page)).unwrap() else {
        panic!()
    };
    ui.receive_page(KEY, data).unwrap();
    for cmd in [Command::ReadTuningAuto, Command::ReadTuning] {
        let req = Frame::<Request>::decode(&ui.request(cmd).unwrap(), KEY, 1 << 20)
            .unwrap()
            .payload;
        let receipt = core.execute(core.enqueue(KEY, req).unwrap()).unwrap();
        assert_eq!(receipt.outcome, Applied);
        let read = receipt.tuning.unwrap();
        let o = read.sample.unwrap();
        assert!(!o.standard && !o.table_ready && !o.gpu_power_ready && read.clock_khz.is_none());
        let bytes = Frame::new(KEY, receipt).encode().unwrap();
        let mut bad = Frame::<Receipt>::decode(&bytes, KEY, 1 << 20)
            .unwrap()
            .payload;
        bad.tuning
            .as_mut()
            .unwrap()
            .sample
            .as_mut()
            .unwrap()
            .standard = true;
        assert!(ui.settle(&Frame::new(KEY, bad).encode().unwrap()).is_err());
        ui.settle(&bytes).unwrap();
        assert!(ui.snapshot().mode_unknown() && ui.snapshot().book.turbo.is_none());
        assert!(!Command::Mode(2).candidate_for(ui.snapshot()));
    }
    assert_eq!(log.borrow().discrete_reads, vec![false, true]);
    assert!(log.borrow().writes.is_empty());
}

#[test]
fn r33_chain_owned_custom_edit_uses_fresh_grant_without_factory_transition() {
    let (mut a, mut s, log) = fixture(0, "q40-gpu");
    a.session.as_mut().unwrap().candidate = true;
    s.mode = 3;
    s.book.saved.values[4..8].copy_from_slice(&[115, 10, 0, 0]);
    s.book.saved.turbo = false;
    s.book.saved.boost = true;
    s.book.saved.custom_fans = false;
    s.book.project_turbo(None, None);
    log.borrow_mut().retained = true;
    for _ in 0..2 {
        let read = send(&mut a, &mut s, Command::ReadTuning).tuning.unwrap();
        assert!(read.sample.unwrap().direct_custom(3, false));
        let t = s.book.saved;
        let cmd = Command::ApplyCpuFans {
            active: s.book.active.clone(),
            baseline_id: read.id,
            pl1: t.values[0] as u8,
            pl2: t.values[1] as u8,
            pl4: t.values[2] as u8,
            thermal: CpuThermal::Keep,
            fans: CpuFans::KeepFactory,
            offsets: None,
            gpu_power: GpuPower::Dynamic(10).as_ranged(),
            ramp_smooth: t.smooth,
            ramp_ms: t.values[8] as u16,
        };
        let reply = send(&mut a, &mut s, cmd.clone());
        assert_eq!(reply.outcome, ReadbackConfirmed, "{:?}", reply.message);
        assert_eq!(send(&mut a, &mut s, cmd).outcome, Rejected);
    }
    assert_eq!(log.borrow().writes, ["cpu-fans", "cpu-fans"]);
}

#[test]
fn r33_chain_unowned_custom_gpu_requires_one_factory_read_before_restore() {
    let (mut a, mut s, log) = fixture(0, "q40-gpu");
    a.session.as_mut().unwrap().candidate = true;
    s.mode = 3;
    s.options.restore_mode = true;
    s.book.saved.values[4..8].copy_from_slice(&[115, 10, 0, 0]);
    s.book.saved.turbo = false;
    s.book.saved.boost = true;
    s.book.saved.custom_fans = false;
    s.book.project_turbo(None, None);
    s.custom.choice = Choice::Selected(s.book.active.clone());
    log.borrow_mut().unowned_custom = true;
    let first = send(&mut a, &mut s, Command::ReadTuning).tuning.unwrap();
    let obs = first.sample.unwrap();
    assert!(obs.gpu_needs_turbo && first.valid());
    assert!(obs.needs_turbo(false) && !obs.direct_custom(3, false));
    let row = crate::storage::CustomRestore {
        id: s.book.active.clone(),
        running: s.prefs.running_gpu,
        tuning: s.book.saved,
        gpu: GpuPower::Dynamic(10).as_ranged(),
        thermal: CpuThermal::Keep,
        curve: false,
        owner: None,
    };
    assert!(log.borrow().writes.is_empty());
    a.restore_custom(&mut s, &row, false).unwrap();
    assert_eq!(s.mode, 3);
    let log = log.borrow();
    assert_eq!(log.discrete_reads, [true, true, true]);
    assert_eq!(
        log.writes
            .iter()
            .copied()
            .filter(|&w| w == "ec" || w == "cpu-fans")
            .collect::<Vec<_>>(),
        ["ec", "cpu-fans"]
    );
}

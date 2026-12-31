//! Resident-only projection. Never serialize a command, an audit payload,
//! arbitrary firmware dumps, update notes or device identifiers into a report.
use crate::audit::{Audit, Op, Status};
use openme_protocol::{
    diagnostics::*, CommunityPhase, DomainError, DomainResult, PagePayload, PanelPrefs, Snapshot,
};
use std::{collections::VecDeque, time::Instant};

pub(crate) fn remember(buffer: &mut VecDeque<Event>, event: Event) {
    if buffer.len() == HISTORY {
        buffer.pop_front();
    }
    buffer.push_back(event);
}
pub(crate) fn event(rel_ms: u64, op: Op, status: Status, suppressed: u64) -> Event {
    use Activity as A;
    use ResultCode as R;
    let operation = match op {
        Op::Boot | Op::BootFailure(_) => A::Boot,
        Op::DeclarativePanel => A::BasicPanel,
        Op::KeyboardSingleZone
        | Op::KeyboardWhite
        | Op::KeyboardFnLock
        | Op::KeyboardIteFourZone
        | Op::KeyboardItePerKey
        | Op::KeyboardBusUnknown => A::Keyboard,
        Op::FactoryProfile | Op::Mode => A::Mode,
        Op::ModeUnknown { .. } => A::UnknownMode,
        Op::ModeRecovery { .. } => A::RestoreMode,
        Op::ModeListener => A::ModeListener,
        Op::FanDetection => A::FanDetection,
        Op::GpuDetection => A::GpuDetection,
        Op::Exit(_) | Op::Shutdown => A::Shutdown,
        Op::Attach => A::Attach,
        Op::Disconnect => A::Disconnect,
        Op::Panel if status == Status::PeerDisconnect => A::Disconnect,
        Op::Panel => A::Present,
        Op::Sleep => A::Sleep,
        Op::SleepOffice => A::SleepOffice,
        Op::Resume => A::Resume,
        Op::ResumeMode => A::ResumeMode,
        Op::Plug => A::Plug,
        Op::Unplug => A::Unplug,
        Op::Topology => A::Topology,
        Op::ChargeSync | Op::Battery => A::Battery,
        Op::Gpu | Op::ReadGpu | Op::GpuEditor => A::Gpu,
        Op::Brightness => A::Brightness,
        Op::BeginRefresh | Op::ConfirmRefresh | Op::RestoreRefresh | Op::LowRefresh => A::Refresh,
        Op::Lighting => A::Lighting,
        Op::Toggle => A::Toggle,
        Op::TuningRead => A::ReadTuning,
        Op::GpuPowerApply => A::GpuPower,
        Op::ClockApply => A::ClockApply,
        Op::ClockRestore => A::ClockRestore,
        Op::TuningManage | Op::Tuning => A::Tuning,
        Op::TuneSeed => A::TuneSeed,
        Op::TuneMode => A::TuneMode,
        Op::TuneFans => A::TuneFans,
        Op::TuneCpu => A::TuneCpu,
        Op::TuneThermal => A::TuneThermal,
        Op::TuneRamp => A::TuneRamp,
        Op::TuneGpu => A::TuneGpu,
        Op::TuneTrigger => A::TuneTrigger,
        Op::TuneVerify => A::TuneVerify,
        Op::CoolingRecovery => A::CoolingRecovery,
        Op::Power => A::Power,
        Op::PlanRepair => A::PlanRepair,
        Op::Color => A::Color,
        Op::IccRead | Op::IccSelect | Op::IccImport | Op::IccRestore => A::Icc,
        Op::Acm => A::Acm,
        Op::Settings => A::Settings,
    };
    let outcome = match status {
        Status::Ok => R::Ok,
        Status::PeerDisconnect | Status::Fatal => R::Failed,
        Status::Applied => R::Applied,
        Status::Confirmed => R::Confirmed,
        Status::Cached => R::Cached,
        Status::ReadOnly => R::ReadOnly,
        Status::Skipped => R::Skipped,
        Status::Sent => R::Sent,
        Status::Rejected => R::Rejected,
        Status::Busy => R::Busy,
        Status::Unknown => R::Unknown,
        Status::Detached => R::Detached,
        Status::TrialStarted => R::TrialStarted,
        Status::Saved => R::Saved,
        Status::SaveFailed => R::SaveFailed,
    };
    Event {
        rel_ms,
        operation,
        outcome,
        suppressed,
    }
}

// Keep the last requested field independently of tray-hover caching.
// Missing samples never count as 0 RPM. Export only closed result codes.
#[derive(Default)]
pub(crate) struct Probes {
    rpm: [Option<ChannelState>; 2],
    samples: openme_protocol::diagnostics::SensorTrace,
    temperature: Option<ChannelState>,
    battery: Option<ChannelState>,
    supply: Option<ChannelState>,
    pub(crate) last_mode_request: Option<ModeRequest>,
    pub(crate) last_mode_key: Option<ModeKeyReport>,
}
impl Probes {
    pub(crate) fn remember(&mut self, frame: &openme_protocol::BoardFrame) {
        use openme_protocol::Demand;
        use ChannelState::*;
        let f = frame.ack.fields;
        let b = frame.values;
        let state = |valid| Some(if valid { Confirmed } else { NoValidReading });
        for (i, bit) in [Demand::CPU_FAN, Demand::SECOND_FAN]
            .into_iter()
            .enumerate()
        {
            if f.has(bit) {
                self.samples.last_rpm[i] = b.rpm[i].or(self.samples.last_rpm[i]);
                self.rpm[i] = match b.rpm[i] {
                    Some(0) => Some(Stopped),
                    v => state(v.is_some()),
                };
            }
        }
        if f.has(Demand::CPU_TEMP) {
            self.samples.cpu_samples = self.samples.cpu_samples.saturating_add(1);
            if b.cpu_temp.is_none() {
                self.samples.cpu_missing = self.samples.cpu_missing.saturating_add(1);
            }
            use openme_protocol::diagnostics::NativeCpu;
            self.samples.native_cpu = if b.cpu_temp.is_some() {
                NativeCpu::Sampled
            } else {
                NativeCpu::NoLiveReading
            };
            self.samples.last_cpu_c = b.cpu_temp.or(self.samples.last_cpu_c);
            self.temperature = state(b.cpu_temp.is_some());
        }
        if f.has(Demand::BATTERY) {
            self.battery = state(b.battery.is_some());
            self.supply = state(b.plugged.is_some());
        }
    }
    pub(crate) fn apply(&self, s: &mut Summary) {
        for (out, last) in s.rpm_probe.iter_mut().zip(self.rpm) {
            if *out != ChannelState::Unavailable {
                *out = last.unwrap_or(*out);
            }
        }
        if s.temperature_probe != ChannelState::Unavailable {
            s.temperature_probe = self.temperature.unwrap_or(s.temperature_probe);
        }
        s.battery_probe = self.battery.unwrap_or(s.battery_probe);
        s.supply_probe = self.supply.unwrap_or(s.supply_probe);
        if !s.basic_panel && s.control == openme_protocol::HardwareControl::Active {
            s.last_mode_request = self.last_mode_request;
            s.last_mode_key = self.last_mode_key;
        }
    }
}
pub(crate) struct Diagnostics {
    pub(crate) probes: Probes,
    build: String,
    start: Instant,
    filter: (usize, usize),
    debug: VecDeque<Event>,
    phase: CommunityPhase,
    pub(crate) scanned_plugins: Option<u16>,
    pub(crate) mode_key_worker: Option<bool>,
    pub(crate) mode_key_events: u32,
}
impl Diagnostics {
    pub(crate) fn new(build: &str, p: PanelPrefs) -> Self {
        Self {
            probes: Probes::default(),
            build: build.into(),
            start: Instant::now(),
            filter: (p.log_level, p.module),
            debug: VecDeque::new(),
            phase: CommunityPhase::Idle,
            scanned_plugins: None,
            mode_key_worker: None,
            mode_key_events: 0,
        }
    }
    pub(crate) fn configure(&mut self, p: PanelPrefs) {
        let filter = (p.log_level, p.module);
        if self.filter != filter {
            self.debug.retain(|e| e.enabled(filter.0, filter.1));
            self.filter = filter;
        }
    }
    pub(crate) fn record(&mut self, op: Op, status: Status) {
        if self.filter.0 != 0 {
            let e = event(0, op, status, 0);
            self.trace(e.operation, e.outcome);
        }
    }
    pub(crate) fn trace(&mut self, operation: Activity, outcome: ResultCode) {
        let mut e = Event {
            rel_ms: 0,
            operation,
            outcome,
            suppressed: 0,
        };
        if e.enabled(self.filter.0, self.filter.1) {
            e.rel_ms = self.start.elapsed().as_millis() as u64;
            remember(&mut self.debug, e);
        }
    }
    pub(crate) fn update(&mut self, phase: CommunityPhase) {
        if self.phase == phase {
            return;
        }
        self.phase = phase;
        let status = match phase {
            CommunityPhase::Failed | CommunityPhase::Retry => ResultCode::Failed,
            CommunityPhase::Verified => ResultCode::Confirmed,
            _ => ResultCode::Ok,
        };
        self.trace(Activity::Update(phase), status);
    }
    pub(crate) fn elapsed_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }
    #[cfg(test)]
    pub(crate) fn page(
        &self,
        s: &Snapshot,
        part: u32,
        audit: Option<&Audit>,
    ) -> DomainResult<PagePayload> {
        self.page_on_power(s, part, audit, None)
    }
    pub(crate) fn page_on_power(
        &self,
        s: &Snapshot,
        part: u32,
        audit: Option<&Audit>,
        ac_online: Option<bool>,
    ) -> DomainResult<PagePayload> {
        if part != 0 {
            return Err(DomainError::Peer("report part"));
        }
        let mut summary = Summary::capture(&self.build, s);
        summary.ac_online = ac_online;
        self.probes.apply(&mut summary);
        summary.scanned_plugins = self.scanned_plugins;
        let mut report = SupportReport {
            summary,
            machine: audit.map(|a| a.machine.clone()).unwrap_or_default(),
            audit: Vec::new(),
            debug: Vec::new(),
            dropped: 0,
        };
        if !s.declarative && s.hardware == openme_protocol::HardwareControl::Active {
            report.summary.mode_key_worker = self.mode_key_worker;
            report.summary.mode_key_events = self.mode_key_worker.map(|_| self.mode_key_events);
            report.machine.native = audit.filter(|a| a.machine.ec_features.is_some()).map(|a| {
                let mut trace = a.native.borrow().clone();
                trace.sampling = self.probes.samples;
                // Native MechrevoHALImpl has no package-temperature reader.
                // The UI's independent PDH zone is never a package sample.
                use openme_protocol::diagnostics::NativeCpu;
                if trace.sampling.native_cpu == NativeCpu::NoLiveReading
                    && trace.sampling.last_cpu_c.is_none()
                    && trace.sampling.cpu_missing == trace.sampling.cpu_samples
                {
                    trace.sampling.native_cpu = NativeCpu::NativeReaderUnavailable;
                }
                trace
            });
            report.machine.unrecognized_mode = audit
                .and_then(|a| a.unrecognized.borrow().clone())
                .filter(|v| {
                    v.origin == openme_protocol::diagnostics::ModeOrigin::Startup
                        || (s.mode_unknown() && s.mode_pending)
                });
            report.machine.factory = audit.and_then(|a| a.factory.borrow().clone());
            report.machine.turbo_submode = audit
                .and_then(|a| *a.turbo.borrow())
                .map(|t| t.for_snapshot(s.mode, s.mode_pending, s.turbo_submode.active));
            if let Some(f) = report.machine.factory.as_mut() {
                for (n, source) in f.sources.iter_mut().enumerate() {
                    if *source == CurveSource::Live && (s.mode_pending || s.mode != n) {
                        *source = CurveSource::ObservedCache;
                        if f.limits.is_none() {
                            f.curves[n] = None;
                            *source = CurveSource::Missing;
                            f.observed_mask &= !(1 << n);
                            f.complete = false;
                        }
                    }
                }
            }
        }
        if report.summary.full {
            if let Some(a) = audit {
                report.summary.previous_exit = a.previous_exit;
                (report.audit, report.dropped) = a.recent();
            }
            report.debug = self.debug.iter().copied().collect();
        }
        report.page().map_err(DomainError::Peer)
    }
}

#[test]
fn q74_diagnostics_independent_telemetry_outcomes() {
    use openme_protocol::{BoardFrame, BoardValues, Demand, PlanAck};
    use ChannelState::*;
    let mut p = Probes::default();
    let mut frame = BoardFrame {
        ack: PlanAck {
            id: 1,
            fields: Demand(Demand::CPU_FAN | Demand::SECOND_FAN | Demand::CPU_TEMP),
            allow_gpu: false,
            sample_gpu: false,
        },
        mode: 1,
        running: 0,
        epoch: 0,
        values: BoardValues {
            rpm: [Some(0), None],
            cpu_temp: Some(43),
            ..Default::default()
        },
    };
    p.remember(&frame);
    assert_eq!(p.rpm, [Some(Stopped), Some(NoValidReading)]);
    assert_eq!(p.temperature, Some(Confirmed));
    assert_eq!(p.supply, None);
    let s = openme_core_domain::SimHost::isolated(
        0,
        openme_protocol::OperationLease {
            generation: openme_protocol::SessionGeneration(1),
            serial: 1,
        },
    )
    .unwrap();
    let mut summary = Summary::capture("0123456789abcdef0123456789abcdef", s.current());
    p.apply(&mut summary);
    assert_eq!(summary.temperature_probe, Confirmed);
    assert_eq!(summary.rpm_probe[0], Stopped);
    frame.ack.fields = Demand(Demand::BATTERY);
    frame.values = BoardValues {
        battery: Some(0),
        plugged: None,
        ..Default::default()
    };
    p.remember(&frame);
    assert_eq!(p.battery, Some(Confirmed));
    assert_eq!(p.supply, Some(NoValidReading));
    assert_eq!(p.rpm[0], Some(Stopped));
}

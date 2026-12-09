//! System/EC readings and on-demand tray telemetry owned by the resident actor.
#[cfg(test)]
#[test]
fn telemetry_cleanup_contract() {
    let source: serde_json::Value=serde_json::from_str(include_str!("../../../../contracts/telemetry-switch/v1/cases.json")).unwrap();
    let mut t=Telemetry::default();t.generation=7;
    t.summary=Some(SystemSummaryFact { sampled_at:Some("Kept".into()), ..SystemSummaryFact::default() });
    t.latest_system=t.summary.clone(); let kept=json!(t.summary);
    t.details=Some(DetailedTelemetryFact::default());t.power=Some(OverviewPowerFact::default());t.tray=Some(TraySampleFact::default());
    t.invalidate();assert_eq!(json!(t.generation),source["CleanupExpected"]["AfterInvalidateGeneration"]);
    assert!(t.details.is_none()&&t.power.is_none()&&t.tray.is_none());assert_eq!(json!(t.summary),kept);
    t.stop_sampling();assert!(t.power_mode.is_none());t.idle();assert!(t.latest_system.is_none()&&t.summary.is_none());
}
use super::{
    hardware::HardwareSession,
    pdh::ThermalZones,
    platform::{ac_online, unix_ms},
    windows_gpu::{TrayGpu, TrayReading},
};
use super::state_snapshot::*;
#[cfg(test)]
use serde_json::json;
use std::{
    mem::size_of,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::FILETIME,
    System::{
        Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::GetSystemTimes,
    },
};
#[derive(Default)]
struct System {
    last: Option<(u64, u64, u64)>,
}
fn ft(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}
impl System {
    fn read(&mut self, at: &Option<String>) -> SystemSummaryFact {
        let (mut idle, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        let mut cpu = None;
        if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_ok() {
            let current = (ft(idle), ft(kernel), ft(user));
            if let Some((a, b, c)) = self.last {
                if current.0 >= a && current.1 >= b && current.2 >= c {
                    let total = current.1 - b + current.2 - c;
                    if total > 0 {
                        cpu = Some(
                            (100.0 * (1.0 - (current.0 - a) as f64 / total as f64))
                                .clamp(0.0, 100.0),
                        );
                    }
                }
            }
            self.last = Some(current);
        }
        let mut memory = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        let memory_ok = unsafe { GlobalMemoryStatusEx(&mut memory) }.is_ok();
        let mut power = SYSTEM_POWER_STATUS::default();
        let power_ok = unsafe { GetSystemPowerStatus(&mut power) }.is_ok();
        SystemSummaryFact { sampled_at:at.clone(), cpu_percent:cpu,
            used_memory_gi_b:memory_ok.then(||(memory.ullTotalPhys-memory.ullAvailPhys) as f64/1073741824.0),
            total_memory_gi_b:memory_ok.then(||memory.ullTotalPhys as f64/1073741824.0),
            battery_percent:(power_ok&&power.BatteryLifePercent<=100&&power.BatteryFlag&128==0).then_some(power.BatteryLifePercent),
            on_ac:(power_ok&&power.ACLineStatus<=1).then_some(power.ACLineStatus==1),
            charging:(power_ok&&power.BatteryFlag!=255&&power.BatteryFlag&128==0).then_some(power.BatteryFlag&8!=0) }
    }
}
#[derive(Default)]
pub struct Telemetry {
    system: System,
    tray_gpu: TrayGpu,
    tray_thermal: ThermalZones,
    tray_cpu: Option<(Instant, i32)>,
    generation: u64,
    power_at: Option<Instant>,
    power_mode: Option<u8>,
    power: Option<OverviewPowerFact>,

    pub latest_system: Option<SystemSummaryFact>,
    pub summary: Option<SystemSummaryFact>,
    pub details: Option<DetailedTelemetryFact>,
    pub tray: Option<TraySampleFact>,
}
impl Telemetry {
    pub fn clear_details(&mut self) {
        self.details = None;
    }
    pub fn invalidate(&mut self) {
        self.clear_details();
        self.power_at = None;
        self.power = None;
        self.clear_tray();
        self.generation = self.generation.wrapping_add(1);
    }
    pub fn stop_sampling(&mut self) {
        self.clear_details();
        self.power_at = None;
        self.power_mode = None;
        self.power = None;
    }
    pub fn idle(&mut self) {
        self.stop_sampling();
        self.latest_system = None;
        self.summary = None;
        self.clear_tray();
        self.system.last = None;
    }
    pub fn clear_tray(&mut self) {
        self.tray = None;
        self.tray_gpu = TrayGpu::default();
        self.clear_tray_thermal();
    }
    fn clear_tray_thermal(&mut self) {
        self.tray_thermal = ThermalZones::default();
        self.tray_cpu = None;
    }
    pub fn sample(
        &mut self,
        demand: u8,
        tray_enabled: bool,
        hardware: &mut HardwareSession,
        tray_hover: bool,
    ) {
        let at = super::panel_wire::utc_iso(
            u64::try_from(unix_ms()).unwrap_or(0)
        );
        let summary = self.system.read(&at);
        self.latest_system = Some(summary.clone());
        self.summary = if demand != 0 {
            Some(summary.clone())
        } else {
            None
        };
        let details_requested = matches!(demand, 2..=4);
        if !details_requested && !tray_enabled {
            self.clear_tray();
            self.stop_sampling();
            return;
        }
        let (mut fan_cpu, mut fan_gpu, mut battery, mut boost) = (None, None, None, None);
        let ready = hardware.admission["ready"] == true;
        let discrete = hardware.admission["discrete_gpu"].as_bool();
        let gpu_on_ac = discrete != Some(false) && ac_online() == Some(true);
        if ready && (details_requested || demand == 0 && tray_enabled && gpu_on_ac) {
            let driver = openrevo_core::hal::get_hardware_driver();
            if let Ok((cpu, gpu)) = driver.read_fan_rpm() {
                fan_cpu = Some(cpu);
                fan_gpu = Some(gpu);
            }
            if details_requested && hardware.classic() {
                use openrevo_core::driver::wmi_ec as ec;
                battery = hardware.battery_limit();
                boost = ec::wmi_read_ec(ec::ADDR_FAN_BOOST_CLAMP).map(|v| v & 64 != 0);
            }
        }
        let active_discrete = gpu_on_ac && fan_gpu.is_some_and(|v| v > 0);
        let allow_gpu = discrete == Some(false) || active_discrete;
        let sample_gpu = active_discrete && matches!(demand, 2 | 4);
        let core_cpu = if ready {
            super::hardware::query_state(24)
                .ok()
                .and_then(|v| v.as_i64())
                .and_then(|v| i32::try_from(v).ok())
                .filter(|v| *v > 0 && *v < 125)
        } else {
            None
        };
        if !tray_enabled || core_cpu.is_some() {
            self.clear_tray_thermal();
        } else if tray_hover {
            self.tray_cpu = self.tray_thermal.read().map(|value| (Instant::now(), value));
        } else if self.tray_cpu.is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(5)) {
            self.clear_tray_thermal();
        }
        let power_due = demand == 2
            && ready
            && (self
                .power_at
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(6))
                || self.power_mode != hardware.mode);
        if power_due {
            self.power_at = Some(Instant::now());
            self.power_mode = hardware.mode;
            self.power = hardware.overview_power().ok();
        }
        let gpu = if tray_enabled && active_discrete && demand == 0 {
            self.tray_gpu.sample(tray_hover)
        } else {
            self.tray_gpu = TrayGpu::default();
            TrayReading::default()
        };
        self.tray = if tray_enabled {
            Some(TraySampleFact { at:at.clone(), cpu:core_cpu.or_else(|| self.tray_cpu.map(|(_, value)| value)), cpu_percent:summary.cpu_percent,
                gpu:gpu.temperature, gpu_percent:gpu.usage, gpu_read:gpu.temperature.is_some() || gpu.usage.is_some() })
        } else {
            None
        };
        self.details = if details_requested {
            Some(DetailedTelemetryFact { ec:ready.then(||EcTelemetryFact { cpu_fan:fan_cpu.map(u64::from), gpu_fan:fan_gpu.map(u64::from),
                    battery_limit:battery, fan_boost:boost, status:"Core硬件读取".into() }),
                temperature:ThermalTelemetryFact { cpu:core_cpu, gpu:None, cpu_source:if core_cpu.is_some() {"Core 硬件温度"} else {"待前台读取"}.into() },
                overview:None, power:if demand==2{self.power.clone()}else{None},
                sampling:SamplingPlanFact { at, demand, generation:self.generation, allow_gpu,
                    sample_gpu, discrete, core_cpu, probe_caps:power_due && sample_gpu } })
        } else {
            None
        };
    }
}

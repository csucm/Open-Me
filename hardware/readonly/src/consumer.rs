//! Typed UI projection with a demand-gated, display-only thermal reference.
use super::{
    live::{Grant, LiveSource, EXPIRY},
    *,
};
use native_metrics::{CpuSample, GpuSample};
use std::time::Duration;

#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub struct Memory {
    pub shared: bool,
    pub used: Option<u64>,
    pub limit: Option<u64>,
    pub reserved: Option<u64>,
}
#[derive(Default, Clone, PartialEq, Debug)]
pub struct Readings {
    pub adapter_name: Option<String>,
    pub cpu_temp_thermal_zone: bool,
    pub temp: [Option<u16>; 2],
    pub rpm: [Option<u16>; 2],
    pub mhz: [Option<u16>; 3],
    pub usage: [Option<u16>; 2],
    pub watts: [Option<u16>; 2],
    pub cpu_estimated: bool,
    pub memory: Memory,
    pub battery: Option<u16>,
    pub plugged: Option<bool>,
    pub pl1: Option<u16>,
    pub tgp: Option<u16>,
}
/// Independently delivered board and integrated-adapter facts. A registration
/// alone never authorizes probing either one from this crate.
#[derive(Clone)]
pub struct Supplement {
    pub integrated_ready: bool,
    pub grant: Grant,
    pub at: Duration,
    pub epoch: u64,
    pub mode: usize,
    pub running: usize,
    pub pl1: Option<u16>,
    pub cached_limits: Option<(u16, u16)>,
    pub rpm: [Option<u16>; 2],
    pub cpu_temp: Option<u16>,
    pub battery: Option<u16>,
    pub plugged: Option<bool>,
    pub integrated: Option<GpuSample>,
    pub reserved: Option<u64>,
}
fn watts(v: f32) -> bool {
    v.is_finite() && (0.0..=65535.0).contains(&v)
}
pub(super) fn cpu(mut v: CpuSample) -> CpuSample {
    v.usage = v.usage.filter(|n| *n <= 100);
    v.mhz = v.mhz.filter(|n| (1..=65535).contains(n));
    v.power_w = v.power_w.filter(|n| watts(*n));
    v.power_estimated &= v.power_w.is_some();
    v
}
/// One line of device-provided text, bounded in Unicode scalar values.
pub fn clean_model(value: &str) -> Option<String> {
    let mut name: String = value
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .skip_while(|c| c.is_whitespace())
        .take(96)
        .collect();
    name.truncate(name.trim_end().len());
    (!name.is_empty()).then_some(name)
}
pub(super) fn gpu(mut g: GpuSample) -> GpuSample {
    g.adapter_name = g.adapter_name.as_deref().and_then(clean_model);
    g.usage = g.usage.filter(|n| *n <= 100);
    g.temperature = g.temperature.filter(|n| (1..=254).contains(n));
    g.core_mhz = g.core_mhz.filter(|n| (1..=65535).contains(n));
    g.memory_mhz = g.memory_mhz.filter(|n| (1..=65535).contains(n));
    g.power_w = g.power_w.filter(|n| watts(*n));
    g.memory_total_bytes = g.memory_total_bytes.filter(|n| *n != 0);
    g.memory_used_bytes = g
        .memory_used_bytes
        .filter(|n| g.memory_total_bytes.is_some_and(|m| *n <= m));
    g
}
// The DXGI factory and performance counters belong to the existing sampling
// thread, never to the movable IPC adapter. Only an integrated-only contract
// and a unique physical integrated adapter can satisfy this request.
fn shared_gpu(f: Demand, generic: bool) -> Option<(GpuSample, Option<u64>)> {
    thread_local! {
        static READER: std::cell::RefCell<openrevo_readonly::windows_gpu::Gpu> = Default::default();
    }
    READER.with(|reader| {
        let v = reader.borrow_mut().read(
            if generic { None } else { Some(false) },
            f.has(Demand::GPU_METRICS | Demand::GPU_TEMP),
            f.has(Demand::VRAM),
        )?;
        if v["AdapterKind"].as_str() != Some("Integrated") {
            return None;
        }
        let number = |key: &str| v[key].as_u64()?.try_into().ok();
        Some((
            GpuSample {
                adapter_name: v["AdapterName"].as_str().and_then(clean_model),
                temperature: number("Temperature"),
                core_mhz: number("CoreMhz"),
                memory_mhz: number("MemoryMhz"),
                usage: number("Usage"),
                power_w: v["PowerW"].as_f64().map(|n| n as f32),
                memory_total_bytes: v["SharedLimitBytes"].as_u64(),
                memory_used_bytes: v["SharedUsedBytes"].as_u64(),
            },
            v["MemoryTotalBytes"].as_u64(),
        ))
    })
}
impl LiveSource {
    pub fn readings(
        &mut self,
        s: &Snapshot,
        active: Option<Grant>,
        grant: Grant,
        now: Duration,
        extra: Option<&Supplement>,
    ) -> Checked<Readings> {
        self.readings_with(s, active, grant, now, extra, || {
            openrevo_readonly::pdh::ThermalZones::default().read()
        })
    }
    fn readings_with(
        &mut self,
        s: &Snapshot,
        active: Option<Grant>,
        g: Grant,
        now: Duration,
        extra: Option<&Supplement>,
        read: impl FnOnce() -> Option<i32>,
    ) -> Checked<Readings> {
        self.reuse_limits(extra.is_some_and(|e| e.current(s, g, now) && e.cached_limits.is_some()));
        let samples = self.poll(s, active, g, now)?;
        let integrated = extra
            .filter(|e| {
                e.current(s, g, now)
                    && e.integrated.is_none()
                    && ((s.panel_route.is_some_and(|r| r.integrated()) && s.profile == 2)
                        || (s.panel_read.integrated() && e.integrated_ready))
                    && g.ack.allow_gpu
                    && !g.ack.sample_gpu
                    && g.ack.fields.has(Demand::GPU_FIELDS)
            })
            .and_then(|e| {
                let (metrics, reserved) = shared_gpu(g.ack.fields, s.panel_read.integrated())?;
                Some(Supplement {
                    integrated: Some(metrics),
                    reserved,
                    ..e.clone()
                })
            });
        let mut r = project_ui(s, g, now, samples, integrated.as_ref().or(extra));
        if g.ack.fields.has(Demand::CPU_TEMP)
            && extra.is_some_and(|e| e.current(s, g, now) && e.cpu_temp.is_none())
        {
            r.temp[0] = self.zone(read);
            r.cpu_temp_thermal_zone = r.temp[0].is_some();
        }
        Ok(r)
    }
}
impl Supplement {
    fn current(&self, s: &Snapshot, g: Grant, now: Duration) -> bool {
        self.grant == g
            && self.epoch == s.switching.epoch
            && self.mode == s.mode
            && self.running == s.prefs.running_gpu
            && self.at >= g.confirmed_at
            && now.checked_sub(self.at).is_some_and(|age| age < EXPIRY)
    }
}
fn project_ui(
    s: &Snapshot,
    g: Grant,
    now: Duration,
    v: &Samples,
    extra: Option<&Supplement>,
) -> Readings {
    let mut r = Readings::default();
    let f = g.ack.fields;
    let extra = extra.filter(|e| e.current(s, g, now));
    if let Some(e) = extra {
        if f.has(Demand::CPU_TEMP) {
            r.temp[0] = e.cpu_temp.filter(|n| (1..=254).contains(n));
        }
        if f.has(Demand::CPU_FAN) {
            r.rpm[0] = e.rpm[0].filter(|n| *n < u16::MAX);
        }
        if f.has(Demand::SECOND_FAN)
            && (s.fans.count() == 2
                || s.panel_read.sensors()
                || s.panel_route.is_some_and(|r| r.rpm()))
        {
            r.rpm[1] = e.rpm[1].filter(|n| *n < u16::MAX);
        }
        if f.has(Demand::BATTERY) {
            r.battery = e.battery.filter(|n| *n <= 100);
            r.plugged = e.plugged;
        }
    }
    if f.has(Demand::CPU_METRICS) {
        if let Some(c) = v.cpu.clone().map(cpu) {
            r.usage[0] = c.usage.map(|x| x as u16);
            r.mhz[0] = c.mhz.map(|x| x as u16);
            r.watts[0] = c.power_w.map(|x| x.round() as u16);
            r.cpu_estimated = c.power_estimated;
        }
    }
    let discrete = s.discrete_telemetry() && g.ack.allow_gpu && g.ack.sample_gpu;
    let integrated = (s.profile == 2
        || s.panel_read.integrated() && extra.is_some_and(|e| e.integrated_ready))
        && g.ack.allow_gpu
        && !g.ack.sample_gpu;
    let metrics = if discrete {
        v.gpu.as_ref()
    } else if integrated {
        extra.and_then(|e| e.integrated.as_ref())
    } else {
        None
    };
    if let Some(m) = metrics.cloned().map(gpu) {
        if f.has(Demand::GPU_TEMP) {
            r.temp[1] = m.temperature.map(|n| n as u16);
        }
        if f.has(Demand::GPU_METRICS) {
            r.adapter_name = m.adapter_name;
            r.usage[1] = m.usage.map(|n| n as u16);
            r.watts[1] = m.power_w.map(|x| x.round() as u16);
            r.mhz[1] = m.core_mhz.map(|n| n as u16);
            r.mhz[2] = m.memory_mhz.map(|n| n as u16);
        }
        if f.has(Demand::VRAM) {
            r.memory = Memory {
                shared: integrated,
                used: m.memory_used_bytes,
                limit: m.memory_total_bytes,
                reserved: if integrated {
                    extra.and_then(|e| e.reserved)
                } else {
                    None
                },
            };
        }
    }
    if f.has(Demand::FACTORY | Demand::CPU_PL1) && s.mode < 3 {
        r.pl1 = extra.and_then(|e| e.pl1).filter(|n| (1..=254).contains(n));
        if discrete && f.has(Demand::FACTORY) {
            let limits = v
                .factory
                .and_then(|(a, b)| Some((u16::try_from(a).ok()?, u16::try_from(b).ok()?)))
                .or_else(|| extra.and_then(|e| e.cached_limits));
            r.tgp = limits.and_then(|(a, b)| {
                let total = a.checked_add(b)?;
                (a > 0 && b > 0 && total <= 255).then_some(if s.mode == 0 { a } else { total })
            });
        }
    }
    r
}
#[cfg(test)]
mod tests;

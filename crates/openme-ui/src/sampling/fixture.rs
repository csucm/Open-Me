//! Deterministic inputs for the isolated pair. No OS or sensor API.
#![forbid(unsafe_code)]
use super::capacity;
use openme_protocol::{Demand, PlanAck, Snapshot};
use openme_ui_core::view::{GpuMemory, Readings};

// Integer triangle waves use the applied snapshot, never a draft.
pub(super) fn sample(s: &Snapshot, grant: PlanAck, seconds: u64, tag: Option<&str>) -> Readings {
    let fields = grant.fields;
    let mut out = Readings::default();
    let pulse = |period: u64, phase: u64| {
        ((seconds % (2 * period) + phase) % (2 * period)).abs_diff(period) as u16
    };
    let wave = |period| pulse(period, 0);
    let t = &s.prefs.tuning;
    let custom = s.mode == 3;
    let model = super::models::power(s.profile);
    let budget = if custom {
        Some(t.values[0] as u16)
    } else {
        model.pl1(s.mode)
    };
    let cpu_cap = budget.unwrap_or_default();
    let boost = s.toggles[6];
    let fan = |i: usize, load: u16| {
        if boost {
            5500
        } else if custom && t.custom_fans {
            u16::from(t.fans[i][(load / 13).min(7) as usize]) * 55
        } else {
            1400 + load * 34
        }
    };
    if fields.has(Demand::CPU_MINI | Demand::CPU_METRICS) {
        let load = (6 + cpu_cap / 4 + wave(17) * 2 + pulse(7, 5) * 2 + pulse(3, 2) * 3).min(100);
        if fields.has(Demand::CPU_METRICS) {
            out.mhz[0] = Some(1800 + load * 36);
            out.usage[0] = Some(load);
            out.watts[0] = budget.map(|cap| (cap * (load + 12) / 100).min(cap));
        }
        if fields.has(Demand::CPU_TEMP) {
            let limit = if custom && t.temp_limit {
                t.values[3] as u16
            } else {
                98
            };
            out.temp[0] =
                Some((36 + load / 2 + wave(6) / 2 - if boost { 7 } else { 0 }).min(limit));
        }
        if fields.has(Demand::CPU_FAN) {
            out.rpm[0] = Some(fan(0, load));
        }
    }
    // The EC tachometer has its own demand and synthetic load. No GPU query.
    if s.fans == openme_protocol::FanTopology::Dual && fields.has(Demand::SECOND_FAN) {
        let load = (8 + pulse(19, 13) * 2 + wave(11) * 2 + s.mode as u16 * 4).min(100);
        out.rpm[1] = Some(fan(1, load));
    }
    if s.profile == 2 && grant.allow_gpu && !grant.sample_gpu && fields.has(Demand::GPU_FIELDS) {
        // The integrated fixture has no discrete power budget or clock offsets.
        // Memory can be visible on its own. Its percentage uses unrounded bytes.
        let load = 6 + pulse(16, 7) * 2 + wave(9) * 2 + pulse(4, 1) * 3 + s.mode as u16 * 4;
        if fields.has(Demand::GPU_METRICS) {
            out.mhz[1] = Some(350 + load * 20);
            out.usage[1] = Some(load);
            out.watts[1] = Some(2 + load / 5);
        }
        if fields.has(Demand::GPU_TEMP) {
            out.temp[1] = Some(34 + load / 2 + wave(5) / 2 - if boost { 5 } else { 0 });
        }
        if fields.has(Demand::VRAM) {
            let used_mb = 640 + load * 42 + pulse(11, 4) * 91;
            out.memory = GpuMemory::Shared {
                used: if tag == Some(openme_protocol::SHARED_TAG) {
                    [
                        Some(9_949_999_999),
                        Some(9_950_000_000),
                        Some(15_900_000_000),
                        Some(16_000_000_000),
                        None,
                    ][((seconds / 3) % 5) as usize]
                } else {
                    Some(u64::from(used_mb) * 1_000_000)
                },
                limit: Some(capacity(tag)),
                reserved: Some(500_000_000),
            };
            out.mhz[2] = Some(3200);
        }
    } else if fields.has(Demand::GPU_FIELDS)
        && s.profile != 2
        && s.prefs.running_gpu != 0
        && grant.allow_gpu
        && grant.sample_gpu
    {
        let turbo = custom && t.turbo;
        let cap = if custom && !turbo {
            Some(t.values[4] as u16 + if t.boost { t.values[5] as u16 } else { 0 })
        } else {
            model.gpu.map(|(_, _, max)| max)
        };
        let load = (5
            + pulse(19, 13) * 2
            + pulse(8, 3) * 2
            + wave(3) * 3
            + if s.prefs.running_gpu == 2 { 18 } else { 0 }
            + s.mode as u16 * 4)
            .min(100);
        if fields.has(Demand::GPU_METRICS) {
            out.mhz[1] = Some(600 + load * 21 + if turbo { t.values[6] as u16 } else { 0 });
            out.usage[1] = Some(load);
            out.watts[1] = cap.map(|max| max * load / 100);
        }
        if fields.has(Demand::GPU_TEMP) {
            out.temp[1] = Some(35 + load / 2 + wave(7) / 2 - if boost { 6 } else { 0 });
        }
        if fields.has(Demand::VRAM) {
            let used = 12 + load / 3 + wave(11) + pulse(5, 4) * 2;
            out.memory = GpuMemory::Dedicated { tenths: used };
            out.mhz[2] = Some(8001 + if turbo { t.values[7] as u16 } else { 0 });
        }
    }
    if fields.has(Demand::BATTERY) {
        // The simulated charge is independent of the charge-limit preference.
        let phase = (seconds / 30) % 12;
        out.battery = if tag == Some(openme_protocol::BATTERY_TAG) {
            let step = ((seconds / 3) % 16) as usize;
            [
                None,
                Some(0),
                Some(1),
                Some(4),
                Some(20),
                Some(21),
                Some(50),
                Some(51),
                Some(100),
            ][step.min(16 - step)]
        } else {
            Some(72 + phase.abs_diff(6) as u16)
        };
        out.plugged = Some(phase >= 6);
    }
    out
}

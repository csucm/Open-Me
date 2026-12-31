//! Pure conversion and readback checks. A plan is never a device receipt.
use super::{boundary, power_mode};
use openme_protocol::{
    Checked, Command, Effect, Outcome, ResultFacts, Snapshot, Tuning, TuningAccess,
};
use openrevo_core::{
    driver::uefi_nvram::GpuModeHardwareStatus,
    hal::{BatteryHealthMode, HardwarePowerMode},
    system::config::{CustomProfileConfig, FanCurvePoint},
};

// Compile-only signatures. No driver instance, monitor enumeration or GPU query.
const _: fn() = || {
    use openrevo_core::hal::{HalError, HardwareDriver, MechrevoHardwareHAL};
    type Driver = dyn HardwareDriver;
    let _: fn(&Driver, u8) -> Result<(), HalError> =
        <Driver as MechrevoHardwareHAL>::set_monochrome_backlight;
    let _: fn(&Driver) -> Option<u8> =
        <Driver as MechrevoHardwareHAL>::read_live_monochrome_backlight;
    let _: fn(&Driver, u8, u8, u8, u8) -> Result<(), HalError> =
        <Driver as HardwareDriver>::set_keyboard_effect;
    let _: fn() -> GpuModeHardwareStatus = openrevo_core::driver::uefi_nvram::read_gpu_mode;
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Integrated,
    Hybrid,
    Discrete,
}

impl Route {
    fn index(n: usize) -> Checked<Self> {
        match n {
            0 => Ok(Self::Integrated),
            1 => Ok(Self::Hybrid),
            2 => Ok(Self::Discrete),
            _ => Err("invalid GPU route"),
        }
    }
    pub fn observed(status: &GpuModeHardwareStatus) -> Checked<Self> {
        boundary(|| {
            match (
                status.hardware_read,
                &status.error,
                status.current_mode.as_str(),
            ) {
                (true, None, "igpu") => Ok(Self::Integrated),
                (true, None, "hybrid") => Ok(Self::Hybrid),
                (true, None, "dgpu") => Ok(Self::Discrete),
                _ => Err("GPU readback unavailable"),
            }
        })
    }
}

pub enum Intent {
    Mode(HardwarePowerMode),
    Brightness(u8),
    Battery(BatteryHealthMode),
    Gpu {
        target: Route,
        expected: Route,
        running: Route,
        epoch: u64,
        hot: bool,
    },
    ReadGpu,
    Tuning {
        profile: CustomProfileConfig,
        access: TuningAccess,
    },
    CpuFans,
    White(u8),
    KeyboardEffect(u8),
    KeyboardLevel(u8),
    Refresh {
        panel: String,
        previous: u32,
        target: u32,
    },
}
#[cfg(test)]
use openrevo_core::system::display::DisplayMonitor;

#[derive(Clone, Copy)]
pub enum GpuRead {
    Routes(Route, Route, openme_protocol::GpuSwitch),
    PanelOnly,
}

#[cfg(test)]
impl Intent {
    // A panel token is never a Windows device name. Resolve against an
    // independently supplied, unambiguous internal monitor observation.
    pub fn refresh_device<'a>(&self, monitors: &'a [DisplayMonitor]) -> Checked<&'a str> {
        boundary(|| {
            let Self::Refresh {
                previous, target, ..
            } = self
            else {
                return Err("not a refresh trial");
            };
            let mut internal = monitors.iter().filter(|m| m.is_internal);
            let m = internal.next().ok_or("internal panel unavailable")?;
            if internal.next().is_some()
                || m.device_name.is_empty()
                || m.device_name.contains('\0')
                || m.current_hz != *previous
                || !m.supported_rates.contains(target)
                || !m.supported_rates.contains(previous)
            {
                return Err("display changed or unsupported");
            }
            Ok(m.device_name.as_str())
        })
    }
}

pub(crate) fn curve(points: [u8; 8]) -> Vec<FanCurvePoint> {
    openme_model::TEMPS
        .into_iter()
        .zip(points)
        .map(|(temp, duty)| FanCurvePoint {
            temp: temp as u8,
            duty,
        })
        .collect()
}
fn profile(t: Tuning, independent: bool) -> Checked<CustomProfileConfig> {
    if !independent {
        return Err("independent fan control unavailable");
    }
    if !t.valid() {
        return Err("invalid tuning");
    }
    let [pl1, pl2, pl4, temp, base, boost, core, memory, step] = t.values;
    // Same typed fields as the resident's profile projection. Access travels
    // with the profile; retained inaccessible fields are not write requests.
    Ok(CustomProfileConfig {
        cpu_pl1_watts: pl1 as u16,
        cpu_pl2_watts: pl2 as u16,
        cpu_pl4_watts: pl4 as u16,
        cpu_temp_target_enabled: t.temp_limit,
        cpu_temp_target: temp as u8,
        bios_oc_enabled: false,
        gpu_super_perf: t.turbo,
        gpu_ctgp_enabled: true,
        gpu_ctgp_watts: base as u8,
        gpu_db_enabled: t.boost,
        gpu_db_watts: boost as u8,
        gpu_core_offset_mhz: core,
        gpu_mem_offset_mhz: memory,
        fan_ramp_rate: t.smooth,
        fan_ramp_speed_ms: step as u16,
        fan_isolated_output: independent,
        fan_curve_enabled: t.custom_fans,
        fan_curve_linked: false,
        cpu_fan_curve: curve(t.fans[0]),
        gpu_fan_curve: curve(t.fans[1]),
    })
}

pub fn map(s: &Snapshot, command: &Command) -> Checked<Intent> {
    boundary(|| {
        if !s.valid() {
            return Err("invalid source snapshot");
        }
        // Reuse protocol admission (capabilities, epoch, ranges and merged tuning).
        // The projected copy is never committed or passed off as an observation.
        let next = command.apply(s)?;
        Ok(match command {
            Command::Mode(3) => Intent::Tuning {
                profile: profile(next.prefs.tuning, !s.linked_fans_only)?,
                access: s.tuning_access(),
            },
            Command::Mode(i) => Intent::Mode(power_mode(*i)?),
            Command::TurboSubmode { .. } | Command::PrepareCustomTurbo => {
                Intent::Mode(power_mode(2)?)
            }
            Command::Brightness(n @ 10..=100) => Intent::Brightness(*n as u8),
            Command::Battery(n) => Intent::Battery(match n {
                60 => BatteryHealthMode::Station,
                80 => BatteryHealthMode::Balance,
                100 => BatteryHealthMode::LongLife,
                _ => return Err("invalid battery limit"),
            }),
            Command::Gpu {
                target,
                expected,
                running,
                epoch,
            } => Intent::Gpu {
                target: Route::index(*target)?,
                expected: Route::index(*expected)?,
                running: Route::index(*running)?,
                epoch: *epoch,
                hot: s.switching.hot(*running, *target),
            },
            Command::ReadGpu => Intent::ReadGpu,
            Command::ApplyTuning(_) => Intent::Tuning {
                profile: profile(next.prefs.tuning, !s.linked_fans_only)?,
                access: s.tuning_access(),
            },
            Command::ApplyCpuFans { .. } => Intent::CpuFans,
            Command::White(n) => Intent::White(u8::try_from(*n).map_err(|_| "white level")?),
            Command::Lighting(effect) => Intent::KeyboardEffect(match effect {
                Effect::Off => 0,
                Effect::Static => 1,
                Effect::Rainbow => 2,
            }),
            Command::RgbLevel(n) => {
                Intent::KeyboardLevel(u8::try_from(*n).map_err(|_| "RGB level")?)
            }
            Command::BeginRefresh {
                display,
                expected_hz,
                target_hz,
            } if s.trial.is_none() => Intent::Refresh {
                panel: display.clone(),
                previous: u32::from(*expected_hz),
                target: u32::from(*target_hz),
            },
            _ => return Err("no hardware mapping"),
        })
    })
}

// Only verifies a *confirmed* readback. Unknown, sent, rejected, persistence
// failures and refresh trials keep their original axes; never upgrade them.
pub fn check_confirmed(
    s: &Snapshot,
    cmd: &Command,
    actual: &Snapshot,
    outcome: Outcome,
    facts: Option<&ResultFacts>,
) -> Checked<()> {
    boundary(|| {
        let intent = map(s, cmd)?;
        if s.turbo_submode.supported
            && matches!(
                cmd,
                Command::Mode(2) | Command::TurboSubmode { .. } | Command::PrepareCustomTurbo
            )
        {
            return s.verify_turbo(cmd, actual, outcome);
        }
        if outcome != Outcome::ReadbackConfirmed
            || matches!(intent, Intent::Refresh { .. })
            || (if matches!(intent, Intent::ReadGpu) {
                s.gpu_evidence(
                    Some((actual.gpu, actual.prefs.running_gpu)),
                    actual.switching.grants(),
                )?
            } else {
                let mut result = cmd.apply(s)?;
                if matches!(intent, Intent::Battery(_)) {
                    result.project_charge_readback(actual)?;
                }
                if matches!(cmd, Command::Mode(0..=2))
                    && (s.toggle_caps[6] || s.native_modes)
                    && (actual.toggle_caps[6] || !actual.toggles[6])
                {
                    result.toggles[6] = actual.toggles[6];
                    result.toggle_caps[6] = actual.toggle_caps[6]
                }
                result
            }) != *actual
        {
            return Err("missing or mismatched readback");
        }
        match facts {
            Some(f) if f.valid(cmd) && f.consistent(outcome) && f.device == 4 => {
                let expected = match intent {
                    Intent::ReadGpu => Some(1),
                    Intent::Gpu { hot, .. } => Some(if hot { 2 } else { 1 }),
                    _ => None,
                };
                if f.gpu_readback != expected {
                    return Err("wrong GPU readback kind");
                }
            }
            None if !cmd.representative() => (),
            _ => return Err("inconsistent device facts"),
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests;

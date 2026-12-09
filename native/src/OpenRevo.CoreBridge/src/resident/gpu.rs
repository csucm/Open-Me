//! Bounded NVML capability probe, matching the managed reference. No global
//! GpuBridge, background polling or nvidia-smi child process is constructed.
use openrevo_core::driver::nvapi;
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Offsets {
    pub core_mhz: i32,
    pub memory_mhz: i32,
}
pub use openrevo_readonly::gpu_capabilities::Capabilities;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct GpuState {
    pub capabilities: Capabilities,
    pub offsets: Option<Offsets>,
}
impl GpuState {
    pub fn integrated() -> Self {
        Self {
            capabilities: Capabilities::unknown("集成显卡"),
            offsets: None,
        }
    }
    pub fn probe() -> Self {
        let mut capabilities = Capabilities::probe();
        if !capabilities.supported {
            return Self {
                capabilities,
                offsets: None,
            };
        }
        if nvapi::get_gpu_full_name().as_deref() != Some(capabilities.name.as_str()) {
            return Self {
                capabilities: Capabilities::unknown(capabilities.name),
                offsets: None,
            };
        }
        let state = nvapi::get_gpu_clock_state();
        if let Some(state) = state.as_ref() {
            capabilities.core_offset_max = if state.core_editable {
                state.core_max_mhz.clamp(0, 250)
            } else {
                0
            };
            capabilities.memory_offset_max = if state.memory_editable {
                state.memory_max_mhz.clamp(0, 1000)
            } else {
                0
            };
        }
        Self {
            capabilities,
            offsets: state.map(|s| Offsets {
                core_mhz: s.core_mhz,
                memory_mhz: s.memory_mhz,
            }),
        }
    }
}

pub(super) fn factory_offsets(leaving_custom: bool) -> Result<Option<(i32, i32)>, String> {
    let offsets = nvapi::get_gpu_clock_offsets();
    if offsets == Some((0, 0)) || (offsets.is_none() && !leaving_custom) {
        return Ok(None);
    }
    // Only a possible reset or an unreadable custom state needs the model gate.
    let capabilities = Capabilities::probe();
    if !capabilities.supported
        || nvapi::get_gpu_full_name().as_deref() != Some(capabilities.name.as_str())
    {
        return Ok(None);
    }
    offsets
        .map(Some)
        .ok_or_else(|| "无法确认显卡超频状态，请先重新读取".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits_require_supported_name_and_physical_envelope() {
        assert!(!Capabilities::from_limits("RTX 2060".into(), 80, 115).supported);
        assert!(!Capabilities::from_limits("RTX 4060".into(), 100, 90).supported);
        let caps = Capabilities::from_limits("RTX 4060".into(), 80, 140);
        assert!(caps.supported && caps.configurable_base);
        assert_eq!(
            (caps.floor_watts, caps.base_max_watts, caps.boost_max_watts),
            (80, 115, 25)
        );
    }
}

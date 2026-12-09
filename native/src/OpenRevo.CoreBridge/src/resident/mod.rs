//! Standalone native application runtime. This module does not construct a CLR
//! or forward hardware ownership to a managed resident. Deployment remains gated
//! on complete protocol/function pairing; see evidence/rc-031-native-runtime.
mod hardware;
mod platform;
pub(crate) use platform::{gm6iq0c_battery_identity, gm7tg0m_identity};
mod policy;
mod queue;
// Commands and mutable owners stay inside this resident; external hosts enter
// through run or the paired C ABI, never by constructing a second actor.
pub(super) mod runtime;
mod window;
pub fn run() -> i32 {
    window::run()
}

mod display;
mod gpu;

pub use hardware::TuningProfile;
mod osd;
mod panel;
mod payload;
#[cfg(not(feature = "visual-boundary1"))]
mod panel_presentation;
#[cfg(feature = "visual-boundary1")]
#[path = "panel_visual.rs"]
mod panel_presentation;
#[cfg(feature = "visual-boundary1")]
#[path = "../../../../contracts/transport/artifacts/v15-visual-boundary1-09b07de952137a8d613e8363fba4de0a74dc8a48ee9bdb7c0dc504342504bb43/sources/native/src/OpenRevo.CoreBridge/src/resident/visual_transition_math.g.rs"]
mod visual_transition_math;
mod panel_settings;
mod panel_wire;
pub(crate) mod protocol;

mod desktop_power;

mod pdh;
mod telemetry;
mod state_snapshot;
mod projection;

mod windows_gpu;

mod panel_sensors;

mod crypto;
mod plugins;

mod tools;
mod updates;

#[cfg(test)]
#[path = "producer_supplement_contract_checks.rs"]
mod producer_supplement_contract_checks;

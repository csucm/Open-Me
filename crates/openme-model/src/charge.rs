//! A routing label never grants access to a device or loads a plugin.
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum PluginSlot {
    Baolongda,
    Xingyao,
    Clevo,
    Ip3,
    Nuc,
    Umi,
    ExperimentalGate,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum ChargeRoute {
    Confirmed,
    #[default]
    Pending,
    LegacyBlocked,
    ExternalPlugin(PluginSlot),
    Unsupported,
}

impl ChargeRoute {
    pub fn writable(self) -> bool {
        matches!(self, Self::Confirmed)
    }
}
#[test]
fn q69_external_and_legacy_are_read_only() {
    for route in [
        ChargeRoute::LegacyBlocked,
        ChargeRoute::Pending,
        ChargeRoute::Unsupported,
        ChargeRoute::ExternalPlugin(PluginSlot::ExperimentalGate),
    ] {
        assert!(!route.writable());
    }
    assert!(ChargeRoute::Confirmed.writable());
}

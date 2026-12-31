pub use openme_model::charge::{ChargeRoute, PluginSlot};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Signal {
    #[default]
    Unknown,
    Off,
    On,
}
impl From<bool> for Signal {
    fn from(v: bool) -> Self {
        if v {
            Self::On
        } else {
            Self::Off
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChargePhase {
    #[default]
    Unknown,
    /// A readable, clean reset with no configured threshold. Missing or
    /// unfamiliar bytes must never be projected as an unrestricted battery.
    NoLimit,
    Observing,
    Observed,
    RolledBack,
    Failed,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChargeState {
    pub route: ChargeRoute,
    pub phase: ChargePhase,
    pub gate_active: Signal,
    pub reached: Signal,
    pub override_owned: Signal,
    pub support6_bit3: Signal,
    pub nvram_modern: Signal,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChargeObservation {
    pub percent: Option<u8>,
    pub state: ChargeState,
}
#[cfg(feature = "candidate")]
impl crate::Snapshot {
    // Battery.apply predicts the target, but clears facts that only a live
    // readback can supply. Both ends still compare the entire snapshot after
    // projecting just those facts onto the prediction.
    pub fn project_charge_readback(&mut self, actual: &Self) -> crate::Checked<()> {
        if self.percent != actual.percent
            || !actual.charge.writable()
            || !self.charge.compatible(actual.charge)
            || !actual.valid()
            || matches!(
                actual.charge.phase,
                ChargePhase::RolledBack | ChargePhase::Failed
            )
        {
            return Err("invalid charge readback");
        }
        self.charge = actual.charge;
        Ok(())
    }
}
impl ChargeState {
    pub fn initial_phase(admission: crate::diagnostics::ChargeAdmission) -> ChargePhase {
        if admission == crate::diagnostics::ChargeAdmission::CleanReset {
            ChargePhase::NoLimit
        } else {
            ChargePhase::Unknown
        }
    }
    pub fn for_route(route: ChargeRoute) -> Self {
        Self {
            route,
            ..Self::default()
        }
    }
    pub fn compatible(self, next: Self) -> bool {
        use ChargeRoute::*;
        self.nvram_modern == next.nvram_modern
            && (self.route == next.route
                || matches!(
                    (self.route, next.route),
                    (Confirmed, Pending) | (Pending, Confirmed)
                ))
    }
    pub fn writable(self) -> bool {
        self.route.writable()
    }
    pub fn reason(self) -> Option<&'static str> {
        Some(match self.route {
            ChargeRoute::Confirmed => return None,
            ChargeRoute::Pending => "待验证",
            ChargeRoute::LegacyBlocked => "旧机型保护",
            ChargeRoute::ExternalPlugin(_) => "需外置插件",
            ChargeRoute::Unsupported => "暂不支持",
        })
    }
    pub fn valid(self, panel: bool, percent: Option<u8>) -> bool {
        use ChargePhase::*;
        use Signal::{Off, On};
        if !matches!(percent, None | Some(60 | 80 | 100)) {
            return false;
        }
        if panel
            || matches!(
                self.route,
                ChargeRoute::Unsupported | ChargeRoute::ExternalPlugin(_)
            )
        {
            return !self.writable()
                && self.route != ChargeRoute::Pending
                && percent.is_none()
                && self == Self::for_route(self.route);
        }
        if self.writable() && self.nvram_modern == Off
            || !self.writable()
                && (self.override_owned == On || !matches!(self.phase, Unknown | Failed))
        {
            return false;
        }
        if (self.override_owned == On && !matches!(percent, Some(60 | 80)))
            || (self.reached != Signal::Unknown && percent.is_none())
        {
            return false;
        }
        match self.phase {
            NoLimit => self.writable() && percent.is_none() && self.gate_active != On,
            Observing => matches!(percent, Some(60 | 80)),
            Observed => {
                matches!(percent, Some(60 | 80)) && (self.gate_active == On || self.reached == On)
            }
            RolledBack => matches!(percent, Some(60 | 80)) && self.override_owned == Off,
            Unknown | Failed => true,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn charge_clear_requires_positive_evidence() {
        use crate::diagnostics::ChargeAdmission::*;
        for admission in [Missing, Sentinel, ManualUnrecognized, Ineligible, Preset] {
            assert_eq!(ChargeState::initial_phase(admission), ChargePhase::Unknown);
        }
        let mut clear = ChargeState {
            phase: ChargeState::initial_phase(CleanReset),
            ..ChargeState::for_route(ChargeRoute::Confirmed)
        };
        assert_eq!(clear.phase, ChargePhase::NoLimit);
        assert!(clear.valid(false, None));
        for target in [60, 80, 100] {
            assert!(!clear.valid(false, Some(target)));
        }
        clear.gate_active = Signal::On;
        assert!(!clear.valid(false, None));
        clear.gate_active = Signal::Unknown;
        clear.route = ChargeRoute::Pending;
        assert!(!clear.valid(false, None));
    }
    #[test]
    fn q69_charge_closed_schema() {
        let s = ChargeState::for_route(ChargeRoute::Confirmed);
        let value = serde_json::to_value(s).unwrap();
        for key in value.as_object().unwrap().keys() {
            let mut missing = value.clone();
            missing.as_object_mut().unwrap().remove(key);
            assert!(serde_json::from_value::<ChargeState>(missing).is_err());
        }
        let mut extra = value;
        extra["serial"] = true.into();
        assert!(serde_json::from_value::<ChargeState>(extra).is_err());
        assert!(!s.valid(true, None));
        assert!(!ChargeState {
            phase: ChargePhase::Observed,
            ..s
        }
        .valid(false, Some(80)));
        assert!(!ChargeState {
            override_owned: Signal::On,
            ..s
        }
        .valid(false, Some(100)));
    }
}

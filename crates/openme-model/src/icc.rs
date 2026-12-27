//! Public display projection. Native names and paths never enter these types.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IccId(pub u64);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IccKind {
    Factory,
    Builtin,
    System,
    Imported,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IccLabel {
    Original,
    AdobeRgb,
    DciP3,
    Srgb,
    System(u8),
    Imported(u8),
}
impl IccLabel {
    pub fn text(self) -> String {
        match self {
            Self::Original => "原默认".into(),
            Self::AdobeRgb => "Adobe RGB".into(),
            Self::DciP3 => "DCI-P3".into(),
            Self::Srgb => "sRGB".into(),
            Self::System(n) => format!("本屏关联 {n}"),
            Self::Imported(n) => format!("已导入 {n}"),
        }
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum IccStage {
    #[default]
    Off,
    Available,
    Applied,
    Unavailable,
    Unconfirmed,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum IccReason {
    #[default]
    None,
    Unsupported,
    Panel,
    Hdr,
    AmbiguousColor,
    Scope,
    Conflict,
    Storage,
    Install,
    Readback,
    Invalid,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum IccScope {
    #[default]
    Unknown,
    User,
    System,
    Simulated,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorMode {
    #[default]
    Unknown,
    Sdr,
    Wcg,
    Hdr,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcmStatus {
    pub supported: bool,
    pub enabled: bool,
    pub mode: ColorMode,
    pub limited: bool,
    pub setter: bool,
}
impl AcmStatus {
    pub fn writable(self) -> bool {
        self.supported
            && self.setter
            && !self.limited
            && matches!(self.mode, ColorMode::Sdr | ColorMode::Wcg)
    }
    pub fn pending(self) -> bool {
        matches!(self.mode, ColorMode::Sdr | ColorMode::Wcg)
            && self.enabled != (self.mode == ColorMode::Wcg)
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IccStatus {
    pub stage: IccStage,
    pub reason: IccReason,
    pub active_id: Option<IccId>,
    pub default_id: Option<IccId>,
    pub scope: IccScope,
    pub acm: AcmStatus,
    pub panel_epoch: u64,
    pub filter_forced_off: bool,
}
impl IccStatus {
    pub fn ready(self) -> bool {
        matches!(self.stage, IccStage::Available | IccStage::Applied)
    }
    pub fn valid(self) -> bool {
        if self.ready() {
            self.panel_epoch != 0
                && matches!(self.acm.mode, ColorMode::Sdr | ColorMode::Wcg)
                && self.scope != IccScope::Unknown
                && self.reason == IccReason::None
                && (self.stage != IccStage::Applied || self.active_id.is_some())
                && (self.stage != IccStage::Available || self.active_id == self.default_id)
                && (self.scope != IccScope::Simulated || self.default_id.is_some())
                && [self.active_id, self.default_id]
                    .iter()
                    .all(|v| v.is_none_or(|id| id.0 != 0))
        } else if self.stage == IccStage::Off {
            self == Self::default()
        } else {
            self.reason != IccReason::None
                && self.acm
                    == AcmStatus {
                        mode: if self.reason == IccReason::Hdr {
                            ColorMode::Hdr
                        } else {
                            ColorMode::Unknown
                        },
                        ..Default::default()
                    }
                && self.scope == IccScope::Unknown
                && self.panel_epoch == 0
                && self.active_id.is_none()
                && self.default_id.is_none()
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IccEntry {
    pub id: IccId,
    pub kind: IccKind,
    pub label: IccLabel,
    pub sha256: Option<[u8; 32]>,
    pub installed: bool,
    pub associated: bool,
    pub active: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IccCatalog {
    pub revision: u64,
    pub panel_key: [u8; 32],
    pub entries: Vec<IccEntry>,
    pub active_id: Option<IccId>,
    pub default_id: Option<IccId>,
    pub scope: IccScope,
}
impl IccCatalog {
    pub fn has(&self, id: IccId) -> bool {
        self.entries.iter().any(|e| e.id == id)
    }
    pub fn valid(&self, s: IccStatus) -> bool {
        self.revision != 0
            && self.panel_key != [0; 32]
            && s.ready()
            && s.valid()
            && self.scope == s.scope
            && self.active_id == s.active_id
            && self.default_id == s.default_id
            && self.entries.len() <= 32
            && [self.active_id, self.default_id].into_iter().all(|id| {
                id.is_none_or(|id| self.entries.iter().any(|e| e.id == id && e.associated))
            })
            && self.entries.iter().enumerate().all(|(i, e)| {
                e.id.0 != 0
                    && (!e.associated || e.installed)
                    && (self.active_id.is_some() || !e.associated)
                    && e.active == (Some(e.id) == self.active_id)
                    && !self.entries[..i]
                        .iter()
                        .any(|other| other.id == e.id || other.label == e.label)
            })
    }
}

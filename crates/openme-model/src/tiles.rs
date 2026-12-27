//! Stable layout keys. Structural validation here, authorization against the active registry at admission.
use crate::plugins::{Digest, PluginId, PluginPrefs};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum TileId {
    Cpu,
    Gpu,
    Vram,
    Fan,
    Performance,
    Battery,
    Display,
    Plugin { provider: PluginId, local_id: u64 },
}
use TileId::*;
pub const MAX_TILES: usize = 32;
pub const BUILTINS: &[TileId] = &[Cpu, Gpu, Vram, Fan, Performance, Battery, Display];

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Vec<TileId>")]
pub struct TileOrder(Vec<TileId>);
impl TryFrom<Vec<TileId>> for TileOrder {
    type Error = &'static str;
    fn try_from(ids: Vec<TileId>) -> Result<Self, Self::Error> {
        if ids.len() > MAX_TILES
            || ids.iter().enumerate().any(|(i, id)| {
                let registered = match *id {
                    Plugin { provider, .. } => {
                        *id == provider.tile() && provider.digest() == Digest::Verified
                    }
                    _ => BUILTINS.contains(id),
                };
                !registered || ids[..i].contains(id)
            })
        {
            return Err("invalid overview layout");
        }
        Ok(Self(ids))
    }
}
impl Default for TileOrder {
    fn default() -> Self {
        Self(BUILTINS.to_vec())
    }
}
impl std::ops::Deref for TileOrder {
    type Target = [TileId];
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl TileOrder {
    pub fn missing(&self, prefs: PluginPrefs) -> impl Iterator<Item = TileId> + '_ {
        BUILTINS
            .iter()
            .copied()
            .chain(PluginId::ALL.map(PluginId::tile))
            .filter(move |id| self.len() < MAX_TILES && prefs.allows(*id) && !self.contains(id))
    }
    pub fn add(&self, id: TileId) -> Option<Self> {
        let mut ids = self.0.clone();
        ids.push(id);
        Self::try_from(ids).ok()
    }
    pub fn remove(&self, id: TileId) -> Option<Self> {
        let mut ids = self.0.clone();
        ids.remove(ids.iter().position(|&t| t == id)?);
        Some(Self(ids))
    }
}

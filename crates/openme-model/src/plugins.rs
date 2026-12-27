//! Fixed isolated packages. No external manifest, path, HTML or executable payload.
use crate::tiles::{TileId, TileOrder};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum PluginId {
    Mint = 0,
    Iris = 1,
    Notes = 2,
    Unverified = 3,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Digest {
    Verified,
    Mismatch,
}
pub const TILE: u8 = 1;
pub const THEME: u8 = 2;
impl PluginId {
    pub const ALL: [Self; 4] = [Self::Mint, Self::Iris, Self::Notes, Self::Unverified];
    pub fn key(self) -> &'static str {
        match self {
            Self::Mint => "mint",
            Self::Iris => "iris",
            Self::Notes => "notes",
            Self::Unverified => "unverified",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Mint => "薄荷清单",
            Self::Iris => "鸢尾书签",
            Self::Notes => "便签",
            Self::Unverified => "校验失败样例",
        }
    }
    pub fn digest(self) -> Digest {
        if self == Self::Unverified {
            Digest::Mismatch
        } else {
            Digest::Verified
        }
    }
    pub fn capabilities(self) -> u8 {
        if self == Self::Notes {
            TILE
        } else {
            TILE | THEME
        }
    }
    pub fn tile(self) -> TileId {
        TileId::Plugin {
            provider: self,
            local_id: 1,
        }
    }
    pub fn text(self) -> &'static str {
        match self {
            Self::Mint => "今日计划 · 3 项",
            Self::Iris => "已收藏 · 8 项",
            Self::Notes => "记得休息",
            Self::Unverified => "不可用",
        }
    }
    // Only native color pairs. High contrast always keeps the system palette.
    pub fn colors(self, dark: bool) -> Option<(u32, u32)> {
        match (self, dark) {
            (Self::Mint, false) => Some((0x006753, 0xd6f3e9)),
            (Self::Mint, true) => Some((0x72dfc6, 0x203f3e)),
            (Self::Iris, false) => Some((0x663eb0, 0xeee6fa)),
            (Self::Iris, true) => Some((0xcbb1ff, 0x413553)),
            _ => None,
        }
    }
}
#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Access {
    pub enabled: bool,
    pub granted: bool,
}
#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PluginPrefs {
    // The serialized order is fixed by PluginId::ALL, never the visible sort order.
    access: [Access; 4],
    pub theme: Option<PluginId>,
}
impl PluginPrefs {
    pub fn empty(&self) -> bool {
        *self == Self::default()
    }
    pub fn access(self, id: PluginId) -> Access {
        self.access[id as usize]
    }
    pub fn permits(self, id: PluginId, cap: u8) -> bool {
        let a = self.access(id);
        id.digest() == Digest::Verified && a.granted && a.enabled && id.capabilities() & cap == cap
    }
    pub fn allows(self, t: TileId) -> bool {
        match t {
            TileId::Plugin { provider, .. } => t == provider.tile() && self.permits(provider, TILE),
            _ => true,
        }
    }
    pub fn valid(self, order: &TileOrder) -> bool {
        PluginId::ALL
            .into_iter()
            .all(|id| id.digest() == Digest::Verified || self.access(id) == Access::default())
            && self.theme.is_none_or(|id| self.permits(id, THEME))
            && order.iter().all(|&t| self.allows(t))
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PluginLease {
    pub id: PluginId,
    pub epoch: u64,
    pub session: u64,
    pub page: u64,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub enum PluginEdit {
    Enable(PluginId, bool),
    Grant(PluginId, bool),
    ApplyTheme(PluginLease),
    Builtin,
}
impl PluginEdit {
    pub fn withdraws(self) -> bool {
        matches!(self, Self::Enable(_, false) | Self::Grant(_, false))
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Plugins {
    pub prefs: PluginPrefs,
    epochs: [u64; 4],
}
impl Default for Plugins {
    fn default() -> Self {
        Self {
            prefs: Default::default(),
            epochs: [1; 4],
        }
    }
}
impl Plugins {
    pub fn valid(self, tiles: &TileOrder) -> bool {
        self.prefs.valid(tiles) && !self.epochs.contains(&0)
    }
    pub fn lease(self, id: PluginId, session: u64, page: u64) -> Option<PluginLease> {
        self.prefs.permits(id, TILE).then_some(PluginLease {
            id,
            epoch: self.epochs[id as usize],
            session,
            page,
        })
    }
    pub fn edit(&mut self, edit: PluginEdit, tiles: &mut TileOrder) -> Result<(), &'static str> {
        use PluginEdit::*;
        match edit {
            Enable(id, on) | Grant(id, on) => {
                if id.digest() != Digest::Verified {
                    return Err("unverified package");
                }
                let access = &mut self.prefs.access[id as usize];
                let flag = if matches!(edit, Enable(..)) {
                    &mut access.enabled
                } else {
                    &mut access.granted
                };
                if *flag == on {
                    return Err("unchanged authorization");
                }
                let epoch = &mut self.epochs[id as usize];
                *epoch = epoch.checked_add(1).ok_or("plugin epoch exhausted")?;
                *flag = on;
                if !on {
                    if self.prefs.theme == Some(id) {
                        self.prefs.theme = None
                    }
                    if let Some(next) = tiles.remove(id.tile()) {
                        *tiles = next
                    }
                }
            }
            ApplyTheme(token) => {
                if token.page == 0
                    || token.session == 0
                    || self.lease(token.id, token.session, token.page) != Some(token)
                    || !self.prefs.permits(token.id, THEME)
                {
                    return Err("expired or unauthorized plugin theme");
                }
                self.prefs.theme = Some(token.id)
            }
            Builtin => self.prefs.theme = None,
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PluginSummary {
    pub id: PluginId,
    pub name: String,
    pub digest: Digest,
    pub capabilities: u8,
    pub access: Access,
    pub lease: Option<PluginLease>,
}
impl PluginSummary {
    pub const PER_PART: usize = 2;
    pub fn chunk(part: u32) -> Option<&'static [PluginId]> {
        PluginId::ALL.chunks(Self::PER_PART).nth(part as usize)
    }
    pub fn project(id: PluginId, plugins: Plugins, session: u64, page: u64) -> Self {
        Self {
            id,
            name: id.name().into(),
            digest: id.digest(),
            capabilities: id.capabilities(),
            access: plugins.prefs.access(id),
            lease: plugins.lease(id, session, page),
        }
    }
    pub fn valid(&self, id: PluginId, session: u64, page: u64) -> bool {
        self.id == id
            && self.name == id.name()
            && self.digest == id.digest()
            && self.capabilities == id.capabilities()
            && (self.digest == Digest::Verified || self.access == Access::default())
            && (self.access.granted && self.access.enabled) == self.lease.is_some()
            && self
                .lease
                .is_none_or(|t| t.id == id && t.epoch > 0 && t.session == session && t.page == page)
    }
}

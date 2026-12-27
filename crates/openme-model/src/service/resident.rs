use super::*;
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Group {
    Mode,
    Gpu,
    Charge,
    Panel,
    Cooling,
    Awake,
}
impl Group {
    pub const ALL: [Self; 6] = [
        Self::Mode,
        Self::Gpu,
        Self::Charge,
        Self::Panel,
        Self::Cooling,
        Self::Awake,
    ];
    pub fn title(self) -> &'static str {
        ["性能模式", "显卡模式", "充电上限", "面板", "强冷", "防休眠"][self as usize]
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ResidentPrefs {
    pub order: [Group; 6],
    pub enabled: [bool; 6],
    pub live: bool,
    pub style: usize,
    pub size: usize,
    pub position: usize,
}
impl Default for ResidentPrefs {
    fn default() -> Self {
        Self {
            order: Group::ALL,
            enabled: [true, true, true, true, false, false],
            live: false,
            style: 0,
            size: 1,
            position: 1,
        }
    }
}
impl ResidentPrefs {
    pub fn empty(&self) -> bool {
        *self == Self::default()
    }
    pub fn valid(&self) -> bool {
        self.style < 3
            && self.size < 4
            && self.position < 3
            && Group::ALL.iter().all(|g| self.order.contains(g))
    }
    pub fn move_group(&mut self, g: Group, down: bool) -> Option<()> {
        let i = self.order.iter().position(|v| *v == g)?;
        let j = if down { i + 1 } else { i.checked_sub(1)? };
        if j >= self.order.len() {
            return None;
        }
        self.order.swap(i, j);
        Some(())
    }
}

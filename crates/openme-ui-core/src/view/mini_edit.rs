//! Local only. Neither a drag nor an undo step issues a protocol command.
use super::*;
use openme_model::mini::{MiniCard, MiniLayoutV1, QuickAction};
use std::collections::VecDeque;
pub(super) const CARDS: [MiniCard; 6] = {
    use MiniCard::*;
    [Performance, Gpu, Refresh, Brightness, Keyboard, Battery]
};
const QUICK: [QuickAction; 9] = {
    use QuickAction::*;
    [Touchpad, Win, Fn, Camera, Mic, Osd, Boost, Awake, Screen]
};
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Slot {
    Top(MiniCard),
    Quick(usize),
    Pool(QuickAction),
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MiniAction {
    Begin,
    Library(bool),
    Insert(MiniCard),
    Replace(Slot),
    Row(Slot),
    Move(Slot, i8),
    Tool(Slot, i8),
    Remove(Slot),
    Add,
    Undo,
    Reset,
    Cancel,
    Save,
    Confirm,
    Back,
}
impl Slot {
    pub fn label(self, layout: &MiniLayoutV1) -> &'static str {
        match self {
            Self::Top(k) => match k {
                MiniCard::Performance => "性能模式",
                MiniCard::Gpu => "显卡模式",
                MiniCard::Refresh => "刷新率",
                MiniCard::Brightness => "屏幕亮度",
                MiniCard::Keyboard => "键盘背光",
                MiniCard::Battery => "电池健康",
            },
            Self::Pool(q) => KEYS[q.index()],
            Self::Quick(i) => layout.quick[i].map_or("空槽", |q| KEYS[q.index()]),
        }
    }
}
impl MiniAction {
    pub fn slot(self) -> Option<Slot> {
        match self {
            Self::Tool(k, _)
            | Self::Replace(k)
            | Self::Row(k)
            | Self::Move(k, _)
            | Self::Remove(k) => Some(k),
            _ => None,
        }
    }
    pub fn label(self, d: &MiniDraft) -> String {
        use MiniAction::*;
        if let Tool(k, n) = self {
            return (if n == 0 { Remove(k) } else { Move(k, n) }).label(d);
        }
        if let Some(k) = self.slot() {
            let group = if matches!(k, Slot::Top(_)) {
                "卡片"
            } else {
                "快捷槽"
            };
            let op = match self {
                Row(Slot::Pool(_)) => "从库放入",
                Replace(_) => "替换",
                Move(Slot::Quick(_), n) if n < 0 => "左移",
                Move(Slot::Quick(_), _) => "右移",
                Move(_, n) if n < 0 => "上移",
                Move(..) => "下移",
                Remove(_) => "移除",
                Row(Slot::Quick(_)) => "选择",
                _ => "排序",
            };
            return format!(
                "{op}{group} {}，{}",
                d.index(k).unwrap_or_default() + 1,
                k.label(&d.value)
            );
        }
        match self {
            Begin => "编辑布局",
            Library(false) => "上方磁贴",
            Library(true) => "快捷按钮",
            Insert(id) => return format!("添加{}", Slot::Top(id).label(&d.value)),
            Add => "添加卡片",
            Undo => "撤销布局修改",
            Reset => "恢复默认布局",
            Cancel => "取消编辑",
            Back => "返回布局草稿",
            Save => "保存 Mini 布局",
            Confirm => "确认替换未识别版本的 Mini 布局",
            _ => unreachable!(),
        }
        .into()
    }
}
impl State {
    pub fn discard_mini(&mut self) {
        if self.details.mini_edit.take().is_some() {
            self.page = Page::Settings;
            self.scroll[1] = 0.;
            self.menu = None;
            self.hover = None;
            self.notice = None;
            self.focus = Action::Go(Page::MiniLayout);
        }
    }
}
mod motion;
pub struct MiniDraft {
    motion: motion::Motion,
    pub value: MiniLayoutV1,
    undo: VecDeque<(MiniLayoutV1, Vec<QuickAction>)>,
    pub(super) pool: Vec<QuickAction>,
    pub quick: bool,
    pub selected: Option<Slot>,
    pub origin: (f32, f32),
    pub moved: bool,
    pub drag: Option<Slot>,
    pub confirming: bool,
}
impl MiniDraft {
    pub fn new(s: &MiniProjection) -> Self {
        Self {
            value: s.effective.clone(),
            undo: VecDeque::new(),
            pool: QUICK
                .into_iter()
                .filter(|q| !s.effective.quick.contains(&Some(*q)))
                .collect(),
            quick: false,
            selected: None,
            origin: (0., 0.),
            moved: false,
            drag: None,
            motion: Default::default(),
            confirming: false,
        }
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn index(&self, k: Slot) -> Option<usize> {
        match k {
            Slot::Top(id) => self.value.top.iter().position(|v| *v == id),
            Slot::Pool(q) => self.pool.iter().position(|x| *x == q),
            Slot::Quick(i) => (i < 6).then_some(i),
        }
    }
    fn change(&mut self, next: MiniLayoutV1) {
        if next != self.value && next.valid() {
            if self.undo.len() == 64 {
                self.undo.pop_front();
            }
            self.undo
                .push_back((std::mem::replace(&mut self.value, next), self.pool.clone()));
            self.pool.retain(|q| !self.value.quick.contains(&Some(*q)));
            for q in QUICK {
                if !self.value.quick.contains(&Some(q)) && !self.pool.contains(&q) {
                    self.pool.push(q);
                }
            }
            self.confirming = false;
        }
    }
    pub fn select(&mut self, k: Slot) {
        self.quick = matches!(k, Slot::Quick(_));
        self.selected = Some(k);
        self.confirming = false;
    }
    pub fn exchange(&mut self, from: Slot, to: Slot) -> Option<MiniAction> {
        let (q, i) = match (from, to) {
            (Slot::Pool(q), Slot::Quick(i)) | (Slot::Quick(i), Slot::Pool(q)) => (q, i),
            (Slot::Quick(_), Slot::Quick(_)) | (Slot::Top(_), Slot::Top(_)) => {
                let step = self.index(to)? as i8 - self.index(from)? as i8;
                return self.edit(MiniAction::Move(from, step));
            }
            _ => return None,
        };
        let at = self.index(Slot::Pool(q))?;
        let mut value = self.value.clone();
        let old = value.quick.get_mut(i)?.replace(q);
        self.change(value);
        // change appends the displaced item. Put it in the exact vacated cell.
        if old.is_some() {
            let last = self.pool.len() - 1;
            self.pool[at..=last].rotate_right(1);
        }
        self.select(Slot::Quick(i));
        Some(MiniAction::Row(Slot::Quick(i)))
    }
    pub fn place(&mut self, k: Slot) -> Option<MiniAction> {
        let target = if let Some(slot @ Slot::Quick(_)) = self.selected {
            slot
        } else {
            Slot::Quick(self.value.quick.iter().position(Option::is_none)?)
        };
        self.exchange(k, target)
    }
    fn missing(&self) -> impl Iterator<Item = MiniCard> + '_ {
        CARDS.into_iter().filter(|id| !self.value.top.contains(id))
    }
    fn options(&self, i: usize) -> impl Iterator<Item = QuickAction> + '_ {
        QUICK.into_iter().filter(move |q| {
            self.value.quick[i] == Some(*q) || !self.value.quick.contains(&Some(*q))
        })
    }
    pub fn menu(&self, a: MiniAction) -> Option<Flyout> {
        let (labels, selected): (Vec<_>, _) = match a {
            MiniAction::Add | MiniAction::Replace(Slot::Top(_)) => (
                self.missing()
                    .map(|id| Slot::Top(id).label(&self.value))
                    .collect(),
                None,
            ),
            MiniAction::Row(Slot::Quick(i)) | MiniAction::Replace(Slot::Quick(i)) if i < 6 => {
                let mut names = vec!["空槽"];
                names.extend(self.options(i).map(|q| KEYS[q.index()]));
                let selected = names
                    .iter()
                    .position(|n| *n == Slot::Quick(i).label(&self.value));
                (names, selected)
            }
            _ => return None,
        };
        if labels.is_empty() {
            return None;
        }
        let mut menu = Flyout::new(Action::Mini(a), &labels, selected.unwrap_or(0));
        menu.selected = selected;
        Some(menu)
    }
    pub fn choose(&mut self, a: MiniAction, row: usize) -> Option<MiniAction> {
        let mut val = self.value.clone();
        let focus = match a {
            MiniAction::Replace(k @ Slot::Top(_)) => {
                let id = self.missing().nth(row)?;
                val.top[self.index(k)?] = id;
                MiniAction::Row(Slot::Top(id))
            }
            MiniAction::Add => {
                let k = self.missing().nth(row)?;
                val.top.push(k);
                MiniAction::Row(Slot::Top(k))
            }
            MiniAction::Row(Slot::Quick(i)) | MiniAction::Replace(Slot::Quick(i)) if i < 6 => {
                val.quick[i] = if row == 0 {
                    None
                } else {
                    Some(self.options(i).nth(row - 1)?)
                };
                MiniAction::Row(Slot::Quick(i))
            }
            _ => return None,
        };
        self.change(val);
        if let MiniAction::Row(k) = focus {
            self.select(k);
        } else {
            self.selected = None;
        }
        Some(focus)
    }
    pub fn edit(&mut self, a: MiniAction) -> Option<MiniAction> {
        use MiniAction::*;
        let mut val = self.value.clone();
        let focus = match a {
            Undo => {
                (self.value, self.pool) = self.undo.pop_back()?;
                self.selected = None;
                self.confirming = false;
                return Some(Reset);
            }
            Reset => {
                val = Default::default();
                Reset
            }
            Insert(id) if !val.top.contains(&id) => {
                val.top.push(id);
                Row(Slot::Top(id))
            }
            Remove(k) => {
                let i = self.index(k)?;
                match k {
                    Slot::Pool(_) => return None,
                    Slot::Top(_) => {
                        val.top.remove(i);
                        val.top
                            .get(i.min(val.top.len().saturating_sub(1)))
                            .map_or(Add, |id| Row(Slot::Top(*id)))
                    }
                    Slot::Quick(_) => {
                        val.quick[i] = None;
                        Row(k)
                    }
                }
            }
            Move(k, n) => {
                let i = self.index(k)?;
                let end = match k {
                    Slot::Pool(_) => return None,
                    Slot::Top(_) => val.top.len() - 1,
                    Slot::Quick(_) => 5,
                };
                let j = i.saturating_add_signed(n as isize).min(end);
                match k {
                    Slot::Pool(_) => return None,
                    Slot::Top(_) => {
                        let id = val.top.remove(i);
                        val.top.insert(j, id);
                        Row(k)
                    }
                    Slot::Quick(_) => {
                        val.quick.swap(i, j);
                        Row(Slot::Quick(j))
                    }
                }
            }
            _ => return None,
        };
        self.change(val);
        if let MiniAction::Row(k) = focus {
            self.select(k);
        } else {
            self.selected = None;
        }
        Some(focus)
    }
    pub fn request(
        &mut self,
        source: &MiniProjection,
        confirm: bool,
    ) -> Option<(MiniLayoutV1, Option<u64>)> {
        let version = source.replacement_version();
        if version.is_some() && !(confirm && self.confirming) {
            self.confirming = true;
            return None;
        }
        self.confirming = false;
        self.value.valid().then(|| (self.value.clone(), version))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use MiniAction::*;
    #[test]
    fn discard_drops_drag_menu_confirmation_and_history_without_changing_snapshot() {
        let mut s = State::default();
        s.page = Page::MiniLayout;
        let mut d = MiniDraft::new(&s.mini);
        d.edit(Remove(Slot::Top(MiniCard::Performance)));
        d.drag = Some(Slot::Quick(1));
        d.confirming = true;
        s.menu = d.menu(Add);
        s.details.mini_edit = Some(d);
        s.discard_mini();
        assert!(s.menu.is_none() && s.details.mini_edit.is_none());
        assert_eq!(s.page, Page::Settings);
        assert_eq!(s.mini, MiniProjection::default());
    }
    #[test]
    fn reorder_add_remove_reset_and_undo_stay_local() {
        let s = MiniProjection::default();
        let mut d = MiniDraft::new(&s);
        assert!(d.menu(Add).is_none());
        let first = Slot::Top(MiniCard::Performance);
        d.edit(Move(first, 6));
        assert_eq!(d.index(first), Some(5));
        d.edit(Move(first, -6));
        assert_eq!(d.index(first), Some(0));
        for card in CARDS {
            d.edit(Remove(Slot::Top(card)));
        }
        assert!(d.value.top.is_empty());
        for k in CARDS {
            assert_eq!(d.choose(Add, 0), Some(Row(Slot::Top(k))));
            assert!(d.value.valid());
        }
        assert_eq!(d.value, s.effective);
        let q = Slot::Quick(0);
        d.edit(Remove(q));
        assert!(d.value.quick[0].is_none());
        assert_eq!(d.menu(Row(q)).unwrap().rows.len(), 5);
        d.choose(Row(q), 1);
        assert_eq!(d.value.quick[0], Some(QuickAction::Touchpad));
        d.edit(Move(q, 6));
        let saved = d.value.clone();
        assert_eq!(saved.quick[5], Some(QuickAction::Touchpad));
        d.edit(Reset);
        assert_eq!(d.value, s.effective);
        d.edit(Undo);
        assert_eq!(d.value, saved);
        assert!(d.value.valid());
        assert_eq!(s, MiniProjection::default());
    }
    #[test]
    fn unknown_layout_requires_two_actions_and_an_edit_cancels_confirmation() {
        let mut s = MiniProjection::default();
        s.source = MiniSource::Fallback {
            reason: openme_model::mini::LayoutIssue::UnsupportedVersion,
            source_version: Some(42),
        };
        let mut d = MiniDraft::new(&s);
        assert!(d.request(&s, true).is_none());
        d.edit(Remove(Slot::Quick(3)));
        assert!(!d.confirming);
        assert!(d.request(&s, false).is_none());
        let (value, replace) = d.request(&s, true).unwrap();
        assert_eq!(replace, Some(42));
        assert!(!d.confirming);
        assert_eq!(d.value, value);
        assert!(value.quick[3].is_none());
        assert!(d.request(&s, true).is_none());
    }
    #[test]
    fn preview_is_static_and_quick_actions_pack_left() {
        let mut s = State::default();
        s.page = Page::MiniLayout;
        s.compact = Some(false);
        s.details.mini_edit = Some(MiniDraft::new(&s.mini));
        let original = Layout::new(false, 386., 695., &s);
        s.mini.effective.quick[0] = None;
        let next = Layout::new(false, 386., 695., &s);
        assert_eq!(
            original.area(Action::Toggle(6)).x,
            next.area(Action::Toggle(3)).x
        );
        assert_eq!(next.area(Action::Toggle(6)).w, 0.);
        let h = s.content_height();
        s.mini.effective.quick = [None; 6];
        assert_eq!(h - s.content_height(), 56.);
        assert!(!Layout::new(false, 386., 695., &s)
            .actions
            .iter()
            .any(|(a, _)| matches!(a, Action::Toggle(_))));
        for dpi in [96, 120, 144, 192] {
            for (dark, contrast) in [(false, false), (true, false), (true, true)] {
                s.dark = dark;
                s.contrast = contrast;
                let l = Layout::at_dpi(true, 920., 600., &s, dpi);
                assert_eq!(l.demand.0, 0);
                assert!(l.live.is_empty());
                let mut seen = vec![];
                for (a, r) in &l.actions {
                    if !matches!(a, Action::Mini(_)) {
                        continue;
                    }
                    assert!(!seen.contains(a));
                    seen.push(*a);
                    assert!(r.w > 0. && r.x >= l.body_x && r.x + r.w <= l.width);
                    if r.y + r.h / 2. < l.height {
                        assert_eq!(l.hit(r.x + r.w / 2., r.y + r.h / 2.), Some(*a));
                    }
                }
                assert!(seen.contains(&Action::Mini(Save)));
                assert!(seen.contains(&Action::Mini(Row(Slot::Quick(5)))));
            }
        }
    }
    #[test]
    fn wheel_is_suppressed_for_every_open_flyout() {
        let mut s = State::default();
        for a in [
            Action::Rgb(0),
            Action::ChangeLimit,
            Action::PowerPlans,
            Action::LightingExample,
            Action::Mini(Add),
        ] {
            assert!(!s.blocks_wheel());
            s.menu = Some(Flyout::new(a, &["first", "second"], 1));
            assert!(s.blocks_wheel());
            assert_eq!(s.menu.take().unwrap().cursor, Some(1));
        }
    }

    #[test]
    fn swap_pool_slot_both_directions_and_restore_exact_pool_on_undo() {
        let source = MiniProjection::default();
        let mut d = MiniDraft::new(&source);
        let pool = d.pool.clone();
        for (a, b) in [
            (Slot::Quick(2), Slot::Pool(pool[1])),
            (Slot::Pool(pool[1]), Slot::Quick(2)),
        ] {
            d.exchange(a, b).unwrap();
            assert_eq!(d.value.quick[2], Some(pool[1]));
            assert_eq!(d.pool[1], source.effective.quick[2].unwrap());
            assert_eq!(d.pool[0], pool[0]);
            d.edit(Undo).unwrap();
            assert_eq!(d.value, source.effective);
            assert_eq!(d.pool, pool);
        }
        d.edit(Remove(Slot::Quick(1)));
        d.place(Slot::Pool(pool[0])).unwrap();
        assert_eq!(d.value.quick[1], Some(pool[0]));
        d.exchange(Slot::Quick(1), Slot::Quick(5)).unwrap();
        assert_eq!(d.value.quick[5], Some(pool[0]));
        assert!(d.value.valid());
        assert!(d.exchange(Slot::Quick(1), Slot::Top(CARDS[0])).is_none());
    }
}

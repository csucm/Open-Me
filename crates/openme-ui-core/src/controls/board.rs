use super::{Box2, Layout, Spring};
use crate::view::{tile_spec, TileGrid};
use openme_model::tiles::{TileId, TileOrder};
use std::collections::BTreeMap;

pub enum TileStep {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
}

fn wide(id: TileId) -> bool {
    tile_spec(id).span == 2
}

impl TileGrid {
    fn occupant(&self, cell: usize) -> Option<TileId> {
        self.cells.iter().find_map(|(&id, &start)| {
            (start..start + tile_spec(id).span as usize)
                .contains(&cell)
                .then_some(id)
        })
    }
    fn last(&self) -> usize {
        self.cells
            .iter()
            .map(|(&id, &cell)| cell + tile_spec(id).span as usize - 1)
            .max()
            .unwrap_or(0)
    }
    // The pointer follows the drawn card, hit decisions stay in the frozen grid.
    fn target(&self, id: TileId, held: Box2, last: usize) -> usize {
        let x = held.x + held.w / 2.;
        let y = held.y + held.h / 2.;
        let Some((&key, _)) = self.slots.iter().find(|(_, r)| y >= r.y && y < r.y + r.h) else {
            return last;
        };
        let row = self.cells[&key] / 4;
        let col =
            ((x - self.x + 6.) / self.pitch - if wide(id) { 0.5 } else { 0. }).clamp(0., 3.99);
        let mut cell = row * 4 + (col as usize).min(if wide(id) { 2 } else { 3 });
        if self.add.is_some_and(|r| r.contains(x, y)) {
            return last;
        }
        if cell / 4 == last / 4 && cell != last {
            let edge = if cell > last { cell % 4 } else { cell % 4 + 1 };
            if (col - edge as f32).abs() < 0.08 {
                return last;
            }
        }
        if row != last / 4 {
            let slot = self.slots[&key];
            if y - slot.y < 6. || slot.y + slot.h - y < 6. {
                return last;
            }
        }
        if !wide(id) && row == self.cells[&id] / 4 {
            if let Some(p) = self.occupant(cell).filter(|p| wide(*p)) {
                cell = self.cells[&p];
            }
        }
        cell
    }
    fn key_targets(&self, id: TileId, step: TileStep) -> Vec<usize> {
        use TileStep::*;
        let src = self.cells[&id];
        let end = self.last();
        let mut choices: Vec<_> = match step {
            Left => (0..src).rev().collect(),
            Right => (src + 1..=end).collect(),
            Home => (0..src).collect(),
            End => (src + 1..=end).rev().collect(),
            Up | Down => {
                let mut rows = (0..=end)
                    .filter(|c| match step {
                        Up => c / 4 < src / 4,
                        _ => c / 4 > src / 4,
                    })
                    .collect::<Vec<_>>();
                rows.sort_by_key(|c| ((c / 4).abs_diff(src / 4), (c % 4).abs_diff(src % 4)));
                rows
            }
        };
        choices.retain(|&c| {
            if wide(id) {
                c % 4 != 3
            } else {
                self.occupant(c).is_some()
            }
        });
        choices
    }

    fn solve(&self, l: &Layout, order: &TileOrder, id: TileId, target: usize) -> TileOrder {
        let src = self.cells[&id];
        if target == src {
            return order.clone();
        }
        let at = self.occupant(target);
        let Some(p) = order.iter().copied().find(|&t| wide(t)) else {
            return self.slide(l, order, id, at.or_else(|| order.last().copied()));
        };
        let start = self.cells[&p];
        if id != p {
            if let Some(other) = at.filter(|&t| t != p) {
                return self.slide(l, order, id, Some(other));
            }
            if at == Some(p) && src / 4 == start / 4 {
                // Same row: cross the entire block, never swap the bystander
                // on its far side just because the pointer crossed its centre.
                let mut ids = order.to_vec();
                let to = ids.iter().position(|&t| t == p).unwrap();
                ids.retain(|&t| t != id);
                ids.insert(to, id);
                let trial = TileOrder::try_from(ids).unwrap();
                let grid = l.tile_grid(&trial, self.scroll, true);
                let expected = if src < start { start + 1 } else { start };
                if grid.cells[&id] == expected
                    && grid.cells[&p].abs_diff(start) == 1
                    && grid.cells[&p] / 4 == start / 4
                {
                    return trial;
                }
                // A hole before a wrapped wide card can make that order impossible.
            }
            if at.is_none() {
                if target > self.last() {
                    return self.slide(l, order, id, order.iter().rev().copied().find(|&t| t != p));
                }
                // The fourth cell before a wrapped block can be filled only by
                // moving a later card ahead of it.
                if target + 1 == start && src > start {
                    let mut ids = order.to_vec();
                    ids.retain(|&t| t != id);
                    ids.insert(ids.iter().position(|&t| t == p).unwrap(), id);
                    let trial = TileOrder::try_from(ids).unwrap();
                    if l.tile_grid(&trial, self.scroll, true).cells[&id] == target {
                        return trial;
                    }
                }
                return order.clone();
            }
        }
        self.place_block(l, order, id, p, target)
            .unwrap_or_else(|| order.clone())
    }
    fn slide(&self, l: &Layout, order: &TileOrder, id: TileId, other: Option<TileId>) -> TileOrder {
        let Some(to) = other else {
            return order.clone();
        };
        let singles = order
            .iter()
            .copied()
            .filter(|&key| !wide(key))
            .collect::<Vec<_>>();
        let mut next = singles;
        let dest = next.iter().position(|&t| t == to).unwrap();
        next.retain(|&t| t != id);
        next.insert(dest, id);
        let mut iter = next.into_iter();
        let ids = order
            .iter()
            .map(|&t| if wide(t) { t } else { iter.next().unwrap() })
            .collect::<Vec<_>>();
        let trial = TileOrder::try_from(ids).unwrap();
        if l.tile_grid(&trial, self.scroll, true).cells[&id] == self.cells[&to] {
            trial
        } else {
            order.clone()
        }
    }

    // One wide built-in. Its rank determines the complete set of physical
    // positions. Enumerate ranks, not permutations. Re-read actual Taffy cells.
    fn place_block(
        &self,
        l: &Layout,
        order: &TileOrder,
        id: TileId,
        p: TileId,
        target: usize,
    ) -> Option<TileOrder> {
        let src = self.cells[&id];
        let start = self.cells[&p];
        let mut best = None;
        for rank in 0..order.len() {
            let mut keys = order
                .iter()
                .copied()
                .filter(|&t| t != p)
                .collect::<Vec<_>>();
            keys.insert(rank, p);
            let skeleton = TileOrder::try_from(keys).ok()?;
            let grid = l.tile_grid(&skeleton, self.scroll, true);
            let pos = grid.cells[&p];
            let cells = skeleton.iter().map(|t| grid.cells[t]).collect::<Vec<_>>();
            let mut locked = BTreeMap::from([(pos, p)]);
            let mut missed = 0;
            if id != p {
                let free = |c: &usize| *c != pos && cells.contains(c);
                let Some(land) = [target, if target == start { start + 1 } else { start }]
                    .into_iter()
                    .find(free)
                else {
                    continue;
                };
                locked.insert(land, id);
                missed = usize::from(land != target);
            }
            let mut rest = Vec::new();
            for &key in order.iter() {
                if key == p || key == id {
                    continue;
                }
                let old = self.cells[&key];
                if cells.contains(&old) && !locked.contains_key(&old) {
                    locked.insert(old, key);
                } else {
                    rest.push(key);
                }
            }
            let moved = rest.len();
            let mut fill = rest.into_iter();
            let ids = cells
                .iter()
                .map(|c| locked.get(c).copied().or_else(|| fill.next()))
                .collect::<Option<Vec<_>>>()?;
            let trial = TileOrder::try_from(ids).ok()?;
            let checked = l.tile_grid(&trial, self.scroll, true);
            if trial
                .iter()
                .zip(&cells)
                .any(|(key, c)| checked.cells[key] != *c)
            {
                continue;
            }
            let goal = if id == p { target } else { src };
            let row = (pos / 4).abs_diff(goal / 4);
            let offset = if id == p {
                pos.abs_diff(goal)
            } else {
                pos.abs_diff(goal).min((pos + 1).abs_diff(goal))
            };
            let hole = usize::from(checked.last() + 1 > order.len() + 1);
            let distance = order
                .iter()
                .filter(|&&t| t != id && t != p)
                .map(|t| self.cells[t].abs_diff(checked.cells[t]))
                .sum::<usize>();
            let score = (
                row,
                offset,
                missed,
                hole,
                moved,
                distance,
                pos.abs_diff(goal),
                rank,
            );
            if best.as_ref().is_none_or(|(s, _)| score < *s) {
                best = Some((score, trial));
            }
        }
        best.map(|(_, order)| order)
    }
}

#[derive(Default)]
pub struct TileBoard {
    pub drag: Option<TileId>,
    before: TileOrder,
    frozen: TileGrid,
    // A gesture always solves against the original order and frozen cell map.
    previews: BTreeMap<usize, TileOrder>,
    press: (f32, f32),
    pointer: (f32, f32),
    offset: (f32, f32),
    floating: Box2,
    armed: bool,
    last_cell: usize,
    pending: bool,
    springs: BTreeMap<TileId, Spring>,
    history: Vec<TileOrder>,
    last: i64,
}
impl TileBoard {
    pub fn pointer_pending(&self) -> bool {
        self.drag.is_some() && self.pending
    }
    pub fn moving(&self) -> bool {
        self.pending || !self.springs.is_empty()
    }
    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }
    fn remember(&mut self, old: TileOrder) {
        if self.history.len() >= 64 {
            self.history.remove(0);
        }
        self.history.push(old);
    }
    pub fn change(&mut self, current: &mut TileOrder, next: TileOrder) {
        if self.drag.is_some() || *current == next {
            return;
        }
        self.remember(std::mem::replace(current, next));
        self.springs.clear();
        self.pending = false;
    }
    pub fn undo(&mut self, current: &mut TileOrder) {
        if self.drag.is_none() {
            if let Some(old) = self.history.pop() {
                *current = old;
                self.springs.clear();
                self.pending = false;
            }
        }
    }
    pub fn begin(&mut self, id: TileId, x: f32, y: f32, l: &Layout, order: &TileOrder) {
        let Some(&r) = l.drawn.get(&id) else {
            return;
        };
        if !order.contains(&id) || self.drag.is_some() {
            return;
        }
        self.previews.clear();
        self.frozen = l.tile_grid(order, l.scroll, true);
        self.last_cell = self.frozen.cells[&id];
        self.floating = r;
        self.press = (x, y);
        self.pointer = (x, y);
        self.offset = (x - r.x, y - r.y);
        self.drag = Some(id);
        self.before = order.clone();
        self.armed = false;
        self.pending = true;
    }
    pub fn position(&self, id: TileId, dest: Box2) -> Box2 {
        if self.drag == Some(id) {
            self.floating
        } else {
            self.springs.get(&id).map_or(dest, |s| s.rect())
        }
    }
    fn animate(&mut self, l: &Layout, enabled: bool) {
        if !enabled {
            self.springs.clear();
            return;
        }
        if self.springs.is_empty() {
            self.last = crate::now();
        }
        for (&id, &r) in &l.drawn {
            self.springs.entry(id).or_insert_with(|| Spring::new(r));
        }
    }
    pub fn reorder(
        &mut self,
        l: &Layout,
        order: &mut TileOrder,
        id: TileId,
        step: TileStep,
        enabled: bool,
    ) {
        if !order.contains(&id) || self.drag.is_some() {
            return;
        }
        let grid = l.tile_grid(order, l.scroll, true);
        for target in grid.key_targets(id, step) {
            let next = grid.solve(l, order, id, target);
            if next != *order {
                self.animate(l, enabled);
                self.remember(std::mem::replace(order, next));
                self.pending = true;
                break;
            }
        }
    }
    pub fn sample(&mut self, x: f32, y: f32) {
        if self.pointer == (x, y) {
            return;
        }
        self.pointer = (x, y);
        if !self.armed && (x - self.press.0).hypot(y - self.press.1) < 5. {
            return;
        }
        self.armed = true;
        self.floating.x = x - self.offset.0;
        self.floating.y = y - self.offset.1;
        self.pending = true;
    }
    fn inside(&self, l: &Layout) -> bool {
        let (x, y) = self.pointer;
        let bottom = self
            .frozen
            .slots
            .values()
            .map(|r| r.y + r.h)
            .fold(0., f32::max);
        x >= self.frozen.x - 6.
            && x < self.frozen.x + self.frozen.pitch * 4. - 6.
            && y >= (132. - self.frozen.scroll - 6.).max(32.)
            && y < (bottom + 6.).min(l.height)
            && !self.frozen.add.is_some_and(|r| r.contains(x, y))
    }
    fn preview(&mut self, l: &Layout, order: &mut TileOrder, enabled: bool) {
        self.pending = false;
        let Some(id) = self.drag else {
            return;
        };
        if !self.armed {
            return;
        }
        let target = if self.inside(l) {
            self.frozen.target(id, self.floating, self.last_cell)
        } else {
            self.frozen.cells[&id]
        };
        if target == self.last_cell {
            return;
        }
        self.last_cell = target;
        let next = self
            .previews
            .entry(target)
            .or_insert_with(|| self.frozen.solve(l, &self.before, id, target))
            .clone();
        if next != *order {
            self.animate(l, enabled);
            *order = next;
        }
    }
    pub fn tick(&mut self, l: &Layout, order: &mut TileOrder, now: i64, hz: i64, enabled: bool) {
        let dirty = self.pending;
        if dirty {
            self.preview(l, order, enabled);
        }
        if !enabled {
            self.springs.clear();
            return;
        }
        if self.springs.is_empty() {
            return;
        }
        let recomputed = dirty.then(|| l.tile_grid(order, l.scroll, true));
        let goals = recomputed.as_ref().map_or(&l.slots, |g| &g.slots);
        let dt = ((now - self.last) as f32 / hz as f32).clamp(0., 0.05);
        self.last = now;
        self.springs.retain(|key, s| {
            Some(*key) != self.drag && goals.get(key).is_some_and(|r| s.advance(*r, dt))
        });
    }
    pub fn drop_at(&mut self, l: &Layout, order: &mut TileOrder, enabled: bool) {
        let Some(id) = self.drag else {
            return;
        };
        if !self.inside(l) {
            self.cancel_drag(order);
            return;
        }
        if self.pending {
            self.preview(l, order, enabled);
        }
        self.drag = None;
        self.previews.clear();
        if *order != self.before {
            self.remember(self.before.clone());
        }
        self.animate(l, enabled);
        if enabled {
            self.springs.insert(id, Spring::new(self.floating));
        }
        self.pending = true;
    }
    pub fn cancel_drag(&mut self, order: &mut TileOrder) {
        self.previews.clear();
        if self.drag.take().is_some() {
            order.clone_from(&self.before);
        }
        self.springs.clear();
        self.pending = true;
    }
}

#[test]
fn repeated_drag_solves_match_original_without_grid_rebuilds() {
    use crate::view::{layout_counts, State};
    let mut s = State::default();
    s.draft = Some(s.tiles.clone());
    let l = Layout::new(true, 1180., 850., &s);
    for id in [TileId::Cpu, TileId::Performance] {
        let mut order = s.tiles.clone();
        let mut board = TileBoard::default();
        let r = l.drawn[&id];
        board.begin(id, r.x + 5., r.y + 5., &l, &order);
        let targets: Vec<_> = l.drawn.values().map(|r| (r.x + 5., r.y + 5.)).collect();
        for &(x, y) in &targets {
            board.sample(x, y);
            board.tick(&l, &mut order, 1, 1000, false);
            assert_eq!(order, board.frozen.solve(&l, &s.tiles, id, board.last_cell));
        }
        let before = layout_counts();
        for &(x, y) in targets.iter().cycle().take(100) {
            board.sample(x, y);
            board.tick(&l, &mut order, 2, 1000, false);
            let _ = l.tile_grid(&order, l.scroll, true);
        }
        assert!(layout_counts().1 - before.1 <= targets.len() as u64);
        board.cancel_drag(&mut order);
        assert_eq!(order, s.tiles);
        assert!(board.previews.is_empty());
    }
}

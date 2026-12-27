//! Keep hit targets fixed during drag. Interpolate only the rendered artwork.
use super::*;
use crate::controls::Spring;
use Slot::*;

#[derive(Default)]
pub(super) struct Motion {
    grab: (f32, f32),
    pointer: (f32, f32),
    target: Option<Slot>,
    frames: Vec<(Slot, Spring)>,
    pending: bool,
    last: i64,
}
fn slots(l: &Layout) -> impl Iterator<Item = (Slot, Box2)> + '_ {
    l.actions.iter().filter_map(|&(a, r)| match a {
        Action::Mini(MiniAction::Row(k)) => Some((k, r)),
        _ => None,
    })
}
impl MiniDraft {
    pub fn begin_drag(&mut self, k: Slot, x: f32, y: f32, l: &Layout) {
        let r = l.area(Action::Mini(MiniAction::Row(k)));
        self.origin = (x, y);
        self.drag = Some(k);
        self.moved = false;
        self.motion = Motion {
            grab: (x - r.x, y - r.y),
            pointer: (x, y),
            ..Default::default()
        };
    }
    pub fn cancel_drag(&mut self) -> bool {
        let change = self.drag.take().is_some() || self.moving();
        self.motion = Motion::default();
        self.moved = false;
        change
    }
    pub fn moving(&self) -> bool {
        self.motion.pending
    }
    pub fn sample_drag(&mut self, x: f32, y: f32, dest: Option<Slot>) {
        let Some(from) = self.drag else { return };
        self.moved |= (x - self.origin.0).abs().max((y - self.origin.1).abs()) >= 4.;
        if !self.moved {
            return;
        }
        self.motion.pointer = (x, y);
        self.motion.target = dest.filter(|&k| {
            k != from
                && matches!(
                    (from, k),
                    (Top(_), Top(_))
                        | (Quick(_), Quick(_))
                        | (Pool(_), Quick(_))
                        | (Quick(_), Pool(_))
                )
        });
        self.motion.pending = true;
    }
    pub(in crate::view) fn painted_slot(&self, k: Slot) -> Option<(Box2, bool)> {
        self.motion
            .frames
            .iter()
            .find(|f| f.0 == k)
            .map(|(_, s)| (s.rect(), self.drag == Some(k)))
    }
    fn goal(&self, l: &Layout, k: Slot, r: Box2) -> Box2 {
        let Some(from) = self.drag else { return r };
        if from == k {
            return b(
                self.motion.pointer.0 - self.motion.grab.0,
                self.motion.pointer.1 - self.motion.grab.1,
                r.w,
                r.h,
            );
        }
        let Some(to) = self.motion.target else {
            return r;
        };
        let source = l.area(Action::Mini(MiniAction::Row(from)));
        if let (Top(_), Top(_), Top(_)) = (from, to, k) {
            let a = self.index(from).unwrap();
            let z = self.index(to).unwrap();
            let i = self.index(k).unwrap();
            // Variable-height cards shift by the height actually vacated, including the gap.
            let step = source.h + 6. * source.w / 376.;
            if a < i && i <= z {
                return r.shift(0., -step);
            }
            if z <= i && i < a {
                return r.shift(0., step);
            }
        } else if k == to {
            return source;
        }
        r
    }
    pub fn tick_drag(&mut self, l: &Layout, now: i64, hz: i64, animate: bool) {
        if !self.motion.pending {
            return;
        }
        let dt = if self.motion.last == 0 {
            1. / 60.
        } else {
            ((now - self.motion.last) as f32 / hz as f32).clamp(0., 0.05)
        };
        self.motion.last = now;
        self.motion.pending = false;
        for (k, r) in slots(l) {
            let held = self.drag == Some(k);
            let target = self.goal(l, k, r);
            let idle = target.x == r.x && target.y == r.y && target.w == r.w && target.h == r.h;
            let index = match self.motion.frames.iter().position(|f| f.0 == k) {
                Some(i) => i,
                None if !idle || held => {
                    self.motion.frames.push((k, Spring::new(r)));
                    self.motion.frames.len() - 1
                }
                None => continue,
            };
            let spring = &mut self.motion.frames[index].1;
            if animate && !held && spring.advance(target, dt) {
                self.motion.pending = true;
            } else if idle && !held {
                self.motion.frames.swap_remove(index);
            } else {
                *spring = Spring::new(target);
            }
        }
        if !self.motion.pending {
            self.motion.last = 0;
            if self.drag.is_none() {
                self.motion.frames.clear()
            }
        }
    }
    pub fn drop_drag(
        &mut self,
        l: &Layout,
        now: i64,
        hz: i64,
        animate: bool,
    ) -> Option<MiniAction> {
        let from = self.drag?;
        let to = self.motion.target;
        self.tick_drag(l, now, hz, animate);
        let old = self.value.quick;
        let action = to.and_then(|k| self.exchange(from, k));
        self.drag = None;
        self.moved = false;
        if !animate || action.is_none() {
            self.motion = Motion::default();
            return action;
        }
        // Preserve the current position by item identity through the final swap.
        let mut frames = Vec::new();
        for (k, r) in slots(l) {
            let item = match k {
                Top(_) => None,
                Quick(i) => old[i],
                Pool(q) => Some(q),
            };
            let key = if let Some(q) = item {
                self.value
                    .quick
                    .iter()
                    .position(|a| *a == Some(q))
                    .map(Quick)
                    .unwrap_or(Pool(q))
            } else if matches!(k, Top(_)) {
                k
            } else {
                continue;
            };
            let position = self.painted_slot(k).map_or(r, |p| p.0);
            frames.push((key, Spring::new(position)));
        }
        self.motion = Motion {
            frames,
            last: now,
            pending: true,
            ..Default::default()
        };
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn editor() -> State {
        let mut s = State::default();
        s.page = Page::MiniLayout;
        s.keyboard = false;
        let mut d = MiniDraft::new(&s.mini);
        d.quick = true;
        d.selected = Some(Quick(0));
        s.details.mini_edit = Some(d);
        s
    }
    fn row(l: &Layout, k: Slot) -> Box2 {
        l.area(Action::Mini(MiniAction::Row(k)))
    }
    fn settle(d: &mut MiniDraft, l: &Layout) {
        for frame in 1..=80 {
            if !d.moving() {
                break;
            }
            d.tick_drag(l, 100 + frame * 16, 1000, true);
        }
        assert!(!d.moving());
    }
    #[test]
    fn held_artwork_tracks_pointer_and_neighbors_settle_without_idle_ticks() {
        for (from, to) in [
            (Top(MiniCard::Performance), Top(MiniCard::Refresh)),
            (Quick(0), Quick(4)),
            (Pool(QuickAction::Touchpad), Quick(1)),
            (Quick(1), Pool(QuickAction::Touchpad)),
        ] {
            let mut s = editor();
            if !matches!(from, Top(_)) {
                s.scroll[1] = 10000.
            }
            let layout = Layout::at_dpi(true, 1180., 850., &s, 144);
            assert!(!layout.cmd.iter().any(
                |c| matches!(c,Cmd::Panel(_,_,0xff000000,Some(rgb)) if *rgb==s.palette().accent)
            ));
            assert!(layout
                .cmd
                .iter()
                .any(|c| matches!(c, Cmd::Translucent(_, _, _, 0.105))));
            let a = row(&layout, from);
            let z = row(&layout, to);
            assert!(a.w > 0. && z.w > 0.);
            let d = s.details.mini_edit.as_mut().unwrap();
            let before = (d.value.clone(), d.pool.clone());
            d.begin_drag(from, a.x + 3., a.y + 4., &layout);
            d.sample_drag(z.x + 3., z.y + 4., Some(to));
            d.tick_drag(&layout, 16, 1000, true);
            let (held, lifted) = d.painted_slot(from).unwrap();
            assert!(lifted && held.x == z.x && held.y == z.y);
            let displaced = d.painted_slot(to).unwrap().0;
            assert!(d.moving() && (displaced.x != z.x || displaced.y != z.y));
            assert!(displaced.x != a.x || displaced.y != a.y);
            assert_eq!(d.value, before.0);
            let frame = Layout::at_dpi(true, 1180., 850., &s, 144);
            assert_eq!(frame.demand.0, 0);
            assert!(frame.live.is_empty());
            assert!(!frame.actions.iter().any(|(a, _)| matches!(
                a,
                Action::Toggle(_) | Action::Light | Action::Slider | Action::Mode(_)
            )));
            assert_eq!(row(&frame, to).x, z.x);
            assert!(
                frame
                    .cmd
                    .iter()
                    .filter(|c| matches!(c, Cmd::Preview(Some(_))))
                    .count()
                    >= 3
            );
            let d = s.details.mini_edit.as_mut().unwrap();
            settle(d, &layout);
            assert!(d.painted_slot(from).unwrap().1);
            assert!(d.drop_drag(&layout, 100, 1000, true).is_some());
            assert_ne!(d.value, before.0);
            let target = Layout::at_dpi(true, 1180., 850., &s, 144);
            let d = s.details.mini_edit.as_mut().unwrap();
            settle(d, &target);
            assert!(d.motion.frames.is_empty() && d.drag.is_none());
            d.edit(MiniAction::Undo).unwrap();
            assert_eq!((d.value.clone(), d.pool.clone()), before);
        }
    }
    #[test]
    fn instant_motion_and_capture_escape_cancellation_never_change_draft() {
        let mut s = editor();
        let l = Layout::new(true, 920., 600., &s);
        let d = s.details.mini_edit.as_mut().unwrap();
        let old = d.value.clone();
        let a = row(&l, Quick(1));
        let z = row(&l, Quick(4));
        for animate in [false, true] {
            d.begin_drag(Quick(1), a.x, a.y, &l);
            d.sample_drag(z.x, z.y, Some(Quick(4)));
            d.tick_drag(&l, 16, 1000, animate);
            assert_eq!(d.moving(), animate);
            if !animate {
                assert_eq!(d.painted_slot(Quick(4)).unwrap().0.x, a.x);
            }
            assert!(d.cancel_drag());
            assert!(!d.moving() && d.drag.is_none() && d.motion.frames.is_empty());
            assert!(!d.can_undo());
            assert_eq!(d.value, old);
        }
    }
}

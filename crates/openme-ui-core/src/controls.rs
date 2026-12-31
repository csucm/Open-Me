use crate::view::{Action, Box2, Layout};

pub use openme_model::SWATCHES;

pub struct Flyout {
    pub owner: Action,
    pub rows: Vec<(String, Option<u32>)>,
    pub selected: Option<usize>,
    pub cursor: Option<usize>,
    pub pressed_row: Option<usize>,
    disabled: Vec<usize>,
    page: usize,
    rate_slots: usize,
    pub(crate) plan_label_width: f32,
}
const ROW_INSET: f32 = 5.;
const PLAN_PAGE: usize = 10;
const RATE_PAGE: usize = 8;
fn selected_page(owner: Action, index: usize) -> usize {
    if matches!(owner, Action::PowerPlans | Action::IccPreset) {
        index / PLAN_PAGE * PLAN_PAGE
    } else {
        0
    }
}
impl Flyout {
    pub(crate) const LABEL_PAD: f32 = 30.;
    // Reserve one stable footer for pointer and screen-reader paging. Its
    // indices never identify a rate or go through the command path.
    pub fn fit_rates(&mut self, height: f32) {
        if self.owner == Action::ChangeRate {
            let slots = (((height - 56.) / 26.).floor() as usize).max(3);
            self.rate_slots = if self.rows.len() <= slots {
                slots.min(RATE_PAGE)
            } else {
                (slots - 1).min(RATE_PAGE)
            };
            self.page = self.selected.unwrap_or(0) / self.rate_slots * self.rate_slots;
        }
    }
    pub fn rate_pages(&self) -> std::ops::Range<usize> {
        let n = self.rows.len();
        let pages = if self.owner == Action::ChangeRate && n > self.rate_slots {
            n.div_ceil(self.rate_slots)
        } else {
            0
        };
        n..n + pages
    }
    pub fn page_info(&self, l: &Layout, i: usize) -> (Box2, usize, bool) {
        let r = self.bounds(l);
        let index = i - self.rows.len();
        let w = (r.w - 10.) / self.rate_pages().len() as f32;
        let h = self.row_height(r);
        (
            Box2::new(r.x + 5. + index as f32 * w, r.y + r.h - 5. - h, w, h),
            index + 1,
            index * self.rate_slots == self.page,
        )
    }
    pub fn turn_rate_page(&mut self, i: usize) -> bool {
        if !self.rate_pages().contains(&i) {
            return false;
        }
        self.page = (i - self.rows.len()) * self.rate_slots;
        self.cursor = Some(self.page);
        true
    }
    pub fn rate_edge(&mut self, last: bool) {
        if self.owner == Action::ChangeRate && !self.rows.is_empty() {
            let i = if last { self.rows.len() - 1 } else { 0 };
            self.cursor = Some(i);
            self.page = i / self.rate_slots * self.rate_slots;
        }
    }
    fn slots(&self) -> usize {
        self.visible() + usize::from(!self.rate_pages().is_empty())
    }
    fn row_height(&self, r: Box2) -> f32 {
        ((r.h - 10.) / self.slots() as f32).max(0.)
    }
    fn visible(&self) -> usize {
        if self.owner == Action::ChangeRate {
            return self.rows.len().min(self.rate_slots);
        }
        if matches!(self.owner, Action::PowerPlans | Action::IccPreset) {
            self.rows.len().min(PLAN_PAGE)
        } else {
            self.rows.len()
        }
    }
    pub fn page_plans(&mut self, forward: bool) {
        if matches!(self.owner, Action::PowerPlans | Action::IccPreset)
            && self.rows.len() > PLAN_PAGE
        {
            self.page = if forward {
                (self.page + PLAN_PAGE).min(selected_page(self.owner, self.rows.len() - 1))
            } else {
                self.page.saturating_sub(PLAN_PAGE)
            };
            self.cursor = Some(self.page)
        }
    }
    pub fn new(owner: Action, labels: &[&str], selected: usize) -> Self {
        Self {
            owner,
            disabled: Vec::new(),
            rate_slots: RATE_PAGE,
            plan_label_width: 0.,
            page: if owner == Action::ChangeRate {
                selected / RATE_PAGE * RATE_PAGE
            } else {
                selected_page(owner, selected)
            },
            rows: labels.iter().map(|s| (s.to_string(), None)).collect(),
            selected: Some(selected),
            cursor: Some(selected),
            pressed_row: None,
        }
    }
    pub fn colors(selected: Option<usize>) -> Self {
        Self {
            owner: Action::Rgb(1),
            disabled: Vec::new(),
            page: 0,
            rate_slots: RATE_PAGE,
            plan_label_width: 0.,
            rows: SWATCHES
                .iter()
                .map(|&(name, c)| (name.to_owned(), Some(c)))
                .collect(),
            selected,
            cursor: Some(selected.unwrap_or(0)),
            pressed_row: None,
        }
    }
    pub fn enabled(&self, i: usize) -> bool {
        i < self.rows.len() && !self.disabled.contains(&i)
    }
    pub fn disable(&mut self, i: usize, reason: &str) {
        if self.enabled(i) {
            self.rows[i].0.push_str(reason);
            self.disabled.push(i);
            if self.cursor == Some(i) {
                self.cursor = None;
            }
        }
    }
    pub fn step(&mut self, delta: i32) {
        let start = if self.owner == Action::ChangeRate {
            self.cursor
                .or(self.selected)
                .filter(|&v| {
                    v >= self.page && v < self.rows.len() && v < self.page + self.rate_slots
                })
                .unwrap_or(self.page)
        } else {
            self.cursor.or(self.selected).unwrap_or(0)
        } as i32;
        let len = self.rows.len() as i32;
        self.cursor = (1..=len)
            .map(|n| (start + n * delta).rem_euclid(len) as usize)
            .find(|&i| self.enabled(i));
        if let Some(i) = self.cursor {
            self.page = if self.owner == Action::ChangeRate {
                i / self.rate_slots * self.rate_slots
            } else {
                selected_page(self.owner, i)
            }
        }
    }
    pub fn bounds(&self, l: &Layout) -> Box2 {
        let turbo = self.owner == Action::TurboMenu;
        let r = l.area(if turbo { Action::Mode(2) } else { self.owner });
        let width: f32 = if turbo {
            144.
        } else if self.owner == Action::PowerPlans {
            r.w.max(self.plan_label_width + Self::LABEL_PAD + 2. * ROW_INSET)
        } else if self.owner == Action::IccPreset {
            320.
        } else if matches!(self.owner, Action::Tuning(_)) {
            if self.disabled.is_empty() {
                238.
            } else {
                326.
            }
        } else {
            186.
        };
        let w = width.min((l.width - 16.).max(1.));
        let h = (self.slots() as f32 * 32. + 10.).min((l.height - 46.).max(1.));
        let x = (r.x + r.w - w).clamp(8., (l.width - w - 8.).max(8.));
        let y = if r.y + r.h + 4. + h > l.height - 6. {
            r.y - h - 4.
        } else {
            r.y + r.h + 4.
        };
        Box2::new(x, y.clamp(36., (l.height - h - 6.).max(36.)), w, h)
    }
    pub fn row(&self, l: &Layout, i: usize) -> Box2 {
        let r = self.bounds(l);
        if i < self.page || i >= self.page + self.visible() {
            return Box2::default();
        }
        let i = i - self.page;
        let h = self.row_height(r);
        Box2::new(
            r.x + ROW_INSET,
            r.y + 5. + i as f32 * h,
            (r.w - 2. * ROW_INSET).max(0.),
            h,
        )
    }
    pub fn at(&self, l: &Layout, x: f32, y: f32) -> Option<usize> {
        (self.page..(self.page + self.visible()).min(self.rows.len()))
            .find(|&i| self.enabled(i) && self.row(l, i).contains(x, y))
            .or_else(|| {
                self.rate_pages()
                    .find(|&i| self.page_info(l, i).0.contains(x, y))
            })
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Spring {
    pos: [f32; 4],
    vel: [f32; 4],
}
impl Spring {
    pub(crate) fn new(r: Box2) -> Self {
        Self {
            pos: [r.x, r.y, r.w, r.h],
            vel: [0.; 4],
        }
    }
    pub(crate) fn rect(self) -> Box2 {
        let [x, y, w, h] = self.pos;
        Box2::new(x, y, w, h)
    }
    // Exact critical damping over a frame. Keep velocity on retarget; clamp a
    // crossing caused by residual velocity to avoid bouncing past a new slot.
    pub(crate) fn advance(&mut self, goal: Box2, dt: f32) -> bool {
        const OMEGA: f32 = std::f32::consts::TAU / 0.28;
        let decay = (-OMEGA * dt).exp();
        let mut active = false;
        for (i, target) in [goal.x, goal.y, goal.w, goal.h].into_iter().enumerate() {
            let d = self.pos[i] - target;
            let v = self.vel[i];
            let c = v + OMEGA * d;
            let next = decay * (d + c * dt);
            let speed = decay * (v - OMEGA * c * dt);
            if d * next <= 0. || (next.abs() < 0.25 && speed.abs() < 1.) {
                self.pos[i] = target;
                self.vel[i] = 0.;
            } else {
                self.pos[i] = target + next;
                self.vel[i] = speed;
                active = true;
            }
        }
        active
    }
}

mod board;
pub use board::{TileBoard, TileStep};

/// Non-overlapping physical rectangles. No area outside the viewport is submitted.
#[derive(Default)]
pub struct Damage(pub Vec<windows::Win32::Foundation::RECT>);
impl Damage {
    pub fn include(&mut self, r: Box2, l: &Layout, scale: f32) {
        use windows::Win32::Foundation::RECT;
        let mut q = RECT {
            left: ((r.x - 2.).max(l.body_x) * scale).floor() as i32,
            top: ((r.y - 2.).max(32.) * scale).floor() as i32,
            right: ((r.x + r.w + 2.).min(l.width) * scale).ceil() as i32,
            bottom: ((r.y + r.h + 2.).min(l.height - l.footer) * scale).ceil() as i32,
        };
        if q.left >= q.right || q.top >= q.bottom {
            return;
        }
        while let Some(i) = self.0.iter().position(|a| {
            a.left <= q.right && q.left <= a.right && a.top <= q.bottom && q.top <= a.bottom
        }) {
            let a = self.0.swap_remove(i);
            q.left = q.left.min(a.left);
            q.top = q.top.min(a.top);
            q.right = q.right.max(a.right);
            q.bottom = q.bottom.max(a.bottom);
        }
        self.0.push(q);
    }
}

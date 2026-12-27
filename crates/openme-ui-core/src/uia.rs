//! UI-thread publication, free-threaded queries. No COM call borrows App.
mod labels;
mod provider;
mod semantics;
use crate::view::*;
use semantics::*;
use std::{
    cell::RefCell,
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use windows::Win32::{
    Foundation::*,
    Graphics::Dwm::*,
    UI::{Accessibility::*, Input::KeyboardAndMouse::GetFocus, WindowsAndMessaging::*},
};

pub(crate) const MESSAGE: u32 = WM_APP + 31;
type Lease = (u64, u64);
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Target {
    Action(Action),
    Row(Action, usize),
}
#[derive(Clone, Copy, Debug)]
pub enum Op {
    Focus,
    Invoke,
    Set(i32),
}
#[derive(Clone, Copy)]
struct Request {
    epoch: u64,
    index: Option<usize>,
    op: Op,
}
struct Data {
    epoch: u64,
    tree: Option<Arc<Tree>>,
    queue: VecDeque<Request>,
}
struct Hub {
    window: isize,
    data: Mutex<Data>,
}
impl Hub {
    fn new(window: isize) -> Self {
        Self {
            window,
            data: Mutex::new(Data {
                epoch: 0,
                tree: None,
                queue: VecDeque::new(),
            }),
        }
    }
    fn hwnd(&self) -> HWND {
        HWND(self.window as _)
    }
}
impl Data {
    fn replace(&mut self, next: Option<Arc<Tree>>) -> (Option<Arc<Tree>>, bool) {
        let old = std::mem::replace(&mut self.tree, next);
        let changed = !matches!((&old,&self.tree),(Some(a),Some(b)) if a.same_scope(b));
        if changed {
            self.epoch += 1;
            self.queue.clear();
        }
        (old, changed)
    }
    fn valid(&self, r: Request) -> bool {
        let Some(tree) = &self.tree else { return false };
        r.epoch == self.epoch
            && match r.index {
                None => matches!(r.op, Op::Focus),
                Some(i) => tree
                    .nodes
                    .get(i)
                    .is_some_and(|n| n.target.is_some() && n.role.accepts(r.op)),
            }
    }
    fn queue(&mut self, r: Request) -> bool {
        if !self.valid(r) || self.queue.len() >= 64 {
            return false;
        }
        self.queue.push_back(r);
        true
    }
    fn take_request(&mut self, lease: Lease, s: &State) -> Option<Request> {
        let r = self.queue.pop_front()?;
        let tree = self.tree.as_ref()?;
        if tree.lease != lease
            || tree.page != s.page
            || tree.editing != s.editing
            || !self.valid(r)
            || (r.index.is_none() && s.editing)
        {
            return None;
        }
        Some(r)
    }
}
thread_local! {
    static SOURCE: std::cell::Cell<Option<fn(HWND,bool)->Option<Publication>>> = const {std::cell::Cell::new(None)};
    static REQUESTED: std::cell::Cell<HWND> = std::cell::Cell::new(HWND::default());
    static ACTIVE:RefCell<Option<Arc<Hub>>>=const{RefCell::new(None)};
}
fn current(h: HWND) -> Option<Arc<Hub>> {
    ACTIVE.with(|cell| {
        cell.borrow()
            .as_ref()
            .filter(|hub| hub.hwnd() == h)
            .cloned()
    })
}
pub unsafe fn visible(h: HWND) -> bool {
    !crate::shell::blocked(h) && on_screen(h)
}
unsafe fn on_screen(h: HWND) -> bool {
    let mut cloak = 0u32;
    IsWindowVisible(h).as_bool()
        && !IsIconic(h).as_bool()
        && DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&mut cloak as *mut u32).cast(), 4).is_ok()
        && cloak == 0
}
pub fn hide(h: HWND) {
    if REQUESTED.get() == h {
        REQUESTED.set(HWND::default());
    }
    if let Some(hub) = current(h) {
        ACTIVE.set(None);
        hub.data.lock().unwrap().replace(None);
    }
}
pub(crate) unsafe fn destroy(h: HWND) {
    hide(h);
    UiaReturnRawElementProvider(h, WPARAM(0), LPARAM(0), None);
}
// Project from App only on the UI thread. No borrowed state reaches a provider.
pub struct Publication(Tree);
pub fn snapshot(l: &Layout, s: &State, lease: Lease, dpi: u32, focused: bool) -> Publication {
    Publication(Tree::build(l, s, lease, dpi, focused))
}
pub fn install_source(source: fn(HWND, bool) -> Option<Publication>) {
    SOURCE.set(Some(source));
}

fn project(
    hub: &Arc<Hub>,
    requested: bool,
    visual_only: bool,
    build: impl FnOnce() -> Option<Publication>,
) -> Option<Tree> {
    {
        let mut data = hub.data.lock().unwrap();
        // One TLS reference plus our local one. Queries may outlive listeners.
        if !requested && Arc::strong_count(hub) <= 2 && data.queue.is_empty() {
            if data.tree.is_some() {
                data.replace(None);
            }
            return None;
        }
        if visual_only && data.tree.is_some() {
            return None;
        }
    }
    build().map(|p| p.0)
}
unsafe fn request_sync(h: HWND) {
    if REQUESTED.replace(h) != h {
        crate::shell::enqueue(h, crate::shell::Event::SyncAccessibility);
    }
}
pub(crate) unsafe fn get_object(h: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(hub) = current(h).filter(|_| visible(h)) {
        let focused = GetFocus() == h;
        if let Some(tree) = project(&hub, true, true, || SOURCE.get()?(h, focused)) {
            hub.data.lock().unwrap().replace(Some(Arc::new(tree)));
        } else if hub.data.lock().unwrap().tree.is_none() {
            // A nested USER32 dispatch may interrupt an exclusive App task.
            request_sync(h);
        }
        if let Ok(root) = provider::root(hub) {
            return UiaReturnRawElementProvider(h, wp, lp, &root);
        }
    }
    LRESULT(0)
}
unsafe fn install(hub: Arc<Hub>, tree: Tree, notify: bool) {
    let new = Arc::new(tree);
    let (old, changed, epoch) = {
        let mut data = hub.data.lock().unwrap();
        let (old, changed) = data.replace(Some(new.clone()));
        (old, changed, data.epoch)
    };
    // Calling UIA may re-enter USER32. Neither a TLS borrow nor a mutex is held.
    if notify {
        provider::events(hub, epoch, old.as_deref(), &new, changed);
    }
}
pub unsafe fn publish(h: HWND, dpi: u32, l: &Layout, s: &State, lease: Lease, visual_only: bool) {
    if !visible(h) {
        hide(h);
        return;
    }
    let hub = current(h).unwrap_or_else(|| {
        let next = Arc::new(Hub::new(h.0 as isize));
        if let Some(previous) = ACTIVE.replace(Some(next.clone())) {
            previous.data.lock().unwrap().replace(None);
        }
        next
    });
    let notify = UiaClientsAreListening().as_bool();
    let requested = REQUESTED.get() == h;
    if requested {
        REQUESTED.set(HWND::default());
    }
    if let Some(tree) = project(&hub, notify || requested, visual_only, || {
        Some(snapshot(l, s, lease, dpi, GetFocus() == h))
    }) {
        install(hub, tree, notify);
    }
}
// Always publish the latest readings, even for a client that is only querying.
// A tick with no listeners copies one small value, without constructing any COM objects.
pub unsafe fn live(h: HWND, readings: Readings) {
    let Some(hub) = current(h) else { return };
    let notify = UiaClientsAreListening().as_bool();
    let (epoch, old, new) = {
        let mut d = hub.data.lock().unwrap();
        let epoch = d.epoch;
        let Some(t) = d.tree.as_mut() else {
            drop(d);
            if notify {
                request_sync(h);
            }
            return;
        };
        if t.modal || t.readings == readings {
            return;
        }
        let old = t.readings.clone();
        Arc::make_mut(t).readings = readings;
        if !notify {
            return;
        }
        (epoch, old, t.clone())
    };
    provider::live_events(hub, epoch, &new, &old);
}
pub unsafe fn take(h: HWND, lease: Lease, l: &Layout, s: &State) -> Option<(Option<Target>, Op)> {
    let hub = current(h)?;
    if !visible(h) {
        hide(h);
        return None;
    }
    let mut data = hub.data.lock().unwrap();
    let r = data.take_request(lease, s)?;
    let tree = data.tree.as_ref()?.clone();
    drop(data);
    let Some(i) = r.index else {
        return Some((None, r.op));
    };
    let old = &tree.nodes[i];
    // Reproject against the current capabilities, menu contents and modal state.
    let fresh = Tree::build(l, s, lease, tree.dpi, false);
    let node = fresh.nodes.get(i)?;
    if !fresh.same_scope(&tree) || node.target != old.target || !node.role.accepts(r.op) {
        return None;
    }
    Some((node.target, r.op))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tree_is_lazy_until_query_or_listener_and_skips_hover() {
        let s = State::default();
        let l = Layout::new(true, 1180., 850., &s);
        let active = Arc::new(Hub::new(1));
        let local = active.clone();
        let count = std::cell::Cell::new(0);
        let publish = |request, visual| {
            if let Some(tree) = project(&local, request, visual, || {
                count.set(count.get() + 1);
                Some(snapshot(&l, &s, (1, 2), 96, true))
            }) {
                local.data.lock().unwrap().replace(Some(Arc::new(tree)));
            }
        };
        for _ in 0..100 {
            publish(false, false);
        }
        assert_eq!(count.get(), 0);
        publish(true, true); // WM_GETOBJECT
        let provider = local.clone();
        for _ in 0..100 {
            publish(false, true);
        }
        assert_eq!(count.get(), 1);
        publish(false, false); // attached, querying without events
        assert_eq!(count.get(), 2);
        drop(provider);
        publish(false, false);
        assert!(local.data.lock().unwrap().tree.is_none());
        publish(true, false); // listener joins
        publish(true, true);
        assert_eq!(count.get(), 3);
    }
    #[test]
    fn native_edit_discards_root_focus_without_blocking_explicit_controls() {
        let mut data = Hub::new(0).data.into_inner().unwrap();
        let mut s = State::default();
        let lease = (1, 2);
        // Keep the same control keys so editing alone must invalidate old requests.
        let mut layout = Layout::new(true, 1180., 850., &s);
        layout.actions = vec![(Action::Slider, Box2::new(80., 60., 120., 30.))];
        let build = |s: &State| Arc::new(Tree::build(&layout, s, lease, 96, true));
        data.replace(Some(build(&s)));
        let root = Request {
            index: None,
            op: Op::Focus,
            epoch: data.epoch,
        };
        assert!(data.queue(root));
        s.editing = true;
        assert!(data.take_request(lease, &s).is_none());
        assert!(data.queue(root));
        data.replace(Some(build(&s)));
        assert!(data.queue.is_empty() && !data.valid(root));
        let during = Request {
            epoch: data.epoch,
            ..root
        };
        assert!(data.queue(during));
        assert!(data.take_request(lease, &s).is_none());
        let child = Request {
            index: Some(0),
            ..during
        };
        assert!(data.queue(child));
        assert_eq!(data.take_request(lease, &s).unwrap().index, Some(0));
        assert!(data.queue(during));
        s.editing = false;
        data.replace(Some(build(&s)));
        assert!(data.queue.is_empty() && !data.valid(during));
        assert!(data.queue(Request {
            epoch: data.epoch,
            ..root
        }));
        assert!(data.take_request(lease, &s).is_some());
    }
    #[test]
    fn bounded_actions_invalidated_on_hide_or_modal() {
        let mut data = Hub::new(0).data.into_inner().unwrap();
        let mut s = State::default();
        let build = |s: &State| {
            Arc::new(Tree::build(
                &Layout::new(true, 1180., 850., s),
                s,
                (1, 2),
                96,
                true,
            ))
        };
        data.replace(Some(build(&s)));
        let req = Request {
            index: None,
            op: Op::Focus,
            epoch: data.epoch,
        };
        for _ in 0..64 {
            assert!(data.queue(req))
        }
        assert!(!data.queue(req));
        s.trial = Some((165, 60, 15));
        data.replace(Some(build(&s)));
        assert!(data.queue.is_empty() && !data.valid(req));
        let req = Request {
            epoch: data.epoch,
            ..req
        };
        assert!(data.queue(req));
        data.replace(None);
        assert!(!data.valid(req) && data.queue.is_empty());
    }
}

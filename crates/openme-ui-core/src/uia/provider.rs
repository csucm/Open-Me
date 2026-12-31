//! The generated windows 0.58 traits cannot express S_OK with a null interface.
//! These declarations mirror the SDK vtables, including nullable COM out-pointers.
//! Only owned, non-null Rust interfaces cross into_raw. No null interface transmute.
#![allow(non_snake_case, non_upper_case_globals)]
use super::*;
use std::{ffi::c_void, mem::MaybeUninit, ptr::null_mut};
use windows::Win32::{
    Graphics::Gdi::ClientToScreen,
    System::{Com::SAFEARRAY, Ole::*, Variant::VT_I4},
};
use windows_core::{
    implement, interface, Error, IUnknown, IUnknown_Vtbl, Interface, Result, HRESULT, VARIANT,
};

type Out = *mut *mut c_void;
#[interface("d6dd68d1-86fd-4332-8666-9abedea2d24c")]
unsafe trait Simple: IUnknown {
    fn options(&self, out: *mut ProviderOptions) -> HRESULT;
    fn pattern(&self, id: UIA_PATTERN_ID, out: Out) -> HRESULT;
    fn property(&self, id: UIA_PROPERTY_ID, out: *mut MaybeUninit<VARIANT>) -> HRESULT;
    fn host(&self, out: Out) -> HRESULT;
}
#[interface("f7063da8-8359-439c-9297-bbc5299a7d87")]
unsafe trait Fragment: IUnknown {
    fn navigate(&self, direction: NavigateDirection, out: Out) -> HRESULT;
    fn runtime(&self, out: *mut *mut SAFEARRAY) -> HRESULT;
    fn bounds(&self, out: *mut UiaRect) -> HRESULT;
    fn embedded(&self, out: *mut *mut SAFEARRAY) -> HRESULT;
    fn focus(&self) -> HRESULT;
    fn root(&self, out: Out) -> HRESULT;
}
#[interface("620ce2a5-ab8f-40a9-86cb-de3c75599b58")]
unsafe trait Root: IUnknown {
    fn point(&self, x: f64, y: f64, out: Out) -> HRESULT;
    fn focused(&self, out: Out) -> HRESULT;
}
#[interface("2acad808-b2d4-452d-a407-91ff1ad167b2")]
unsafe trait Selection: IUnknown {
    fn select(&self) -> HRESULT;
    fn add(&self) -> HRESULT;
    fn remove(&self) -> HRESULT;
    fn selected(&self, out: *mut BOOL) -> HRESULT;
    fn container(&self, out: Out) -> HRESULT;
}
#[implement(Simple, Fragment, Root)]
struct Window(Element);
#[implement(Simple, Fragment)]
struct Child(Element);
#[implement(IInvokeProvider)]
struct Invoke(Element);
#[implement(IExpandCollapseProvider)]
struct DisclosureProvider(Element);
#[implement(IToggleProvider)]
struct Toggle(Element);
#[implement(IScrollProvider)]
struct NotesScroll(Element);
#[implement(IRangeValueProvider)]
struct Slider(Element);
#[implement(Selection)]
struct Choice(Element);

fn unavailable() -> Error {
    Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}
fn invalid() -> Error {
    Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32))
}
unsafe fn write<T>(out: *mut T, result: Result<T>) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    match result {
        Ok(v) => {
            out.write(v);
            S_OK
        }
        Err(e) => e.code(),
    }
}
unsafe fn object<T: Interface>(out: Out, result: Result<Option<T>>) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    out.write(null_mut());
    write(
        out,
        result.map(|v| v.map_or(null_mut(), Interface::into_raw)),
    )
}
#[derive(Clone)]
struct Element {
    hub: Arc<Hub>,
    epoch: u64,
    index: Option<usize>,
}
pub(super) fn root(hub: Arc<Hub>) -> Result<IRawElementProviderSimple> {
    Element {
        hub,
        epoch: 0,
        index: None,
    }
    .simple()
}
impl Element {
    fn at(&self, index: Option<usize>) -> Self {
        Self {
            index,
            ..self.clone()
        }
    }
    fn simple(&self) -> Result<IRawElementProviderSimple> {
        let raw: Simple = if self.index.is_some() {
            Child(self.clone()).into()
        } else {
            Window(self.clone()).into()
        };
        raw.cast()
    }
    fn view(&self) -> Result<(Self, Arc<Tree>)> {
        if !unsafe { on_screen(self.hub.hwnd()) } {
            return Err(unavailable());
        }
        let data = self.hub.data.lock().unwrap();
        let tree = data.tree.clone().ok_or_else(unavailable)?;
        if self
            .index
            .is_some_and(|i| self.epoch != data.epoch || i >= tree.nodes.len())
        {
            return Err(unavailable());
        }
        Ok((
            Self {
                epoch: data.epoch,
                ..self.clone()
            },
            tree,
        ))
    }
    fn role(&self) -> Result<Role> {
        let (_, t) = self.view()?;
        Ok(t.nodes[self.index.ok_or_else(invalid)?].role)
    }
    fn send(&self, op: Op) -> Result<()> {
        if !unsafe { on_screen(self.hub.hwnd()) } {
            return Err(unavailable());
        }
        let mut data = self.hub.data.lock().unwrap();
        let r = Request {
            op,
            index: self.index,
            epoch: if self.index.is_none() {
                data.epoch
            } else {
                self.epoch
            },
        };
        if !data.valid(r) {
            return Err(unavailable());
        }
        // Consecutive pending writes to the same slider share one wake-up.
        if matches!(op, Op::Set(_)) {
            if let Some(last) = data
                .queue
                .back_mut()
                .filter(|q| q.index == r.index && matches!(q.op, Op::Set(_)))
            {
                *last = r;
                return Ok(());
            }
        }
        if !data.queue(r) {
            return Err(invalid());
        }
        // Asynchronous PostMessage cannot dispatch on this stack. No App access.
        if let Err(e) = unsafe { PostMessageW(self.hub.hwnd(), MESSAGE, WPARAM(0), LPARAM(0)) } {
            data.queue.pop_back();
            return Err(e);
        }
        Ok(())
    }
    fn pattern(&self, id: UIA_PATTERN_ID) -> Result<Option<IUnknown>> {
        let (e, t) = self.view()?;
        let Some(i) = e.index else { return Ok(None) };
        Ok(Some(match (id, t.nodes[i].role) {
            (UIA_ExpandCollapsePatternId, Role::Disclosure(_)) => DisclosureProvider(e).into(),
            (
                UIA_InvokePatternId,
                Role::Button | Role::Disclosure(_) | Role::Choice(_) | Role::Menu(_),
            ) => Invoke(e).into(),
            (UIA_TogglePatternId, Role::Toggle(_)) => Toggle(e).into(),
            (UIA_SelectionItemPatternId, Role::Choice(_) | Role::Menu(Some(_))) => Choice(e).into(),
            (UIA_ScrollPatternId, Role::Scroll{..})=>NotesScroll(e).into(),
            (UIA_RangeValuePatternId, Role::Range(_)) => Slider(e).into(),
            _ => return Ok(None),
        }))
    }
    fn property(&self, id: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let (_, t) = self.view()?;
        let n = self.index.map(|i| &t.nodes[i]);
        let kind = match n.map(|n| n.role) {
            None => UIA_WindowControlTypeId,
            Some(Role::Scroll{..})=>UIA_DocumentControlTypeId,
            Some(Role::Text) => UIA_TextControlTypeId,
            Some(Role::Button | Role::Disclosure(_)) => UIA_ButtonControlTypeId,
            Some(Role::Choice(_)) => UIA_RadioButtonControlTypeId,
            Some(Role::Toggle(_)) => UIA_CheckBoxControlTypeId,
            Some(Role::Menu(_)) => UIA_MenuItemControlTypeId,
            Some(Role::Range(_)) if n.is_some_and(|n|n.key=="UpdateProgress")=>UIA_ProgressBarControlTypeId,
            Some(Role::Range(_)) => UIA_SliderControlTypeId,
            Some(Role::FocusOnly) => UIA_CustomControlTypeId,
        };
        Ok(match id {
            UIA_NamePropertyId => match self.index {
                Some(i) => t.name(i).as_ref().into(),
                None => t.title.as_str().into(),
            },
            UIA_AutomationIdPropertyId => n
                .map_or(if t.full { "Full" } else { "Mini" }, |n| n.key.as_str())
                .into(),
            UIA_ControlTypePropertyId => kind.0.into(),
            UIA_IsDialogPropertyId => (n.is_none() && t.modal).into(),
            UIA_IsKeyboardFocusablePropertyId => n.is_none_or(|n| n.role.focusable()).into(),
            UIA_HasKeyboardFocusPropertyId => {
                (self.index.is_some() && self.index == t.focus).into()
            }
            UIA_IsEnabledPropertyId
            | UIA_IsControlElementPropertyId
            | UIA_IsContentElementPropertyId => true.into(),
            UIA_IsOffscreenPropertyId => false.into(),
            _ => VARIANT::default(),
        })
    }
    fn host(&self) -> Result<Option<IRawElementProviderSimple>> {
        self.view()?;
        if self.index.is_none() {
            unsafe { UiaHostProviderFromHwnd(self.hub.hwnd()).map(Some) }
        } else {
            Ok(None)
        }
    }
    fn navigate(&self, d: NavigateDirection) -> Result<Option<Fragment>> {
        let (e, t) = self.view()?;
        let i = match (e.index, d) {
            (Some(_), NavigateDirection_Parent) => None,
            (None, NavigateDirection_FirstChild) if !t.nodes.is_empty() => Some(0),
            (None, NavigateDirection_LastChild) if !t.nodes.is_empty() => Some(t.nodes.len() - 1),
            (Some(i), NavigateDirection_NextSibling) if i + 1 < t.nodes.len() => Some(i + 1),
            (Some(i), NavigateDirection_PreviousSibling) if i > 0 => Some(i - 1),
            _ => return Ok(None),
        };
        Ok(Some(e.at(i).fragment()))
    }
    fn fragment(&self) -> Fragment {
        if self.index.is_none() {
            Window(self.clone()).into()
        } else {
            Child(self.clone()).into()
        }
    }
    unsafe fn runtime(&self) -> Result<*mut SAFEARRAY> {
        let (_, t) = self.view()?;
        let Some(i) = self.index else {
            return Ok(null_mut());
        };
        let key = &t.nodes[i].key;
        let a = SafeArrayCreateVector(VT_I4, 0, 1 + key.len() as u32);
        if a.is_null() {
            return Err(Error::from_hresult(E_OUTOFMEMORY));
        }
        for (idx, v) in std::iter::once(UiaAppendRuntimeId as i32)
            .chain(key.bytes().map(i32::from))
            .enumerate()
        {
            if let Err(e) = SafeArrayPutElement(a, &(idx as i32), (&v as *const i32).cast()) {
                let _ = SafeArrayDestroy(a);
                return Err(e);
            }
        }
        Ok(a)
    }
    fn origin(&self) -> Result<POINT> {
        let mut p = POINT::default();
        unsafe { ClientToScreen(self.hub.hwnd(), &mut p).ok()? };
        Ok(p)
    }
    fn bounds(&self) -> Result<UiaRect> {
        let (_, t) = self.view()?;
        let p = self.origin()?;
        let r = self.index.map_or(t.bounds, |i| t.nodes[i].rect);
        let scale = t.dpi as f64 / 96.;
        Ok(UiaRect {
            left: p.x as f64 + r.x as f64 * scale,
            top: p.y as f64 + r.y as f64 * scale,
            width: r.w as f64 * scale,
            height: r.h as f64 * scale,
        })
    }
    fn hit(&self, x: f64, y: f64) -> Result<Option<Fragment>> {
        let (e, t) = self.view()?;
        let p = e.origin()?;
        let scale = 96. / t.dpi as f64;
        let (x, y) = (
            ((x - p.x as f64) * scale) as f32,
            ((y - p.y as f64) * scale) as f32,
        );
        if !t.bounds.contains(x, y) {
            return Ok(None);
        }
        Ok(Some(
            e.at(t.nodes.iter().rposition(|n| n.rect.contains(x, y)))
                .fragment(),
        ))
    }
}
macro_rules! element {
    ($ty:ty) => {
        impl Simple_Impl for $ty {
            unsafe fn options(&self, out: *mut ProviderOptions) -> HRESULT {
                write(
                    out,
                    Ok(ProviderOptions_ServerSideProvider | ProviderOptions_ProviderOwnsSetFocus),
                )
            }
            unsafe fn pattern(&self, id: UIA_PATTERN_ID, out: Out) -> HRESULT {
                object(out, self.0.pattern(id))
            }
            unsafe fn property(
                &self,
                id: UIA_PROPERTY_ID,
                out: *mut MaybeUninit<VARIANT>,
            ) -> HRESULT {
                write(out, self.0.property(id).map(MaybeUninit::new))
            }
            unsafe fn host(&self, out: Out) -> HRESULT {
                object(out, self.0.host())
            }
        }
        impl Fragment_Impl for $ty {
            unsafe fn navigate(&self, d: NavigateDirection, out: Out) -> HRESULT {
                object(out, self.0.navigate(d))
            }
            unsafe fn runtime(&self, out: *mut *mut SAFEARRAY) -> HRESULT {
                if out.is_null() {
                    return E_POINTER;
                }
                write(out, self.0.runtime())
            }
            unsafe fn bounds(&self, out: *mut UiaRect) -> HRESULT {
                write(out, self.0.bounds())
            }
            unsafe fn embedded(&self, out: *mut *mut SAFEARRAY) -> HRESULT {
                write(out, Ok(null_mut()))
            }
            unsafe fn focus(&self) -> HRESULT {
                self.0.send(Op::Focus).into()
            }
            unsafe fn root(&self, out: Out) -> HRESULT {
                object::<Root>(
                    out,
                    self.0.view().map(|(e, _)| Some(Window(e.at(None)).into())),
                )
            }
        }
    };
}
element!(Window_Impl);
element!(Child_Impl);
impl Root_Impl for Window_Impl {
    unsafe fn point(&self, x: f64, y: f64, out: Out) -> HRESULT {
        object(out, self.0.hit(x, y))
    }
    unsafe fn focused(&self, out: Out) -> HRESULT {
        object(
            out,
            self.0
                .view()
                .map(|(e, t)| t.focus.map(|i| e.at(Some(i)).fragment())),
        )
    }
}
impl IInvokeProvider_Impl for Invoke_Impl {
    fn Invoke(&self) -> Result<()> {
        self.0.send(Op::Invoke)
    }
}
impl IExpandCollapseProvider_Impl for DisclosureProvider_Impl {
    fn Expand(&self) -> Result<()> {
        match self.0.role()? {
            Role::Disclosure(false) => self.0.send(Op::Invoke),
            Role::Disclosure(true) => Ok(()),
            _ => Err(invalid()),
        }
    }
    fn Collapse(&self) -> Result<()> {
        match self.0.role()? {
            Role::Disclosure(true) => self.0.send(Op::Invoke),
            Role::Disclosure(false) => Ok(()),
            _ => Err(invalid()),
        }
    }
    fn ExpandCollapseState(&self) -> Result<ExpandCollapseState> {
        match self.0.role()? {
            Role::Disclosure(true) => Ok(ExpandCollapseState_Expanded),
            Role::Disclosure(false) => Ok(ExpandCollapseState_Collapsed),
            _ => Err(invalid()),
        }
    }
}
fn toggle(v: Option<bool>) -> ToggleState {
    match v {
        Some(true) => ToggleState_On,
        Some(false) => ToggleState_Off,
        None => ToggleState_Indeterminate,
    }
}
impl IToggleProvider_Impl for Toggle_Impl {
    fn Toggle(&self) -> Result<()> {
        self.0.send(Op::Invoke)
    }
    fn ToggleState(&self) -> Result<ToggleState> {
        match self.0.role()? {
            Role::Toggle(b) => Ok(toggle(b)),
            _ => Err(invalid()),
        }
    }
}
impl Selection_Impl for Choice_Impl {
    unsafe fn select(&self) -> HRESULT {
        self.0.send(Op::Invoke).into()
    }
    unsafe fn add(&self) -> HRESULT {
        if self.0.chosen().unwrap_or(false) {
            S_OK
        } else {
            invalid().code()
        }
    }
    unsafe fn remove(&self) -> HRESULT {
        invalid().code()
    }
    unsafe fn selected(&self, out: *mut BOOL) -> HRESULT {
        write(out, self.0.chosen().map(BOOL::from))
    }
    unsafe fn container(&self, out: Out) -> HRESULT {
        // Single-choice groups have no separate SelectionProvider container.
        object::<Simple>(out, self.0.view().map(|_| None))
    }
}
impl Element {
    fn chosen(&self) -> Result<bool> {
        match self.role()? {
            Role::Choice(b) | Role::Menu(Some(b)) => Ok(b),
            _ => Err(invalid()),
        }
    }
    fn scalar(&self) -> Result<Scalar> {
        match self.role()? {
            Role::Range(r) => Ok(r),
            _ => Err(invalid()),
        }
    }
}
impl NotesScroll_Impl {
    fn metrics(&self)->Result<(i32,i32,i32)>{
        match self.0.role()?{
            Role::Scroll{offset,max,viewport} if max>0=>Ok((offset,max,viewport)),
            _=>Err(unavailable())
        }
    }
}
impl IScrollProvider_Impl for NotesScroll_Impl{
    fn Scroll(&self,h:ScrollAmount,v:ScrollAmount)->Result<()>{
        if h!=ScrollAmount_NoAmount{return Err(invalid())}
        let (offset,max,viewport)=self.metrics()?;
        let page=(viewport-22).max(1);
        let delta=match v{
            ScrollAmount_LargeDecrement=>-page, ScrollAmount_LargeIncrement=>page,
            ScrollAmount_SmallDecrement=>-32,ScrollAmount_SmallIncrement=>32,
            ScrollAmount_NoAmount=>return Ok(()),_=>return Err(invalid())
        };
        self.0.send(Op::Set((offset+delta).clamp(0,max)))
    }
    fn SetScrollPercent(&self,h:f64,v:f64)->Result<()>{
        let (_,max,_)=self.metrics()?;
        if h != -1. || !(0. ..=100.).contains(&v){return Err(invalid())}
        self.0.send(Op::Set((v*max as f64/100.).round() as i32))
    }
    fn HorizontalScrollPercent(&self)->Result<f64>{Ok(-1.)}
    fn VerticalScrollPercent(&self)->Result<f64>{let (offset,max,_)=self.metrics()?;Ok(100.*offset as f64/max as f64)}
    fn HorizontalViewSize(&self)->Result<f64>{Ok(100.)}
    fn VerticalViewSize(&self)->Result<f64>{let (_,max,viewport)=self.metrics()?;Ok(100.*viewport as f64/(max+viewport) as f64)}
    fn HorizontallyScrollable(&self)->Result<BOOL>{Ok(false.into())}
    fn VerticallyScrollable(&self)->Result<BOOL>{self.metrics()?;Ok(true.into())}
}
impl IRangeValueProvider_Impl for Slider_Impl {
    fn SetValue(&self, v: f64) -> Result<()> {
        let r = self.0.scalar()?;
        if r.readonly {
            return Err(invalid());
        }
        let n = r
            .convert(v)
            .ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
        self.0.send(Op::Set(n))
    }
    fn IsReadOnly(&self) -> Result<BOOL> {
        Ok(self.0.scalar()?.readonly.into())
    }
    fn Value(&self) -> Result<f64> {
        let r = self.0.scalar()?;
        Ok(r.units(r.value))
    }
    fn Minimum(&self) -> Result<f64> {
        let r = self.0.scalar()?;
        Ok(r.units(r.min))
    }
    fn Maximum(&self) -> Result<f64> {
        let r = self.0.scalar()?;
        Ok(r.units(r.max))
    }
    fn SmallChange(&self) -> Result<f64> {
        let r = self.0.scalar()?;
        Ok(r.units(r.step))
    }
    fn LargeChange(&self) -> Result<f64> {
        let r = self.0.scalar()?;
        Ok(r.units((r.step * 10).min(r.max - r.min)))
    }
}

pub(super) unsafe fn events(
    hub: Arc<Hub>,
    epoch: u64,
    old: Option<&Tree>,
    new: &Tree,
    changed: bool,
) {
    let root = Element {
        hub,
        epoch,
        index: None,
    };
    if changed {
        if let Ok(p) = root.simple() {
            let _ = UiaRaiseStructureChangedEvent(
                &p,
                StructureChangeType_ChildrenInvalidated,
                null_mut(),
                0,
            );
        }
    }
    if changed || new.focus != old.and_then(|t| t.focus) {
        if let Some(i) = new.focus {
            if let Ok(p) = root.at(Some(i)).simple() {
                let _ = UiaRaiseAutomationEvent(&p, UIA_AutomationFocusChangedEventId);
            }
        }
    }
    let Some(old) = old.filter(|_| !changed) else {
        return;
    };
    let notify = |index: Option<usize>, id, a: VARIANT, b: VARIANT| {
        if let Ok(p) = root.at(index).simple() {
            let _ = UiaRaiseAutomationPropertyChangedEvent(&p, id, &a, &b);
        }
    };
    if old.title != new.title {
        notify(
            None,
            UIA_NamePropertyId,
            old.title.as_str().into(),
            new.title.as_str().into(),
        );
    }
    if old.readings != new.readings || old.factory_discrete != new.factory_discrete {
        live_events(
            root.hub.clone(),
            epoch,
            new,
            &old.readings,
            old.factory_discrete,
        );
    }
    for (i, (a, b)) in old.nodes.iter().zip(&new.nodes).enumerate() {
        if a.live.is_none() && a.name != b.name {
            notify(
                Some(i),
                UIA_NamePropertyId,
                a.name.as_str().into(),
                b.name.as_str().into(),
            );
        }
        if a.role == b.role {
            continue;
        }
        match (a.role, b.role) {
            (Role::Range(x), Role::Range(y)) => {
                for (id, from, to) in [
                    (UIA_RangeValueValuePropertyId, x.value, y.value),
                    (UIA_RangeValueMinimumPropertyId, x.min, y.min),
                    (UIA_RangeValueMaximumPropertyId, x.max, y.max),
                ] {
                    if from != to {
                        notify(Some(i), id, x.units(from).into(), y.units(to).into());
                    }
                }
            }
            (Role::Toggle(x), Role::Toggle(y)) => notify(
                Some(i),
                UIA_ToggleToggleStatePropertyId,
                toggle(x).0.into(),
                toggle(y).0.into(),
            ),
            (Role::Choice(x), Role::Choice(y)) | (Role::Menu(Some(x)), Role::Menu(Some(y))) => {
                notify(
                    Some(i),
                    UIA_SelectionItemIsSelectedPropertyId,
                    x.into(),
                    y.into(),
                )
            }
            _ => (),
        }
    }
}

pub(super) unsafe fn live_events(
    hub: Arc<Hub>,
    epoch: u64,
    t: &Tree,
    old: &Readings,
    old_discrete: bool,
) {
    for (i, node) in t.nodes.iter().enumerate() {
        let Some(field) = node.live else { continue };
        let (a, b) = (
            field.name(old, old_discrete),
            field.name(&t.readings, t.factory_discrete),
        );
        if a == b {
            continue;
        }
        let e = Element {
            hub: hub.clone(),
            epoch,
            index: Some(i),
        };
        if let Ok(p) = e.simple() {
            let _ = UiaRaiseAutomationPropertyChangedEvent(
                &p,
                UIA_NamePropertyId,
                &VARIANT::from(a.as_str()),
                &VARIANT::from(b.as_str()),
            );
        }
    }
}

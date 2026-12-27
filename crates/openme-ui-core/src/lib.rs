pub mod controls;
pub mod editor;
pub mod graphics;
mod icons;
pub mod motion;
pub mod shell;
pub mod uia;
pub mod view;
use std::cell::Cell;
use windows::Win32::{Foundation::HWND, System::Performance::QueryPerformanceCounter};

type Draw = unsafe fn(HWND, bool) -> bool;
thread_local! {static DRAW:Cell<Option<Draw>>=const{Cell::new(None)};}
pub fn install_draw(draw: Draw) {
    DRAW.set(Some(draw));
}
unsafe fn sync_draw(hwnd: HWND, resize: bool) -> bool {
    DRAW.get().is_some_and(|f| f(hwnd, resize))
}
pub fn now() -> i64 {
    let mut value = 0;
    unsafe { QueryPerformanceCounter(&mut value).expect("QPC unavailable") };
    value
}

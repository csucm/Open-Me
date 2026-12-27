//! Opt-in for manual coexistence testing only. The only output is a Caps Lock state bit.
use super::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CAPITAL};
thread_local! {static DEST:Cell<HWND>=Cell::new(HWND::default());}
pub(super) const CHANGE: u32 = WM_APP + 47;
pub(super) struct Caps(HHOOK);
impl Caps {
    pub(super) unsafe fn install(hwnd: HWND) -> Result<Self> {
        let h = SetWindowsHookExW(WH_KEYBOARD_LL, Some(caps_up), GetModuleHandleW(None)?, 0)?;
        DEST.set(hwnd);
        Ok(Self(h))
    }
}
unsafe extern "system" fn caps_up(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == 0 && matches!(w.0 as u32, WM_KEYUP | WM_SYSKEYUP) && l.0 != 0 {
        let event = &*(l.0 as *const KBDLLHOOKSTRUCT);
        if event.vkCode == VK_CAPITAL.0 as u32 && !event.flags.contains(LLKHF_INJECTED) {
            let locked = GetKeyState(VK_CAPITAL.0 as i32) & 1;
            let _ = PostMessageW(DEST.get(), CHANGE, WPARAM(locked as usize), LPARAM(0));
        }
    }
    CallNextHookEx(None, code, w, l)
}
impl Drop for Caps {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWindowsHookEx(self.0);
        }
        DEST.set(HWND::default());
    }
}

// The resident tray needs only a notification to recheck VK_CAPITAL.
// Never retrieve raw input payloads or poll while idle.
#[cfg(feature = "candidate")]
#[derive(Default)]
pub(super) struct Indicator(Option<bool>);
#[cfg(feature = "candidate")]
impl Indicator {
    pub(super) unsafe fn enable(&mut self, hwnd: HWND, on: bool) {
        use windows::Win32::UI::Input::{
            RegisterRawInputDevices, RAWINPUTDEVICE, RIDEV_INPUTSINK, RIDEV_REMOVE,
        };
        if self.0.is_some() == on {
            return;
        }
        let registration = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 6,
            dwFlags: if on { RIDEV_INPUTSINK } else { RIDEV_REMOVE },
            hwndTarget: if on { hwnd } else { HWND::default() },
        };
        if RegisterRawInputDevices(&[registration], size_of::<RAWINPUTDEVICE>() as u32).is_ok() {
            self.0 = on.then(|| GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0);
        } else {
            eprintln!("Caps Lock indicator registration failed")
        }
    }
    pub(super) unsafe fn changed(&mut self) -> Option<bool> {
        let last = self.0.as_mut()?;
        let now = GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0;
        (std::mem::replace(last, now) != now).then_some(now)
    }
}
#[cfg(feature = "candidate")]
impl Drop for Indicator {
    fn drop(&mut self) {
        unsafe { self.enable(HWND::default(), false) }
    }
}

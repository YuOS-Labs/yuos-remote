//! While the session window is in front, the key combinations Windows keeps
//! for itself (the Windows key, Alt+Tab, Alt+Esc, Ctrl+Esc) go to the remote
//! desktop instead, as in Windows App.

use std::cell::RefCell;
use std::collections::BTreeSet;

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_RWIN, VK_TAB};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetMessageW, SetWindowsHookExW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN,
    LLKHF_EXTENDED, WH_KEYBOARD_LL, WM_KEYDOWN, WM_SYSKEYDOWN,
};

/// Keys whose press was withheld from Windows and has not been handed back.
#[derive(Default)]
pub(crate) struct Taken {
    keys: BTreeSet<u16>,
}

impl Taken {
    /// Return true to forward this event to the remote desktop and suppress it locally.
    pub(crate) fn takes(&mut self, key: u16, pressed: bool, wanted: bool, held_locally: bool) -> bool {
        // The hook can miss events while the screen is locked. If Windows
        // saw a press, our record is stale and Windows needs the release.
        if held_locally {
            self.keys.remove(&key);
            return false;
        }
        if !pressed {
            return self.keys.remove(&key);
        }
        if wanted {
            self.keys.insert(key);
        } else {
            self.keys.remove(&key);
        }
        wanted
    }
}

thread_local! {
    static TARGET: RefCell<Option<(isize, Box<dyn Fn(u16, bool)>)>> = const { RefCell::new(None) };
    static TAKEN: RefCell<Taken> = RefCell::new(Taken::default());
}

/// Capture for the window `hwnd`; `send` gets each key's scancode and whether
/// it is pressed. The hook has a thread of its own so the system's keyboard
/// never waits on the window drawing.
pub fn install(hwnd: isize, send: impl Fn(u16, bool) + Send + 'static) {
    std::thread::spawn(move || unsafe {
        TARGET.with(|target| *target.borrow_mut() = Some((hwnd, Box::new(send))));
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), GetModuleHandleW(std::ptr::null()), 0);
        let mut message = std::mem::zeroed();
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {}
    });
}

unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let key = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        let vk = key.vkCode as u16;
        if matches!(vk, VK_LWIN | VK_RWIN | VK_TAB | VK_ESCAPE) {
            let pressed = matches!(wparam as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let alt = key.flags & LLKHF_ALTDOWN != 0;
            let ctrl = vk == VK_ESCAPE && unsafe { GetAsyncKeyState(i32::from(VK_CONTROL)) } < 0;
            let shortcut = vk == VK_LWIN || vk == VK_RWIN || (vk == VK_TAB && alt) || (vk == VK_ESCAPE && (alt || ctrl));
            let foreground = unsafe { GetForegroundWindow() } as isize;
            // The low-level hook runs before Windows updates the asynchronous key state.
            let held_locally = unsafe { GetAsyncKeyState(i32::from(vk)) } < 0;
            let sent = TARGET.with(|target| match &*target.borrow() {
                Some((hwnd, send)) => {
                    let wanted = shortcut && *hwnd == foreground;
                    if !TAKEN.with(|taken| taken.borrow_mut().takes(vk, pressed, wanted, held_locally)) {
                        return false;
                    }
                    let extended = if key.flags & LLKHF_EXTENDED != 0 { 0xE000 } else { 0 };
                    send(key.scanCode as u16 | extended, pressed);
                    true
                }
                _ => false,
            });
            if sent {
                return 1;
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

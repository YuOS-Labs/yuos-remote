//! While the session window is in front, the key combinations Windows keeps
//! for itself (the Windows key, Alt+Tab, Alt+Esc, Ctrl+Esc) go to the remote
//! desktop instead, as in Windows App.

use std::cell::RefCell;

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_RWIN, VK_TAB};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetMessageW, SetWindowsHookExW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN,
    LLKHF_EXTENDED, WH_KEYBOARD_LL, WM_KEYDOWN, WM_SYSKEYDOWN,
};

thread_local! {
    static TARGET: RefCell<Option<(isize, Box<dyn Fn(u16, bool)>)>> = const { RefCell::new(None) };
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
        let alt = key.flags & LLKHF_ALTDOWN != 0;
        let ctrl = unsafe { GetAsyncKeyState(i32::from(VK_CONTROL)) } < 0;
        if vk == VK_LWIN || vk == VK_RWIN || (vk == VK_TAB && alt) || (vk == VK_ESCAPE && (alt || ctrl)) {
            let foreground = unsafe { GetForegroundWindow() } as isize;
            let sent = TARGET.with(|target| match &*target.borrow() {
                Some((hwnd, send)) if *hwnd == foreground => {
                    let extended = if key.flags & LLKHF_EXTENDED != 0 { 0xE000 } else { 0 };
                    send(key.scanCode as u16 | extended, matches!(wparam as u32, WM_KEYDOWN | WM_SYSKEYDOWN));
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

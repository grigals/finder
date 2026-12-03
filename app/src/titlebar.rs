//! Keeps the title bar in the program's own colours.
//!
//! Windows gives a new window the system's light or dark title bar, and the window library puts that back
//! whenever any system setting changes. So it is set before the window is first shown, and again after anything
//! that could have changed it.
use crate::keys;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{
    DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_CAPTION_COLOR, DWMWA_COLOR_DEFAULT,
    DWMWA_SYSTEMBACKDROP_TYPE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows_sys::Win32::UI::Controls::MARGINS;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[repr(C)]
pub struct CompositionData {
    pub attribute: u32,
    pub data: *mut std::ffi::c_void,
    pub size: usize,
}

#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "system" {
    pub fn SetWindowCompositionAttribute(hwnd: HWND, data: *mut CompositionData) -> i32;
}

static HWND_: AtomicIsize = AtomicIsize::new(0);
static OLD: AtomicIsize = AtomicIsize::new(0);
static DARK: AtomicBool = AtomicBool::new(false);
static GLASS: AtomicBool = AtomicBool::new(false);
static FIXED: AtomicBool = AtomicBool::new(false);
static KNOWN: AtomicBool = AtomicBool::new(false);

/// Call on the window's own thread, once.
pub fn attach(hwnd: isize) {
    if HWND_.swap(hwnd, SeqCst) != 0 {
        return;
    }
    unsafe {
        OLD.store(GetWindowLongPtrW(hwnd as HWND, GWLP_WNDPROC), SeqCst);
        SetWindowLongPtrW(hwnd as HWND, GWLP_WNDPROC, proc as *const () as isize);
    }
}

/// `fixed`: chosen in the program rather than following Windows.
pub fn set(dark: bool, fixed: bool) {
    FIXED.store(fixed, SeqCst);
    let same = DARK.swap(dark, SeqCst) == dark;
    if KNOWN.swap(true, SeqCst) && same {
        return;
    }
    apply();
    repaint();
}

fn apply() {
    let h = HWND_.load(SeqCst) as HWND;
    if h.is_null() || !KNOWN.load(SeqCst) {
        return;
    }
    let mut on = DARK.load(SeqCst) as i32;
    unsafe {
        let mut d = CompositionData {
            attribute: 26,
            data: (&raw mut on).cast(),
            size: 4,
        };
        SetWindowCompositionAttribute(h, &mut d);
        DwmSetWindowAttribute(h, 20, (&raw const on).cast(), 4);
        // Dark glass takes on too much of what is behind the title bar; light keeps Windows' own.
        let caption: u32 = if on != 0 && GLASS.load(SeqCst) {
            0x0020_2020
        } else {
            DWMWA_COLOR_DEFAULT
        };
        DwmSetWindowAttribute(h, DWMWA_CAPTION_COLOR as _, (&raw const caption).cast(), 4);
    }
}

/// Asks Windows to show what is behind the window, blurred; false where it can't. Solid again while the window
/// isn't the active one, like other glass windows.
pub fn glass(on: bool) -> bool {
    let h = HWND_.load(SeqCst) as HWND;
    if h.is_null() {
        return false;
    }
    let edge = if on { -1 } else { 0 };
    let m = MARGINS {
        cxLeftWidth: edge,
        cxRightWidth: edge,
        cyTopHeight: edge,
        cyBottomHeight: edge,
    };
    let kind = if on {
        DWMSBT_TRANSIENTWINDOW
    } else {
        DWMSBT_NONE
    };
    unsafe {
        let set = DwmSetWindowAttribute(
            h,
            DWMWA_SYSTEMBACKDROP_TYPE as _,
            (&raw const kind).cast(),
            4,
        ) >= 0;
        let on = set && DwmExtendFrameIntoClientArea(h, &m) >= 0 && on;
        GLASS.store(on, SeqCst);
        apply();
        on
    }
}

fn repaint() {
    let h = HWND_.load(SeqCst) as HWND;
    if h.is_null() {
        return;
    }
    unsafe {
        // Text and background are recoloured together only when the active state is drawn afresh.
        let active = GetForegroundWindow() == h;
        SendMessageW(h, WM_NCACTIVATE, !active as usize, 0);
        SendMessageW(h, WM_NCACTIVATE, active as usize, 0);
        SetWindowPos(
            h,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // The library's only answer to this is to switch the title bar to Windows' own theme.
    if m == WM_SETTINGCHANGE && FIXED.load(SeqCst) {
        return unsafe { DefWindowProcW(h, m, w, l) };
    }
    if keys::CAPTURE.load(SeqCst) {
        match m {
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                keys::catch(w as u32);
                return 0;
            }
            // Alt and Space would open the window's menu.
            WM_SYSCOMMAND if w & 0xfff0 == SC_KEYMENU as usize => return 0,
            WM_CHAR | WM_SYSCHAR => return 0,
            _ => {}
        }
    }
    let old: WNDPROC = unsafe { std::mem::transmute(OLD.load(SeqCst)) };
    let r = unsafe { CallWindowProcW(old, h, m, w, l) };
    if matches!(m, WM_SHOWWINDOW | WM_ACTIVATE) {
        apply();
    }
    r
}

//! Keeps the window's edge and glass in the program's own colours. The title bar itself is drawn in `theme`.
//!
//! Windows gives a new window the system's light or dark look, and the window library puts that back whenever any
//! system setting changes. So it is set before the window is first shown, and again after anything that could have
//! changed it.
use crate::keys;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWMSBT_NONE, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmExtendFrameIntoClientArea,
    DwmSetWindowAttribute,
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
static ROUND: AtomicBool = AtomicBool::new(false);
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
    icons(hwnd);
}

/// Gives the window the program file's own icons, each drawn for its size. The window library's one picture, scaled
/// down by Windows, looks blurred in the taskbar and Alt+Tab.
fn icons(hwnd: isize) {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    let sizes = [
        (ICON_BIG, SM_CXICON, SM_CYICON),
        (ICON_SMALL, SM_CXSMICON, SM_CYSMICON),
    ];
    for (which, x, y) in sizes {
        unsafe {
            // Shared by Windows, so it is never freed.
            let icon = LoadImageW(
                GetModuleHandleW(std::ptr::null()),
                std::ptr::without_provenance(1),
                IMAGE_ICON,
                GetSystemMetrics(x),
                GetSystemMetrics(y),
                LR_SHARED,
            );
            if !icon.is_null() {
                SendMessageW(hwnd as HWND, WM_SETICON, which as WPARAM, icon as LPARAM);
            }
        }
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
        let corner = DWMWCP_ROUND;
        let round = DwmSetWindowAttribute(
            h,
            DWMWA_WINDOW_CORNER_PREFERENCE as _,
            (&raw const corner).cast(),
            4,
        ) >= 0;
        ROUND.store(round, SeqCst);
    }
}

/// Asks Windows for this kind of glass behind the window (`DWMSBT_*`); false where it can't, or for none. Solid
/// again while the window isn't the active one, like other glass windows.
pub fn glass(kind: DWM_SYSTEMBACKDROP_TYPE) -> bool {
    let on = kind != DWMSBT_NONE;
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
    unsafe {
        let set = DwmSetWindowAttribute(
            h,
            DWMWA_SYSTEMBACKDROP_TYPE as _,
            (&raw const kind).cast(),
            4,
        ) >= 0;
        set && DwmExtendFrameIntoClientArea(h, &m) >= 0 && on
    }
}

/// Whether Windows rounds the window's corners.
pub fn round() -> bool {
    ROUND.load(SeqCst)
}

/// Without this Windows draws its own caption buttons into the glass. The window library puts the style back now and
/// then, so call it in every frame.
pub fn tidy() {
    let h = HWND_.load(SeqCst) as HWND;
    if h.is_null() {
        return;
    }
    unsafe {
        let style = GetWindowLongPtrW(h, GWL_STYLE);
        if style & WS_SYSMENU as isize == 0 {
            return;
        }
        SetWindowLongPtrW(h, GWL_STYLE, style & !(WS_SYSMENU as isize));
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

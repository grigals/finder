//! Notification-area icon, global hotkey and "only one copy at a time".
use crate::keys::Hotkey;
use crate::popup;
use crate::walk::wide;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::SeqCst};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    CreateMutexW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

// Named as in Swiftfind, the earlier name, so a new copy or its setup finds an older one that runs and closes it.
const CLASS: &str = "SwiftfindHelperWindow";
const M_TRAY: u32 = WM_APP + 1;
const M_SHOW: u32 = WM_APP + 2;
const M_APPLY: u32 = WM_APP + 3;
const M_QUIT: u32 = WM_APP + 4;
const M_QUICK: u32 = WM_APP + 5;

static MAIN: AtomicIsize = AtomicIsize::new(0);
static HELPER: AtomicIsize = AtomicIsize::new(0);
static ICON: AtomicBool = AtomicBool::new(false);
static HOTKEY: AtomicBool = AtomicBool::new(false);
static QUICK: AtomicU32 = AtomicU32::new(0);
static QUICK_KEY: AtomicU32 = AtomicU32::new(0);
/// How high the screen is that the quick search was opened on.
pub static QUICK_ROOM: AtomicU32 = AtomicU32::new(0);
static QUICK_HWND: AtomicIsize = AtomicIsize::new(0);
/// Another program already has the quick search's keys.
pub static QUICK_TAKEN: AtomicBool = AtomicBool::new(false);
/// The quick search has just been opened.
pub static QUICK_SHOWN: AtomicBool = AtomicBool::new(false);
pub static EXIT: AtomicBool = AtomicBool::new(false);
/// The main window has been asked for since the start.
pub static WANTED: AtomicBool = AtomicBool::new(false);
pub static SHOWN: AtomicBool = AtomicBool::new(false);
static CTX: std::sync::OnceLock<eframe::egui::Context> = std::sync::OnceLock::new();

/// True if this is the only copy; otherwise the running one was asked to show itself.
pub fn claim(replace: bool, quiet: bool) -> bool {
    unsafe {
        for _ in 0..50 {
            let h = CreateMutexW(
                std::ptr::null(),
                0,
                wide("SwiftfindSingleInstance").as_ptr(),
            );
            if !h.is_null() && GetLastError() != ERROR_ALREADY_EXISTS {
                return true; // kept until the process ends
            }
            if !h.is_null() {
                CloseHandle(h);
            }
            let w = FindWindowW(wide(CLASS).as_ptr(), std::ptr::null());
            if !replace {
                if !w.is_null() && !quiet {
                    let mut pid = 0;
                    GetWindowThreadProcessId(w, &mut pid);
                    AllowSetForegroundWindow(pid);
                    PostMessageW(w, M_SHOW, 0, 0);
                }
                return false;
            }
            if !w.is_null() {
                PostMessageW(w, M_QUIT, 0, 0);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        true
    }
}

/// Closes the running copy, if there is one, and waits for it.
pub fn quit_other() {
    // A copy that has only just started holds the mutex before its window exists, so it is waited for a little.
    let mut starting = 0;
    for k in 0..100 {
        unsafe {
            let w = FindWindowW(wide(CLASS).as_ptr(), std::ptr::null());
            if w.is_null() {
                let m = OpenMutexW(
                    SYNCHRONIZATION_SYNCHRONIZE,
                    0,
                    wide("SwiftfindSingleInstance").as_ptr(),
                );
                if m.is_null() || starting >= 100 {
                    return;
                }
                CloseHandle(m);
                starting += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
                continue;
            }
            if k % 20 == 0 {
                PostMessageW(w, M_QUIT, 0, 0);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Whether another copy with an icon of its own is there.
pub fn other_runs() -> bool {
    unsafe { !FindWindowW(wide(CLASS).as_ptr(), std::ptr::null()).is_null() }
}

pub fn start(ctx: eframe::egui::Context) {
    let _ = CTX.set(ctx);
    std::thread::spawn(|| unsafe {
        let class = wide(CLASS);
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(proc);
        wc.hInstance = GetModuleHandleW(std::ptr::null());
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        let h = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            wc.hInstance,
            std::ptr::null(),
        );
        HELPER.store(h as isize, SeqCst);
        PostMessageW(h, M_APPLY, 0, 0);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    });
}

pub fn set_main(hwnd: isize) {
    MAIN.store(hwnd, SeqCst);
}

pub fn configure(icon: bool, hotkey: bool, quick: Hotkey) {
    ICON.store(icon, SeqCst);
    QUICK.store(quick.mods, SeqCst);
    QUICK_KEY.store(quick.vk, SeqCst);
    HOTKEY.store(hotkey, SeqCst);
    post(M_APPLY);
}

/// Opens the quick search, as its keys do.
pub fn ask_quick() {
    post(M_QUICK);
}

fn post(m: u32) {
    let h = HELPER.load(SeqCst);
    if h != 0 {
        unsafe { PostMessageW(h as HWND, m, 0, 0) };
    }
}

/// Takes the icon away before the program ends.
pub fn stop() {
    ICON.store(false, SeqCst);
    HOTKEY.store(false, SeqCst);
    QUICK_KEY.store(0, SeqCst);
    let h = HELPER.load(SeqCst);
    if h != 0 {
        unsafe {
            SendMessageTimeoutW(
                h as HWND,
                M_APPLY,
                0,
                0,
                SMTO_ABORTIFHUNG,
                500,
                std::ptr::null_mut(),
            )
        };
    }
}

/// The main window is out of sight in the background.
pub fn is_hidden() -> bool {
    let h = MAIN.load(SeqCst);
    h != 0 && unsafe { IsWindowVisible(h as HWND) } == 0
}

/// Keeps a window from appearing although Windows counts it as shown.
pub fn cloak(h: isize, on: bool) {
    let v = on as i32;
    unsafe { DwmSetWindowAttribute(h as HWND, DWMWA_CLOAK as _, (&raw const v).cast(), 4) };
}

pub fn hide() {
    let h = MAIN.load(SeqCst);
    if h != 0 {
        unsafe { ShowWindow(h as HWND, SW_HIDE) };
    }
}

pub fn show() {
    WANTED.store(true, SeqCst);
    let h = MAIN.load(SeqCst) as HWND;
    if !h.is_null() {
        cloak(h as isize, false);
        unsafe {
            ShowWindow(
                h,
                if IsIconic(h) != 0 {
                    SW_RESTORE
                } else {
                    SW_SHOW
                },
            );
            SetForegroundWindow(h);
        }
    }
    SHOWN.store(true, SeqCst);
    repaint();
}

/// The quick search's window, once it exists.
pub fn quick_window() -> isize {
    let h = QUICK_HWND.load(SeqCst);
    if h != 0 {
        return h;
    }
    unsafe {
        let h = FindWindowW(std::ptr::null(), wide(popup::TITLE).as_ptr());
        let mut pid = 0;
        if h.is_null() || GetWindowThreadProcessId(h, &mut pid) == 0 || pid != std::process::id() {
            return 0;
        }
        QUICK_HWND.store(h as isize, SeqCst);
        h as isize
    }
}

pub fn hide_quick() {
    let h = quick_window();
    if h != 0 {
        unsafe { ShowWindow(h as HWND, SW_HIDE) };
    }
}

pub fn show_quick() {
    let h = quick_window() as HWND;
    if h.is_null() {
        return;
    }
    unsafe {
        if IsWindowVisible(h) != 0 {
            hide_quick();
            return;
        }
        // On the screen the pointer is on, a quarter down.
        let mut p = POINT { x: 0, y: 0 };
        GetCursorPos(&mut p);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = size_of_val(&mi) as u32;
        let mut r: RECT = std::mem::zeroed();
        // Twice, because moving to a screen of another scale changes the size.
        for _ in 0..2 {
            if GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), &mut mi) != 0
                && GetWindowRect(h, &mut r) != 0
            {
                let a = mi.rcWork;
                QUICK_ROOM.store((a.bottom - a.top).max(0) as u32, SeqCst);
                let x = a.left + (a.right - a.left - (r.right - r.left)) / 2;
                let y = a.top + (a.bottom - a.top) / 4;
                SetWindowPos(h, HWND_TOPMOST, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
        QUICK_SHOWN.store(true, SeqCst);
        ShowWindow(h, SW_SHOW);
        SetForegroundWindow(h);
    }
    if let Some(c) = CTX.get() {
        c.request_repaint_of(popup::id());
    }
}

fn repaint() {
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
}

fn exit() {
    EXIT.store(true, SeqCst);
    // A hidden window draws nothing, so bring it back for the moment it takes to close.
    let h = MAIN.load(SeqCst) as HWND;
    if !h.is_null() {
        unsafe {
            ShowWindow(h, SW_SHOWNOACTIVATE);
            PostMessageW(h, WM_CLOSE, 0, 0);
        }
    }
    repaint();
}

/// The program file's own icon, in the size the notification area has. Shared by Windows, so it isn't freed.
fn small_icon() -> HICON {
    unsafe {
        LoadImageW(
            GetModuleHandleW(std::ptr::null()),
            std::ptr::without_provenance(1),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_SHARED,
        )
        .cast()
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            M_APPLY => {
                let mut d: NOTIFYICONDATAW = std::mem::zeroed();
                d.cbSize = size_of_val(&d) as u32;
                d.hWnd = h;
                d.uID = 1;
                if ICON.load(SeqCst) {
                    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
                    d.uCallbackMessage = M_TRAY;
                    d.hIcon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
                    let i = small_icon();
                    if !i.is_null() {
                        d.hIcon = i;
                    }
                    for (k, c) in "Finder".encode_utf16().enumerate() {
                        d.szTip[k] = c;
                    }
                    if Shell_NotifyIconW(NIM_MODIFY, &d) == 0 {
                        Shell_NotifyIconW(NIM_ADD, &d);
                    }
                } else {
                    Shell_NotifyIconW(NIM_DELETE, &d);
                }
                UnregisterHotKey(h, 1);
                if HOTKEY.load(SeqCst) {
                    RegisterHotKey(h, 1, MOD_WIN | MOD_ALT | MOD_NOREPEAT, VK_SPACE as u32);
                }
                UnregisterHotKey(h, 2);
                let (keys, vk) = (QUICK.load(SeqCst), QUICK_KEY.load(SeqCst));
                let taken = vk != 0 && RegisterHotKey(h, 2, keys | MOD_NOREPEAT, vk) == 0;
                QUICK_TAKEN.store(taken, SeqCst);
                repaint();
                0
            }
            M_QUICK => {
                show_quick();
                0
            }
            WM_HOTKEY if w == 2 => {
                show_quick();
                0
            }
            WM_HOTKEY | M_SHOW => {
                show();
                0
            }
            M_QUIT => {
                exit();
                0
            }
            M_TRAY => {
                match l as u32 {
                    WM_LBUTTONUP => show(),
                    WM_RBUTTONUP => {
                        let menu = CreatePopupMenu();
                        AppendMenuW(menu, MF_STRING, 1, wide("Open Finder").as_ptr());
                        AppendMenuW(menu, MF_STRING, 3, wide("Glance").as_ptr());
                        AppendMenuW(menu, MF_STRING, 2, wide("Exit").as_ptr());
                        let mut p = POINT { x: 0, y: 0 };
                        GetCursorPos(&mut p);
                        SetForegroundWindow(h);
                        let c = TrackPopupMenu(
                            menu,
                            TPM_RETURNCMD | TPM_RIGHTBUTTON,
                            p.x,
                            p.y,
                            0,
                            h,
                            std::ptr::null(),
                        );
                        DestroyMenu(menu);
                        match c {
                            1 => show(),
                            3 => show_quick(),
                            2 => exit(),
                            _ => {}
                        }
                    }
                    _ => {}
                }
                0
            }
            _ => DefWindowProcW(h, m, w, l),
        }
    }
}

//! Notices drives that come and go, and lets go of them when Windows wants to eject them.
use crate::walk::{Handle, wide};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};
use std::sync::{Arc, Once, Weak};
use std::time::Duration;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::IO::CancelIoEx;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

struct Entry {
    note: isize,
    handle: Weak<Handle>,
    stop: Arc<AtomicBool>,
}

type Listener = Box<dyn Fn() + Send>;
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static ENTRIES: Mutex<Vec<Entry>> = Mutex::new(vec![]);
static LISTENERS: Mutex<Vec<Listener>> = Mutex::new(vec![]);

/// Calls `f` after a drive came or went.
pub fn listen(f: impl Fn() + Send + 'static) {
    LISTENERS.lock().push(Box::new(f));
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            let class = wide("SwiftfindDriveWindow");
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
            WINDOW.store(h as isize, SeqCst);
            let _ = tx.send(());
            let mut m: MSG = std::mem::zeroed();
            while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
                DispatchMessageW(&m);
            }
        });
        let _ = rx.recv_timeout(Duration::from_secs(5));
    });
}

/// An open folder must not keep its drive from being ejected: the handle is given up when Windows asks.
pub fn release_on_eject(h: &Arc<Handle>, stop: &Arc<AtomicBool>) {
    let w = WINDOW.load(SeqCst);
    if w == 0 {
        return;
    }
    let f = DEV_BROADCAST_HANDLE {
        dbch_size: size_of::<DEV_BROADCAST_HANDLE>() as u32,
        dbch_devicetype: DBT_DEVTYP_HANDLE,
        dbch_handle: h.0,
        ..Default::default()
    };
    let n = unsafe {
        RegisterDeviceNotificationW(
            w as HANDLE,
            (&raw const f).cast(),
            DEVICE_NOTIFY_WINDOW_HANDLE,
        )
    };
    if n.is_null() {
        return;
    }
    let mut e = ENTRIES.lock();
    e.retain(|e| {
        let used = e.handle.strong_count() > 0;
        if !used {
            unsafe { UnregisterDeviceNotification(e.note as _) };
        }
        used
    });
    e.push(Entry {
        note: n as isize,
        handle: Arc::downgrade(h),
        stop: stop.clone(),
    });
}

/// Ends a blocked wait for changes; the thread then closes the handle.
pub fn release(h: &Weak<Handle>, stop: &AtomicBool) {
    stop.store(true, SeqCst);
    if let Some(h) = h.upgrade() {
        unsafe { CancelIoEx(h.0, std::ptr::null()) };
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_TIMER {
        unsafe { KillTimer(h, 1) };
        LISTENERS.lock().iter().for_each(|f| f());
        return 0;
    }
    if m != WM_DEVICECHANGE {
        return unsafe { DefWindowProcW(h, m, w, l) };
    }
    let event = w as u32;
    // A moment later, when the drive can be read or is really gone.
    let soon = || unsafe { SetTimer(h, 1, 1000, None) };
    match event {
        DBT_DEVICEQUERYREMOVE | DBT_DEVICEREMOVECOMPLETE if l != 0 => {
            let kind = unsafe { (*(l as *const DEV_BROADCAST_HDR)).dbch_devicetype };
            if kind == DBT_DEVTYP_HANDLE {
                let note =
                    unsafe { (*(l as *const DEV_BROADCAST_HANDLE)).dbch_hdevnotify } as isize;
                let found: Vec<_> = ENTRIES
                    .lock()
                    .iter()
                    .filter(|e| e.note == note)
                    .map(|e| (e.handle.clone(), e.stop.clone()))
                    .collect();
                for (weak, stop) in found {
                    for _ in 0..100 {
                        if weak.strong_count() == 0 {
                            break;
                        }
                        release(&weak, &stop);
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
            }
            if event == DBT_DEVICEREMOVECOMPLETE {
                soon();
            }
        }
        DBT_DEVICEARRIVAL | DBT_DEVICEQUERYREMOVEFAILED => {
            soon();
        }
        _ => {}
    }
    1
}

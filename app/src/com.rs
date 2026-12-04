//! The few shell objects this program uses: dragging files out, thumbnails and shortcuts.
use crate::apps::{App, FOLDER};
use crate::shell::{Icon, bitmap_pixels, safe_path};
use crate::walk::wide;
use std::ffi::c_void;
use windows_sys::Win32::Foundation::{HWND, SIZE};
use windows_sys::Win32::Graphics::Gdi::{DeleteObject, HBITMAP};
use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows_sys::Win32::System::Ole::{
    DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, OleInitialize,
};
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::core::GUID;

/// A COM object, let go of at the end.
pub struct Object(pub *mut c_void);

impl Drop for Object {
    fn drop(&mut self) {
        unsafe {
            let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                std::mem::transmute(self.method(2));
            release(self.0);
        }
    }
}

impl Object {
    /// The object's `n`th method.
    pub unsafe fn method(&self, n: usize) -> *const c_void {
        unsafe { *(*self.0.cast::<*const *const c_void>()).add(n) }
    }
}

const IID_SHELL_ITEM: GUID = GUID::from_u128(0x43826d1e_e718_42ee_bc55_a1e261c37bfe);
const IID_SHELL_ITEM2: GUID = GUID::from_u128(0x7e9fb0d3_919f_4307_ab2e_9b1860310c93);
const IID_ENUM_SHELL_ITEMS: GUID = GUID::from_u128(0x70629033_e363_4a28_a567_0db78006e6d7);
const BHID_ENUM_ITEMS: GUID = GUID::from_u128(0x94f60519_2850_4924_aa5a_d15e84868039);
const IID_DATA_OBJECT: GUID = GUID::from_u128(0x0000010e_0000_0000_c000_000000000046);
const IID_IMAGE_FACTORY: GUID = GUID::from_u128(0xbcc18b79_ba16_442f_80c4_8a59c30c463b);
const CLSID_SHELL_LINK: GUID = GUID::from_u128(0x00021401_0000_0000_c000_000000000046);
const IID_SHELL_LINK: GUID = GUID::from_u128(0x000214f9_0000_0000_c000_000000000046);
const IID_PERSIST_FILE: GUID = GUID::from_u128(0x0000010b_0000_0000_c000_000000000046);

/// Lets the person drop files elsewhere; returns when they let go. Call on the window's thread.
pub fn drag_out(hwnd: isize, paths: &[String]) {
    unsafe {
        OleInitialize(std::ptr::null());
        let mut ids: Vec<*const ITEMIDLIST> = vec![];
        for p in paths.iter().filter(|p| safe_path(p)) {
            let mut id = std::ptr::null_mut();
            if SHParseDisplayName(
                wide(p).as_ptr(),
                std::ptr::null_mut(),
                &mut id,
                0,
                std::ptr::null_mut(),
            ) >= 0
                && !id.is_null()
            {
                ids.push(id);
            }
        }
        let mut data = std::ptr::null_mut();
        if !ids.is_empty()
            && SHCreateDataObject(
                std::ptr::null(),
                ids.len() as u32,
                ids.as_ptr(),
                std::ptr::null_mut(),
                &IID_DATA_OBJECT,
                &mut data,
            ) >= 0
            && !data.is_null()
        {
            let data = Object(data);
            let mut effect = 0;
            SHDoDragDrop(
                hwnd as HWND,
                data.0,
                std::ptr::null_mut(),
                DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK,
                &mut effect,
            );
        }
        for id in ids {
            ILFree(id);
        }
    }
}

/// Windows' own picture of what is in a file, or its icon. The thread must have COM started.
pub fn thumbnail(path: &str, side: i32) -> Option<Icon> {
    if safe_path(path) {
        picture(path, side, 0)
    } else {
        None
    }
}

/// The icon of an item of `apps::FOLDER`. The thread must have COM started.
pub fn app_icon(item: &str, side: i32) -> Option<Icon> {
    let mut i = picture(item, side, SIIGBF_ICONONLY)?;
    // Icons are kept with their colours as they are, not multiplied by how opaque they are.
    for p in i.rgba.chunks_mut(4) {
        let a = p[3] as u32;
        for c in &mut p[..3] {
            if let Some(v) = (*c as u32 * 255).checked_div(a) {
                *c = v.min(255) as u8;
            }
        }
    }
    Some(i)
}

/// A shell item by its name, as the interface asked for.
pub fn item(name: &str, iid: &GUID) -> Option<Object> {
    let mut o = std::ptr::null_mut();
    let r = unsafe {
        SHCreateItemFromParsingName(wide(name).as_ptr(), std::ptr::null_mut(), iid, &mut o)
    };
    (r >= 0 && !o.is_null()).then(|| Object(o))
}

fn picture(name: &str, side: i32, flags: i32) -> Option<Icon> {
    let o = item(name, &IID_IMAGE_FACTORY)?;
    unsafe {
        let get: unsafe extern "system" fn(*mut c_void, SIZE, i32, *mut HBITMAP) -> i32 =
            std::mem::transmute(o.method(3));
        let mut b: HBITMAP = std::ptr::null_mut();
        if get(o.0, SIZE { cx: side, cy: side }, flags, &mut b) < 0 || b.is_null() {
            return None;
        }
        let out = bitmap_pixels(b);
        DeleteObject(b as _);
        out
    }
}

/// Text that Windows handed over, and freed again.
pub unsafe fn taken(p: *mut u16) -> Option<String> {
    if p.is_null() {
        return None;
    }
    unsafe {
        let n = (0..).take_while(|&k| *p.add(k) != 0).count();
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
        CoTaskMemFree(p.cast());
        Some(s)
    }
}

/// Everything in `apps::FOLDER`. The thread must have COM started.
pub fn apps() -> Vec<App> {
    let mut out = vec![];
    let Some(folder) = item(FOLDER.trim_end_matches('\\'), &IID_SHELL_ITEM) else {
        return out;
    };
    unsafe {
        type Bind = unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const GUID,
            *const GUID,
            *mut *mut c_void,
        ) -> i32;
        let bind: Bind = std::mem::transmute(folder.method(3));
        let mut e = std::ptr::null_mut();
        if bind(
            folder.0,
            std::ptr::null_mut(),
            &BHID_ENUM_ITEMS,
            &IID_ENUM_SHELL_ITEMS,
            &mut e,
        ) < 0
            || e.is_null()
        {
            return out;
        }
        let e = Object(e);
        let next: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> i32 =
            std::mem::transmute(e.method(3));
        loop {
            let (mut o, mut n) = (std::ptr::null_mut(), 0);
            if next(e.0, 1, &mut o, &mut n) != 0 || o.is_null() {
                return out;
            }
            let o = Object(o);
            let display: unsafe extern "system" fn(*mut c_void, i32, *mut *mut u16) -> i32 =
                std::mem::transmute(o.method(5));
            let text = |kind: i32| {
                let mut p = std::ptr::null_mut();
                if display(o.0, kind, &mut p) < 0 {
                    return None;
                }
                taken(p)
            };
            if let (Some(name), Some(id)) =
                (text(SIGDN_NORMALDISPLAY), text(SIGDN_PARENTRELATIVEPARSING))
            {
                let target = target(&o).filter(|t| safe_path(t)).unwrap_or_default();
                out.push(App { name, id, target });
            }
        }
    }
}

/// The program an app's shortcut leads to.
unsafe fn target(o: &Object) -> Option<String> {
    #[repr(C)]
    struct Key(GUID, u32);
    const TARGET: Key = Key(GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25), 2);
    unsafe {
        let query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
            std::mem::transmute(o.method(0));
        let mut i = std::ptr::null_mut();
        if query(o.0, &IID_SHELL_ITEM2, &mut i) < 0 || i.is_null() {
            return None;
        }
        let i = Object(i);
        let get: unsafe extern "system" fn(*mut c_void, *const Key, *mut *mut u16) -> i32 =
            std::mem::transmute(i.method(17));
        let mut p = std::ptr::null_mut();
        if get(i.0, &TARGET, &mut p) < 0 {
            return None;
        }
        taken(p)
    }
}

/// Makes a shortcut file.
pub fn shortcut(target: &str, file: &str) -> bool {
    unsafe {
        OleInitialize(std::ptr::null());
        let mut l = std::ptr::null_mut();
        if CoCreateInstance(
            &CLSID_SHELL_LINK,
            std::ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_SHELL_LINK,
            &mut l,
        ) < 0
            || l.is_null()
        {
            return false;
        }
        let l = Object(l);
        let set_path: unsafe extern "system" fn(*mut c_void, *const u16) -> i32 =
            std::mem::transmute(l.method(20));
        let query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
            std::mem::transmute(l.method(0));
        let mut f = std::ptr::null_mut();
        if set_path(l.0, wide(target).as_ptr()) < 0
            || query(l.0, &IID_PERSIST_FILE, &mut f) < 0
            || f.is_null()
        {
            return false;
        }
        let f = Object(f);
        let save: unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32 =
            std::mem::transmute(f.method(6));
        save(f.0, wide(file).as_ptr(), 1) >= 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

    #[test]
    fn thumbnails_and_shortcuts() {
        unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        let exe = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let t = thumbnail(&exe, 64).unwrap();
        assert!(t.w > 0 && t.w <= 64 && t.rgba.len() == t.w * t.h * 4);
        assert!(thumbnail("C:\\nothing\\here.png", 64).is_none());
        let f = std::env::temp_dir().join(format!("swiftfind-{}.lnk", std::process::id()));
        assert!(shortcut(&exe, &f.to_string_lossy()));
        assert!(std::fs::metadata(&f).unwrap().len() > 50);
        std::fs::remove_file(f).unwrap();
    }
}

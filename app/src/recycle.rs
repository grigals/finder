//! Moves files to the Recycle Bin, and never deletes them for good.
use crate::com::{Object, item};
use crate::shell::{big_size, safe_path};
use crate::walk::wide;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use windows_sys::Win32::Foundation::{E_ABORT, E_NOINTERFACE, E_POINTER, S_OK};
use windows_sys::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
};
use windows_sys::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows_sys::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::core::GUID;

const CLSID_FILE_OPERATION: GUID = GUID::from_u128(0x3ad05575_8857_4850_9277_11b85bdb8e09);
const IID_FILE_OPERATION: GUID = GUID::from_u128(0x947aab5f_0a5c_4c13_b4d6_4bf7836fc9f8);
const IID_SINK: GUID = GUID::from_u128(0x04b0f1a7_9490_44bc_96e1_4296a31252e2);
const IID_UNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
const IID_SHELL_ITEM: GUID = GUID::from_u128(0x43826d1e_e718_42ee_bc55_a1e261c37bfe);
const DRIVE_FIXED: u32 = 3;

/// One sink stands for all the methods that have nothing to do, which needs a calling convention where the caller
/// clears the arguments away.
const _: () = assert!(cfg!(target_pointer_width = "64"));

/// Told by Windows what it is about to do; refuses anything but the Recycle Bin.
#[repr(C)]
struct Sink {
    table: *const [*const c_void; 19],
    /// Windows was about to delete for good.
    refused: AtomicBool,
    /// The file is in the bin now.
    binned: AtomicBool,
}

unsafe extern "system" fn query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> i32 {
    if out.is_null() || iid.is_null() {
        return E_POINTER;
    }
    let i = unsafe { (*iid).data1 };
    let full = |g: &GUID| unsafe {
        (*iid).data1 == g.data1
            && (*iid).data2 == g.data2
            && (*iid).data3 == g.data3
            && (*iid).data4 == g.data4
    };
    let known = (i == IID_SINK.data1 && full(&IID_SINK)) || full(&IID_UNKNOWN);
    unsafe { *out = if known { this } else { std::ptr::null_mut() } };
    if known { S_OK } else { E_NOINTERFACE }
}
/// The sink outlives the operation it is made for, so nothing is counted.
unsafe extern "system" fn count(_: *mut c_void) -> u32 {
    1
}
unsafe extern "system" fn nothing(_: *mut c_void) -> i32 {
    S_OK
}
unsafe extern "system" fn before(this: *mut c_void, flags: u32, _: *mut c_void) -> i32 {
    let s = unsafe { &*this.cast::<Sink>() };
    if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE as u32 == 0 {
        s.refused.store(true, SeqCst);
        return E_ABORT;
    }
    S_OK
}
unsafe extern "system" fn after(
    this: *mut c_void,
    _: u32,
    _: *mut c_void,
    result: i32,
    new: *mut c_void,
) -> i32 {
    let s = unsafe { &*this.cast::<Sink>() };
    s.binned.store(result >= 0 && !new.is_null(), SeqCst);
    S_OK
}

/// Lets a thread use `recycle`.
pub struct Shell(());

impl Shell {
    pub fn new() -> Shell {
        unsafe { OleInitialize(std::ptr::null()) };
        Shell(())
    }

    /// Moves one file to the Recycle Bin, without asking.
    pub fn recycle(&self, path: &str) -> Result<(), String> {
        // The shell drops dots and spaces at the end, and would take the neighbour.
        if !safe_path(path) || path.split('\\').any(|p| p.ends_with(['.', ' '])) {
            return Err("Windows can't recycle a file with this name".into());
        }
        let f = item(path, &IID_SHELL_ITEM).ok_or("Windows can't find it")?;
        let nothing = nothing as *const c_void;
        let mut table = [nothing; 19];
        table[0] = query as *const c_void;
        table[1] = count as *const c_void;
        table[2] = count as *const c_void;
        table[11] = before as *const c_void;
        table[12] = after as *const c_void;
        let sink = Sink {
            table: &table,
            refused: AtomicBool::new(false),
            binned: AtomicBool::new(false),
        };
        let mut o = std::ptr::null_mut();
        let failed = |r: i32| format!("Windows reported error {r:#x}");
        unsafe {
            let r = CoCreateInstance(
                &CLSID_FILE_OPERATION,
                std::ptr::null_mut(),
                CLSCTX_ALL,
                &IID_FILE_OPERATION,
                &mut o,
            );
            if r < 0 || o.is_null() {
                return Err(failed(r));
            }
            let o = Object(o);
            let set: unsafe extern "system" fn(*mut c_void, u32) -> i32 =
                std::mem::transmute(o.method(5));
            let delete: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> i32 =
                std::mem::transmute(o.method(18));
            let perform: unsafe extern "system" fn(*mut c_void) -> i32 =
                std::mem::transmute(o.method(21));
            // A web page's folder of pictures would otherwise go with it.
            let flags = FOF_ALLOWUNDO
                | FOF_NOCONFIRMATION
                | FOF_NOERRORUI
                | FOF_SILENT
                | FOF_WANTNUKEWARNING
                | FOF_NO_CONNECTED_ELEMENTS
                | FOFX_RECYCLEONDELETE;
            let r = set(o.0, flags);
            if r < 0 {
                return Err(failed(r));
            }
            let r = delete(o.0, f.0, (&raw const sink).cast_mut().cast());
            if r < 0 {
                return Err(failed(r));
            }
            let r = perform(o.0);
            drop(o); // and with it, its use of the sink
            match (sink.binned.load(SeqCst), sink.refused.load(SeqCst)) {
                (true, _) => Ok(()),
                (_, true) => Err("Windows can't move it to the Recycle Bin".into()),
                _ if r < 0 => Err(failed(r)),
                _ => Err("Windows didn't move it; it may be in use or protected".into()),
            }
        }
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        unsafe { OleUninitialize() };
    }
}

fn read_dword(key: HKEY, path: &str, name: &str) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    let r = unsafe {
        RegGetValueW(
            key,
            wide(path).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut v).cast(),
            &mut n,
        )
    };
    (r == 0).then_some(v)
}

/// The volume a path is on, such as `C:\`.
fn volume(path: &str) -> Option<String> {
    let mut b = vec![0u16; 1024];
    let ok =
        unsafe { GetVolumePathNameW(wide(path).as_ptr(), b.as_mut_ptr(), b.len() as u32) } != 0;
    let n = b.iter().position(|c| *c == 0)?;
    ok.then(|| String::from_utf16_lossy(&b[..n]))
}

/// A volume's Recycle Bin: how much fits in all (when known) and how much is in it.
fn bin(volume: &str) -> Result<(Option<u64>, u64), String> {
    let none = || format!("{volume} has no Recycle Bin, so nothing was deleted");
    if unsafe { GetDriveTypeW(wide(volume).as_ptr()) } != DRIVE_FIXED {
        return Err(none());
    }
    const POLICY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Policies\\Explorer";
    let mut off = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .any(|k| read_dword(k, POLICY, "NoRecycleFiles") == Some(1));
    let mut most = None;
    let mut b = [0u16; 64];
    if unsafe { GetVolumeNameForVolumeMountPointW(wide(volume).as_ptr(), b.as_mut_ptr(), 64) } != 0
    {
        let name = String::from_utf16_lossy(&b);
        if let Some(id) = name
            .find('{')
            .and_then(|a| Some(&name[a..=a + name[a..].find('}')?]))
        {
            let key = format!(
                "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\BitBucket\\Volume\\{id}"
            );
            off |= read_dword(HKEY_CURRENT_USER, &key, "NukeOnDelete") == Some(1);
            most = read_dword(HKEY_CURRENT_USER, &key, "MaxCapacity").map(|m| (m as u64) << 20);
        }
    }
    if off {
        return Err(format!(
            "The Recycle Bin of {volume} is turned off, so nothing was deleted"
        ));
    }
    let mut q: SHQUERYRBINFO = unsafe { std::mem::zeroed() };
    q.cbSize = size_of::<SHQUERYRBINFO>() as u32;
    if unsafe { SHQueryRecycleBinW(wide(volume).as_ptr(), &mut q) } < 0 {
        return Err(none());
    }
    Ok((most, (q.i64Size as u64)))
}

/// Whether all of these fit in the Recycle Bins without pushing anything out of them.
pub fn fits<'a>(files: impl Iterator<Item = (&'a str, u64)>) -> Result<(), String> {
    let mut need: BTreeMap<String, u64> = BTreeMap::new();
    // Files in one folder are on one volume.
    let mut known: BTreeMap<&str, String> = BTreeMap::new();
    for (p, size) in files {
        let dir = p.rsplit_once('\\').map_or(p, |x| x.0);
        let v = match known.get(dir) {
            Some(v) => v.clone(),
            None => {
                let v = volume(p).ok_or_else(|| format!("Can't tell which drive {p} is on"))?;
                known.insert(dir, v.clone());
                v
            }
        };
        *need.entry(v).or_default() += size;
    }
    for (v, n) in need {
        let (most, used) = bin(&v)?;
        if let Some(free) = most.map(|m| m.saturating_sub(used))
            && n > free
        {
            return Err(format!(
                "The Recycle Bin of {v} has room for {}, but {} were chosen. Nothing was deleted. Empty the bin, make it larger or choose fewer files.",
                big_size(free),
                big_size(n)
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strange_names_are_refused() {
        let s = Shell::new();
        for p in [
            "C:\\a\\b.txt.",
            "C:\\a \\b.txt",
            "C:\\a\\*",
            "relative.txt",
            "",
        ] {
            assert!(s.recycle(p).is_err(), "{p}");
        }
        assert!(s.recycle("C:\\nothing\\here.txt").is_err());
    }
    #[test]
    fn needs_a_bin() {
        assert!(fits([("\\\\nowhere.invalid\\share\\x", 1)].into_iter()).is_err());
        assert!(fits(std::iter::empty()).is_ok());
    }
    /// Leaves a small file in the Recycle Bin.
    #[test]
    #[ignore]
    fn moves_to_the_bin() {
        let f = std::env::temp_dir().join(format!("swiftfind-bin-{}.htm", std::process::id()));
        let more = f.with_extension("").to_string_lossy().into_owned() + "_files";
        std::fs::write(&f, "a small file").unwrap();
        std::fs::create_dir(&more).unwrap();
        let p = std::fs::canonicalize(&f).unwrap().to_string_lossy()[4..].to_string();
        fits([(p.as_str(), 12)].into_iter()).unwrap();
        Shell::new().recycle(&p).unwrap();
        assert!(!f.exists());
        std::fs::remove_dir(more).unwrap(); // still there
    }
}

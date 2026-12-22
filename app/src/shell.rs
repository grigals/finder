//! Everything asked of Windows: drives, dates, icons, opening, copying, deleting.
use crate::walk::{Handle, long_path, wide};
use std::os::windows::process::CommandExt;
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Globalization::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Ole::{CF_HDROP, CF_UNICODETEXT};
use windows_sys::Win32::System::ProcessStatus::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::Time::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

fn text(b: &[u16]) -> String {
    let n = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    String::from_utf16_lossy(&b[..n])
}

/// Drives built in; `usb` adds memory sticks and cards that are plugged in.
pub fn drives(usb: bool) -> Vec<String> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|k| mask & (1 << k) != 0)
        .map(|k| format!("{}:", (b'A' + k) as char))
        .filter(
            |d| match unsafe { GetDriveTypeW(wide(&format!("{d}\\")).as_ptr()) } {
                3 => true,
                // Card readers have letters even while empty.
                2 => usb && !filesystem(d).is_empty(),
                _ => false,
            },
        )
        .collect()
}

pub fn filesystem(drive: &str) -> String {
    volume(drive).0
}

/// The drive's file system (empty when there is nothing in the drive) and serial number.
pub fn volume(drive: &str) -> (String, u32) {
    let mut fs = [0u16; 32];
    let mut serial = 0;
    unsafe {
        let mut mode = 0;
        // Without this an empty drive could bring up a message box.
        SetThreadErrorMode(SEM_FAILCRITICALERRORS, &mut mode);
        GetVolumeInformationW(
            wide(&format!("{drive}\\")).as_ptr(),
            std::ptr::null_mut(),
            0,
            &mut serial,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            fs.as_mut_ptr(),
            32,
        );
        SetThreadErrorMode(mode, std::ptr::null_mut());
    }
    (text(&fs), serial)
}

/// How much is free on a drive, and how much it holds; `None` for anything but a drive.
pub fn room(drive: &str) -> Option<(u64, u64)> {
    if drive.len() != 2 || !drive.ends_with(':') {
        return None;
    }
    let (mut all, mut free) = (0, 0);
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide(&format!("{drive}\\")).as_ptr(),
            std::ptr::null_mut(),
            &mut all,
            &mut free,
        )
    };
    (ok != 0).then_some((free, all))
}

// ---- starting with Windows ----

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

fn run_command() -> Option<String> {
    Some(format!(
        "\"{}\" --background",
        std::env::current_exe().ok()?.to_string_lossy()
    ))
}

pub fn starts_with_windows() -> bool {
    let mut b = [0u16; 1024];
    let mut n = size_of_val(&b) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(RUN).as_ptr(),
            wide("Finder").as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            b.as_mut_ptr().cast(),
            &mut n,
        )
    };
    r == 0 && run_command().is_some_and(|c| c.to_lowercase() == text(&b).to_lowercase())
}

pub fn start_with_windows(on: bool) -> bool {
    unsafe {
        if !on {
            return matches!(
                RegDeleteKeyValueW(
                    HKEY_CURRENT_USER,
                    wide(RUN).as_ptr(),
                    wide("Finder").as_ptr()
                ),
                ERROR_SUCCESS | ERROR_FILE_NOT_FOUND
            );
        }
        let Some(c) = run_command() else { return false };
        let c = wide(&c);
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            wide(RUN).as_ptr(),
            wide("Finder").as_ptr(),
            REG_SZ,
            c.as_ptr().cast(),
            (c.len() * 2) as u32,
        ) == 0
    }
}

/// Removes a start with Windows set up under another name; true if there was one.
pub fn drop_old_start(name: &str) -> bool {
    // SAFETY: both names end in a nul and outlive the call.
    let r =
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), wide(name).as_ptr()) };
    r == ERROR_SUCCESS
}

pub fn elevated() -> bool {
    static E: OnceLock<bool> = OnceLock::new();
    *E.get_or_init(|| unsafe {
        let mut t = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t) == 0 {
            return false;
        }
        let t = Handle(t);
        let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut n = 0;
        GetTokenInformation(
            t.0,
            TokenElevation,
            (&raw mut e).cast(),
            size_of_val(&e) as u32,
            &mut n,
        ) != 0
            && e.TokenIsElevated != 0
    })
}

/// Quotes one command-line argument so the text can't turn into further arguments.
fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in s.chars().filter(|c| *c != '\0') {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', slashes + 1));
                slashes = 0;
            }
            _ => slashes = 0,
        }
        out.push(c);
    }
    out.extend(std::iter::repeat_n('\\', slashes));
    out.push('"');
    out
}

/// Explorer from the Windows folder itself: a bare name would first be looked for beside this program.
fn explorer() -> Option<std::process::Command> {
    windows_folder().map(|d| std::process::Command::new(format!("{d}\\explorer.exe")))
}

fn windows_folder() -> Option<String> {
    let mut b = [0u16; 300];
    let n = unsafe { GetSystemWindowsDirectoryW(b.as_mut_ptr(), b.len() as u32) } as usize;
    (n > 0 && n < b.len()).then(|| text(&b))
}

/// A program that is part of Windows, by its full path.
pub fn system_program(name: &str) -> Option<String> {
    windows_folder().map(|d| format!("{d}\\System32\\{name}"))
}

/// The last part of a path; a drive, `C:\`, keeps its colon.
pub fn file_name(path: &str) -> &str {
    path.rsplit('\\').find(|p| !p.is_empty()).unwrap_or(path)
}

/// The folder something is in, `C:\` for what is at the top of a drive.
pub fn folder_of(path: &str) -> String {
    match path.rsplit_once('\\') {
        Some((d, _)) if d.ends_with(':') => format!("{d}\\"),
        Some((d, _)) => d.to_string(),
        None => String::new(),
    }
}

/// Whether a path may be handed to the Windows shell. A damaged or foreign drive can hold names with
/// characters the shell would read as wildcards or as the end of the path.
pub fn safe_path(p: &str) -> bool {
    let b = p.as_bytes();
    let drive = b.len() >= 2
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b.len() == 2 || b[2] == b'\\');
    let share = p.starts_with("\\\\") && b.len() > 2 && b[2] != b'\\';
    (drive || share)
        && !p[2..].contains(['*', '?', '"', '<', '>', '|', ':', '/'])
        && !p.chars().any(|c| c < ' ')
        && !p.split('\\').any(|part| part == "." || part == "..")
}

/// Starts this program again with administrator rights; true if Windows agreed.
pub fn restart_elevated(search: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let args = format!("--replace -s {}", quote(search));
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            wide("runas").as_ptr(),
            wide(&exe.to_string_lossy()).as_ptr(),
            wide(&args).as_ptr(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        ) as isize
            > 32
    }
}

pub fn day_first() -> bool {
    static D: OnceLock<bool> = OnceLock::new();
    *D.get_or_init(|| unsafe {
        let mut b = [0u16; 80];
        GetLocaleInfoEx(std::ptr::null(), LOCALE_SSHORTDATE, b.as_mut_ptr(), 80);
        let s = text(&b);
        s.find('d').unwrap_or(0) < s.find('M').unwrap_or(0)
    })
}

pub fn date(unix: u32) -> String {
    if unix == 0 {
        return String::new();
    }
    unsafe {
        let ft = (unix as u64 + 11_644_473_600) * 10_000_000;
        let ft = FILETIME {
            dwLowDateTime: ft as u32,
            dwHighDateTime: (ft >> 32) as u32,
        };
        let (mut utc, mut st): (SYSTEMTIME, SYSTEMTIME) = std::mem::zeroed();
        FileTimeToSystemTime(&ft, &mut utc);
        SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut st);
        let mut d = [0u16; 80];
        let mut t = [0u16; 80];
        GetDateFormatEx(
            std::ptr::null(),
            DATE_SHORTDATE,
            &st,
            std::ptr::null(),
            d.as_mut_ptr(),
            80,
            std::ptr::null(),
        );
        GetTimeFormatEx(
            std::ptr::null(),
            TIME_NOSECONDS,
            &st,
            std::ptr::null(),
            t.as_mut_ptr(),
            80,
        );
        format!("{} {}", text(&d), text(&t))
    }
}

pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn size(n: u64) -> String {
    format!("{} KB", thousands(n.div_ceil(1024)))
}

pub fn big_size(n: u64) -> String {
    const U: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    let (mut v, mut k) = (n as f64, 0);
    while v >= 1024.0 && k < 4 {
        v /= 1024.0;
        k += 1;
    }
    if k == 0 {
        format!("{n} bytes")
    } else {
        format!("{v:.1} {}", U[k])
    }
}

pub fn attributes(a: u32) -> String {
    [
        (1, 'R'),
        (2, 'H'),
        (4, 'S'),
        (0x10, 'D'),
        (0x20, 'A'),
        (0x100, 'T'),
        (0x200, 'P'),
        (0x400, 'L'),
        (0x800, 'C'),
        (0x1000, 'O'),
        (0x2000, 'I'),
        (0x4000, 'E'),
    ]
    .iter()
    .filter(|(m, _)| a & m != 0)
    .map(|(_, c)| *c)
    .collect()
}

pub fn memory() -> u64 {
    unsafe {
        let mut m: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        m.cb = size_of_val(&m) as u32;
        K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m, m.cb);
        m.WorkingSetSize as u64
    }
}

// ---- actions ----

fn execute(verb: Option<&str>, path: &str) -> bool {
    if !safe_path(path) {
        return false;
    }
    let v = verb.map(wide);
    let p = wide(path);
    unsafe {
        let mut e: SHELLEXECUTEINFOW = std::mem::zeroed();
        e.cbSize = size_of_val(&e) as u32;
        e.fMask = SEE_MASK_INVOKEIDLIST;
        e.lpVerb = v.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
        e.lpFile = p.as_ptr();
        e.nShow = SW_SHOWNORMAL;
        ShellExecuteExW(&mut e) != 0
    }
}

pub fn open(path: &str) {
    let path = path.to_string();
    std::thread::spawn(move || {
        if elevated() {
            // Hand it to the desktop, so the file isn't opened with administrator rights.
            explore(&path);
        } else {
            execute(None, &path);
        }
    });
}

/// Opens a web page in the browser; only https.
pub fn open_web(url: &str) {
    if !url.starts_with("https://") {
        return;
    }
    let url = url.to_string();
    std::thread::spawn(move || unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            wide("open").as_ptr(),
            wide(&url).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    });
}

pub fn run_as_admin(path: &str) {
    let path = path.to_string();
    std::thread::spawn(move || execute(Some("runas"), &path));
}

pub fn open_in_folder(path: &str) {
    if let Some(mut c) = explorer().filter(|_| safe_path(path)) {
        let _ = c.raw_arg(format!("/select,\"{path}\"")).spawn();
    }
}

pub fn explore(path: &str) {
    if let Some(mut c) = explorer().filter(|_| safe_path(path)) {
        let _ = c.raw_arg(format!("\"{path}\"")).spawn();
    }
}

/// Like `explore`, for an item of `apps::FOLDER`.
pub fn explore_item(item: &str) {
    let safe = item.starts_with(crate::apps::FOLDER) && !item.contains('"');
    if let Some(mut c) = explorer().filter(|_| safe) {
        let _ = c.raw_arg(format!("\"{item}\"")).spawn();
    }
}

pub fn properties(path: &str) {
    let path = path.to_string();
    std::thread::spawn(move || {
        execute(Some("properties"), &path);
        // The sheet lives in this thread: keep its messages moving.
        unsafe {
            let mut m: MSG = std::mem::zeroed();
            let until = std::time::Instant::now() + std::time::Duration::from_secs(600);
            while std::time::Instant::now() < until {
                while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
        }
    });
}

/// Deletes with Windows' own confirmation; to the recycle bin unless `forever`.
pub fn delete(paths: Vec<String>, forever: bool) {
    // All or nothing: a wildcard in a single name would delete its neighbours too. Whole drives are never deleted.
    if paths.is_empty()
        || !paths
            .iter()
            .all(|p| safe_path(p) && p.trim_end_matches('\\').len() > 2)
    {
        return;
    }
    std::thread::spawn(move || {
        let mut from: Vec<u16> = vec![];
        for p in &paths {
            from.extend(wide(p));
        }
        from.push(0);
        unsafe {
            let mut op: SHFILEOPSTRUCTW = std::mem::zeroed();
            op.wFunc = FO_DELETE;
            op.pFrom = from.as_ptr();
            op.fFlags = if forever {
                0
            } else {
                (FOF_ALLOWUNDO | FOF_WANTNUKEWARNING) as u16
            };
            SHFileOperationW(&mut op);
        }
    });
}

pub fn rename(path: &str, new_name: &str) -> Result<(), String> {
    if new_name.is_empty() || new_name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
        return Err("A file name can't contain \\ / : * ? \" < > |".into());
    }
    if new_name.chars().any(|c| c < ' ') || new_name.ends_with(['.', ' ']) {
        return Err("A file name can't end with a dot or space".into());
    }
    let stem = new_name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let port = |p: &str| {
        stem.strip_prefix(p)
            .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
    };
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || port("COM") || port("LPT") {
        return Err("Windows keeps that name for itself".into());
    }
    let Some((dir, old)) = path.rsplit_once('\\') else {
        return Err("A drive can't be renamed here".into());
    };
    let target = format!("{dir}\\{new_name}");
    // Never overwrite something else.
    if std::fs::symlink_metadata(long_path(&target)).is_ok()
        && old.to_lowercase() != new_name.to_lowercase()
    {
        return Err("Something with that name already exists there".into());
    }
    std::fs::rename(long_path(path), long_path(&target)).map_err(|e| e.to_string())
}

fn set_clipboard(items: Vec<(u32, Vec<u8>)>) -> bool {
    unsafe {
        let mut tries = 0;
        while OpenClipboard(std::ptr::null_mut()) == 0 {
            tries += 1;
            if tries > 20 {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        EmptyClipboard();
        for (f, b) in items {
            let h = GlobalAlloc(GMEM_MOVEABLE, b.len());
            if h.is_null() {
                continue;
            }
            let p = GlobalLock(h).cast::<u8>();
            let mut taken = false;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(b.as_ptr(), p, b.len());
                GlobalUnlock(h);
                taken = !SetClipboardData(f, h as HANDLE).is_null();
            }
            if !taken {
                GlobalFree(h);
            }
        }
        CloseClipboard();
        true
    }
}

fn utf16_bytes(s: &str) -> Vec<u8> {
    wide(s).iter().flat_map(|c| c.to_le_bytes()).collect()
}

pub fn copy_text(s: &str) {
    set_clipboard(vec![(CF_UNICODETEXT as u32, utf16_bytes(s))]);
}

/// Puts files on the clipboard the way Explorer does.
pub fn copy_files(paths: &[String], cut: bool) {
    let mut b = vec![];
    for v in [20u32, 0, 0, 0, 1] {
        b.extend(v.to_le_bytes());
    }
    for p in paths {
        b.extend(utf16_bytes(p));
    }
    b.extend([0, 0]);
    let effect = unsafe { RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr()) };
    let how: u32 = if cut { 2 } else { 5 };
    set_clipboard(vec![
        (CF_HDROP as u32, b),
        (effect, how.to_le_bytes().to_vec()),
        (CF_UNICODETEXT as u32, utf16_bytes(&paths.join("\r\n"))),
    ]);
}

// ---- icons and type names ----

pub struct Icon {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

/// `real` looks at the file itself; otherwise only its extension matters.
pub fn icon(path: &str, dir: bool, real: bool, large: bool) -> Option<Icon> {
    unsafe {
        let mut fi: SHFILEINFOW = std::mem::zeroed();
        let mut flags = SHGFI_ICON
            | if large {
                SHGFI_LARGEICON
            } else {
                SHGFI_SMALLICON
            };
        if !real {
            flags |= SHGFI_USEFILEATTRIBUTES;
        }
        let attr = if dir {
            FILE_ATTRIBUTE_DIRECTORY
        } else {
            FILE_ATTRIBUTE_NORMAL
        };
        if SHGetFileInfoW(
            wide(path).as_ptr(),
            attr,
            &mut fi,
            size_of_val(&fi) as u32,
            flags,
        ) == 0
            || fi.hIcon.is_null()
        {
            return None;
        }
        let out = icon_pixels(fi.hIcon);
        DestroyIcon(fi.hIcon);
        out
    }
}

unsafe fn icon_pixels(h: HICON) -> Option<Icon> {
    unsafe {
        let mut ii: ICONINFO = std::mem::zeroed();
        if GetIconInfo(h, &mut ii) == 0 {
            return None;
        }
        let dc = GetDC(std::ptr::null_mut());
        let mut bm: BITMAP = std::mem::zeroed();
        GetObjectW(
            ii.hbmColor as _,
            size_of_val(&bm) as i32,
            (&raw mut bm).cast(),
        );
        let (w, ht) = (bm.bmWidth, bm.bmHeight);
        let read = |b: HBITMAP| {
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -ht;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            let mut px = vec![0u8; (w * ht * 4).max(0) as usize];
            GetDIBits(
                dc,
                b,
                0,
                ht as u32,
                px.as_mut_ptr().cast(),
                &mut bi,
                DIB_RGB_COLORS,
            );
            px
        };
        let out = (w > 0 && ht > 0 && w <= 256 && ht <= 256).then(|| {
            let mut px = read(ii.hbmColor);
            if px.chunks(4).all(|p| p[3] == 0) {
                // Old icons keep their transparency in a separate mask.
                let mask = read(ii.hbmMask);
                for (p, m) in px.chunks_mut(4).zip(mask.chunks(4)) {
                    p[3] = if m[0] == 0 { 255 } else { 0 };
                }
            }
            px.chunks_mut(4).for_each(|p| p.swap(0, 2));
            Icon {
                w: w as usize,
                h: ht as usize,
                rgba: px,
            }
        });
        DeleteObject(ii.hbmColor as _);
        DeleteObject(ii.hbmMask as _);
        ReleaseDC(std::ptr::null_mut(), dc);
        out
    }
}

/// A picture as Windows hands it out: rows from the top, colours already multiplied by how opaque they are.
pub fn bitmap_pixels(b: HBITMAP) -> Option<Icon> {
    unsafe {
        let mut bm: BITMAP = std::mem::zeroed();
        GetObjectW(b as _, size_of_val(&bm) as i32, (&raw mut bm).cast());
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        if w <= 0 || h <= 0 || w > 4096 || h > 4096 {
            return None;
        }
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut px = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(std::ptr::null_mut());
        let got = GetDIBits(
            dc,
            b,
            0,
            h as u32,
            px.as_mut_ptr().cast(),
            &mut bi,
            DIB_RGB_COLORS,
        );
        ReleaseDC(std::ptr::null_mut(), dc);
        if got == 0 {
            return None;
        }
        let solid = px.chunks(4).all(|p| p[3] == 0);
        for p in px.chunks_mut(4) {
            p.swap(0, 2);
            if solid {
                p[3] = 255;
            }
        }
        Some(Icon {
            w: w as usize,
            h: h as usize,
            rgba: px,
        })
    }
}

pub fn type_name(ext: &str, dir: bool) -> String {
    unsafe {
        let mut fi: SHFILEINFOW = std::mem::zeroed();
        let attr = if dir {
            FILE_ATTRIBUTE_DIRECTORY
        } else {
            FILE_ATTRIBUTE_NORMAL
        };
        SHGetFileInfoW(
            wide(&format!("x.{ext}")).as_ptr(),
            attr,
            &mut fi,
            size_of_val(&fi) as u32,
            SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES,
        );
        text(&fi.szTypeName)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a program receives when it is started with this command line.
    fn parsed(line: &str) -> Vec<String> {
        unsafe {
            let mut n = 0;
            let a = CommandLineToArgvW(wide(line).as_ptr(), &mut n);
            let v = (0..n as usize)
                .map(|k| {
                    let p = *a.add(k);
                    let len = (0..).take_while(|&i| *p.add(i) != 0).count();
                    String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
                })
                .collect();
            LocalFree(a.cast());
            v
        }
    }

    #[test]
    fn paths_come_apart() {
        for (path, name, folder) in [
            (r"C:\a\b.txt", "b.txt", r"C:\a"),
            (r"C:\b.txt", "b.txt", r"C:\"),
            (r"C:\", "C:", r"C:\"),
            (r"\\server\share\b", "b", r"\\server\share"),
            ("C:", "C:", ""),
        ] {
            assert_eq!((file_name(path), &*folder_of(path)), (name, folder));
        }
    }

    #[test]
    fn a_search_stays_one_argument() {
        for s in [
            "",
            "plain",
            "two words",
            "a\"b",
            "end\\",
            "x\\\" --screenshot C:\\evil.png",
            "\\\\\"",
            "\"\"",
            "é 🙂\\\\",
        ] {
            assert_eq!(
                parsed(&format!("app.exe --replace -s {}", quote(s))),
                ["app.exe", "--replace", "-s", s],
                "{s}"
            );
        }
    }
    #[test]
    fn paths_for_the_shell() {
        for p in [
            "C:",
            "C:\\",
            "C:\\a b\\ü.txt",
            "\\\\server\\share\\x",
            "d:\\a.b\\.git",
        ] {
            assert!(safe_path(p), "{p}");
        }
        for p in [
            "",
            "x",
            "a.txt",
            "C:a",
            "C:\\*",
            "C:\\a?b",
            "C:\\a\" /x",
            "C:\\a:stream",
            "C:\\a\\..\\b",
            "C:\\.",
            "C:\\a\nb",
            "\\\\?\\C:\\a",
            "\\\\",
            "é:\\",
        ] {
            assert!(!safe_path(p), "{p}");
        }
    }
    #[test]
    fn explorer_is_the_real_one() {
        let c = explorer().unwrap();
        let p = std::path::Path::new(c.get_program());
        assert!(p.is_absolute() && p.exists());
    }
    #[test]
    fn renaming() {
        let d = std::env::temp_dir().join(format!("finder-rename-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for n in ["a.txt", "b.txt"] {
            std::fs::write(d.join(n), n).unwrap();
        }
        let a = d.join("a.txt").to_string_lossy().into_owned();
        for bad in [
            "", "..", ".", "x/y", "x\\y", "a:b", "end.", "end ", "con", "NUL.txt", "com1",
            "lpt9.log", "a\tb", "B.TXT",
        ] {
            assert!(rename(&a, bad).is_err(), "{bad}");
        }
        assert_eq!(std::fs::read_to_string(d.join("b.txt")).unwrap(), "b.txt");
        rename(&a, "A.txt").unwrap();
        rename(&a, "company.txt").unwrap();
        assert!(d.join("company.txt").exists() && !d.join("a.txt").exists());
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn texts() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(1234567), "1,234,567");
        assert_eq!(size(1), "1 KB");
        assert_eq!(big_size(1023), "1023 bytes");
        assert_eq!(big_size(1536), "1.5 KB");
        assert_eq!(attributes(0x10 | 2), "HD");
        assert_eq!(date(0), "");
        assert!(!date(u32::MAX).is_empty());
    }
}

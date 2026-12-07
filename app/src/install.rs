//! What installing adds to Windows besides the files, all for this person only: a Start menu shortcut, an entry in
//! the list of installed apps, and the folder on the path so `sfind` works in a terminal.
use crate::walk::wide;
use crate::wizard::{self, Choices, End, Task};
use crate::{com, shell, tray};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::Shell::{FOLDERID_Desktop, SHGetKnownFolderPath};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const APP: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Finder";
const ENVIRONMENT: &str = "Environment";
/// The name this program had before. It installed itself under that name, which an update moves over to this one.
const OLD: &str = "Swiftfind";
const OLD_APP: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Swiftfind";

fn here() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.to_path_buf())
}

fn installed_to() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("Programs")
            .join("Finder"),
    )
}

fn start_menu() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("APPDATA")?)
            .join("Microsoft\\Windows\\Start Menu\\Programs\\Finder.lnk"),
    )
}

fn on_desktop() -> Option<PathBuf> {
    // Windows is asked, because the desktop may have been moved.
    let mut p = std::ptr::null_mut();
    let r = unsafe { SHGetKnownFolderPath(&FOLDERID_Desktop, 0, std::ptr::null_mut(), &mut p) };
    let dir = unsafe { com::taken(p) }.filter(|_| r >= 0)?;
    Some(PathBuf::from(dir).join("Finder.lnk"))
}

fn write(key: &str, name: &str, kind: u32, data: &[u8]) -> bool {
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            kind,
            data.as_ptr().cast(),
            data.len() as u32,
        ) == 0
    }
}

fn bytes(s: &str) -> Vec<u8> {
    wide(s).iter().flat_map(|c| c.to_le_bytes()).collect()
}

/// Called by the installer, from the installed program. An update leaves what was chosen before as it is.
pub fn register(desktop: bool, autostart: bool) -> bool {
    let (Some(dir), Some(link)) = (here(), start_menu()) else {
        return false;
    };
    let (had_desktop, had_autostart) = leave_old();
    let (desktop, autostart) = (desktop || had_desktop, autostart || had_autostart);
    let exe = dir.join("Finder.exe").to_string_lossy().into_owned();
    let mut ok = com::shortcut(&exe, &link.to_string_lossy()) & entries(&dir, true);
    if desktop {
        ok &= on_desktop().is_some_and(|l| com::shortcut(&exe, &l.to_string_lossy()));
    }
    if autostart {
        ok &= shell::start_with_windows(true);
    }
    changed();
    ok
}

fn old_folder() -> Option<PathBuf> {
    let d = installed_to()?.with_file_name(OLD);
    d.join("swiftfind.exe").is_file().then_some(d)
}

/// True when the program is installed under its earlier name, so installing is an update.
pub fn old_install() -> bool {
    old_folder().is_some()
}

/// Removes what the program set up under its earlier name, keeping its folder's settings and index. Gives whether
/// it had a desktop shortcut and started with Windows, so those carry over.
fn leave_old() -> (bool, bool) {
    let Some(old) = old_folder() else {
        return (false, false);
    };
    let link = format!("{OLD}.lnk");
    let desktop =
        on_desktop().is_some_and(|l| std::fs::remove_file(l.with_file_name(&link)).is_ok());
    if let Some(l) = start_menu() {
        let _ = std::fs::remove_file(l.with_file_name(&link));
    }
    let autostart = shell::drop_old_start(OLD);
    let d = old.to_string_lossy().into_owned();
    edit_path(|p| without(p, &d));
    // SAFETY: the key name ends in a nul and outlives the call.
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(OLD_APP).as_ptr()) };
    // The setup closed the old program, but Windows may hold its file for another moment.
    for f in [
        "swiftfind.exe",
        "sfind.exe",
        "LICENSE",
        "README.md",
        "THIRD-PARTY-LICENSES.txt",
    ] {
        let f = old.join(f);
        for _ in 0..50 {
            if std::fs::remove_file(&f).is_ok() || !f.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    let _ = std::fs::remove_dir(&old);
    (desktop, autostart)
}

fn entries(dir: &Path, add: bool) -> bool {
    let d = dir.to_string_lossy().into_owned();
    let mut ok = edit_path(|p| if add { with(p, &d) } else { without(p, &d) });
    if !add {
        let r = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(APP).as_ptr()) };
        return ok & matches!(r, ERROR_SUCCESS | ERROR_FILE_NOT_FOUND);
    }
    let exe = format!("{d}\\Finder.exe");
    for (n, v) in [
        ("DisplayName", "Finder".to_string()),
        ("DisplayVersion", env!("CARGO_PKG_VERSION").to_string()),
        ("DisplayIcon", exe.clone()),
        ("Publisher", "Finder contributors".to_string()),
        ("InstallLocation", d.clone()),
        ("UninstallString", format!("\"{exe}\" --uninstall")),
        (
            "QuietUninstallString",
            format!("\"{exe}\" --uninstall --silent"),
        ),
        ("URLInfoAbout", env!("CARGO_PKG_REPOSITORY").to_string()),
    ] {
        ok &= write(APP, n, REG_SZ, &bytes(&v));
    }
    for n in ["NoModify", "NoRepair"] {
        ok &= write(APP, n, REG_DWORD, &1u32.to_le_bytes());
    }
    ok
}

/// Changes the person's path, keeping its kind. Leaves it alone unless it could be read completely.
fn edit_path(f: impl Fn(&str) -> Option<String>) -> bool {
    let (key, name) = (wide(ENVIRONMENT), wide("Path"));
    let (mut kind, mut n) = (0, 0);
    unsafe {
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            flags,
            &mut kind,
            std::ptr::null_mut(),
            &mut n,
        );
        let mut old = String::new();
        if r == ERROR_FILE_NOT_FOUND {
            kind = REG_EXPAND_SZ;
        } else if r != 0 || n > 64 * 1024 {
            return false;
        } else {
            let mut b = vec![0u16; n as usize / 2 + 1];
            n = (b.len() * 2) as u32;
            if RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                flags,
                &mut kind,
                b.as_mut_ptr().cast(),
                &mut n,
            ) != 0
            {
                return false;
            }
            let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
            let Ok(s) = String::from_utf16(&b[..end]) else {
                return false;
            };
            old = s;
        }
        f(&old).is_none_or(|new| write(ENVIRONMENT, "Path", kind, &bytes(&new)))
    }
}

fn same(a: &str, b: &str) -> bool {
    a.trim()
        .trim_matches('"')
        .trim_end_matches('\\')
        .to_lowercase()
        == b.trim_end_matches('\\').to_lowercase()
}

/// `None` when nothing has to change.
fn with(path: &str, dir: &str) -> Option<String> {
    if dir.contains(';') || path.split(';').any(|p| same(p, dir)) {
        return None;
    }
    let sep = if path.is_empty() || path.ends_with(';') {
        ""
    } else {
        ";"
    };
    Some(format!("{path}{sep}{dir}"))
}

fn without(path: &str, dir: &str) -> Option<String> {
    let keep: Vec<&str> = path.split(';').filter(|p| !same(p, dir)).collect();
    (keep.len() < path.split(';').count()).then(|| keep.join(";"))
}

fn changed() {
    let t = wide(ENVIRONMENT);
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            t.as_ptr() as LPARAM,
            SMTO_ABORTIFHUNG,
            1000,
            std::ptr::null_mut(),
        )
    };
}

pub fn uninstall(silent: bool) {
    let ask = |t: &str, kind| unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(t).as_ptr(),
            wide("Finder").as_ptr(),
            kind,
        )
    };
    let Some(dir) = here() else { return };
    // A copy that was only unpacked somewhere has nothing to remove but itself.
    if !installed_to().is_some_and(|i| same(&i.to_string_lossy(), &dir.to_string_lossy())) {
        if !silent {
            ask(
                "This copy wasn't installed. To remove it, delete its folder.",
                MB_OK | MB_ICONINFORMATION,
            );
        }
        return;
    }
    let gone = if silent {
        remove(&dir, false).is_ok()
    } else {
        let d = dir.clone();
        let work = move |c: Choices| remove(&d, c.settings);
        match wizard::show(Task::Remove, env!("CARGO_PKG_VERSION"), work, None) {
            End::Done(_) => true,
            End::Nothing => false,
            End::NoWindow => {
                ask(
                    "Remove Finder from this PC?\n\nYour settings are kept.",
                    MB_YESNO | MB_ICONQUESTION,
                ) == IDYES
                    && remove(&dir, false).is_ok()
            }
        }
    };
    if gone {
        remove_self(&dir);
    }
}

fn remove(dir: &Path, settings: bool) -> Result<(), String> {
    tray::quit_other();
    if tray::other_runs() {
        return Err("Finder is still running. Close it and try again.".into());
    }
    shell::start_with_windows(false);
    for l in [start_menu(), on_desktop()].into_iter().flatten() {
        let _ = std::fs::remove_file(l);
    }
    entries(dir, false);
    changed();
    if let Some(db) = crate::settings::db_file() {
        let _ = std::fs::remove_file(&db);
        if let Some(logs) = crate::crash::dir() {
            let _ = std::fs::remove_dir_all(logs);
        }
        if let Some(d) = db.parent() {
            let _ = std::fs::remove_dir(d);
        }
    }
    if settings && let Some(f) = crate::settings::file() {
        remove_settings(&f);
    }
    for f in [
        "sfind.exe",
        "LICENSE",
        "README.md",
        "THIRD-PARTY-LICENSES.txt",
    ] {
        let _ = std::fs::remove_file(dir.join(f));
    }
    Ok(())
}

/// Only what Finder made itself; the folder goes when that leaves it empty.
fn remove_settings(file: &Path) {
    for f in [
        file.to_path_buf(),
        file.with_extension("bad.json"),
        file.with_extension("tmp"),
    ] {
        let _ = std::fs::remove_file(f);
    }
    if let Some(d) = file.parent() {
        let _ = std::fs::remove_dir(d);
    }
}

/// This program can't delete itself while it runs.
fn remove_self(dir: &Path) {
    if let Some(cmd) = shell::system_program("cmd.exe") {
        let (d, exe) = (dir.to_string_lossy(), dir.join("Finder.exe"));
        let line = format!(
            "/d /c \"ping -n 4 127.0.0.1 >nul & del /q \"{}\" & rmdir \"{d}\"\"",
            exe.display()
        );
        let _ = std::process::Command::new(cmd)
            .raw_arg(line)
            .current_dir(std::env::temp_dir())
            .creation_flags(0x0800_0000)
            .spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_is_changed_only_where_needed() {
        let d = "C:\\P\\Finder";
        assert_eq!(with("", d).unwrap(), d);
        assert_eq!(
            with("%A%\\x;C:\\b", d).unwrap(),
            "%A%\\x;C:\\b;C:\\P\\Finder"
        );
        assert_eq!(with("C:\\b;", d).unwrap(), "C:\\b;C:\\P\\Finder");
        assert_eq!(with("C:\\b;\"c:\\p\\finder\\\"", d), None);
        assert_eq!(with("x", "C:\\a;b"), None);
        assert_eq!(
            without("%A%\\x;c:\\p\\finder\\;C:\\b;", d).unwrap(),
            "%A%\\x;C:\\b;"
        );
        assert_eq!(without("C:\\b;C:\\P\\Finder2", d), None);
    }

    #[test]
    fn removes_only_its_own_settings() {
        let d = std::env::temp_dir().join(format!("finder-remove-{}", std::process::id()));
        let file = d.join("settings.json");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(&file, "{}").unwrap();
        std::fs::write(d.join("settings.bad.json"), "x").unwrap();
        std::fs::write(d.join("mine.txt"), "x").unwrap();
        remove_settings(&file);
        assert!(!file.exists() && !d.join("settings.bad.json").exists());
        assert!(d.join("mine.txt").exists());
        std::fs::remove_file(d.join("mine.txt")).unwrap();
        remove_settings(&file);
        assert!(!d.exists());
    }

    /// The whole round, in a part of the registry of its own.
    #[test]
    fn registers_and_cleans_up() {
        let place = wide(&format!("Software\\FinderTest{}", std::process::id()));
        unsafe {
            let mut k = std::ptr::null_mut();
            assert_eq!(RegCreateKeyW(HKEY_CURRENT_USER, place.as_ptr(), &mut k), 0);
            let mut real = std::ptr::null_mut();
            assert_eq!(RegOpenCurrentUser(KEY_ALL_ACCESS, &mut real), 0);
            assert_eq!(RegOverridePredefKey(HKEY_CURRENT_USER, k), 0);
            let read = |key: &str, name: &str| {
                let mut b = [0u16; 500];
                let (mut n, mut kind) = (1000, 0);
                let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
                let r = RegGetValueW(
                    HKEY_CURRENT_USER,
                    wide(key).as_ptr(),
                    wide(name).as_ptr(),
                    flags,
                    &mut kind,
                    b.as_mut_ptr().cast(),
                    &mut n,
                );
                (r == 0).then(|| (String::from_utf16_lossy(&b[..n as usize / 2 - 1]), kind))
            };
            let path = "%USERPROFILE%\\bin;C:\\ä";
            let dir = Path::new("C:\\P\\Finder");
            let set = write(ENVIRONMENT, "Path", REG_EXPAND_SZ, &bytes(path));
            let added = entries(dir, true);
            let (with, name) = (read(ENVIRONMENT, "Path"), read(APP, "DisplayName"));
            let removed = entries(dir, false);
            let (after, gone) = (read(ENVIRONMENT, "Path"), read(APP, "DisplayName"));
            let on = shell::start_with_windows(true) && shell::starts_with_windows();
            let off = shell::start_with_windows(false)
                && shell::start_with_windows(false)
                && !shell::starts_with_windows();
            RegOverridePredefKey(HKEY_CURRENT_USER, std::ptr::null_mut());
            RegCloseKey(k);
            assert_eq!(RegDeleteTreeW(real, place.as_ptr()), 0);
            RegCloseKey(real);
            assert!(set && added && removed && on && off);
            assert_eq!(with, Some((format!("{path};C:\\P\\Finder"), REG_EXPAND_SZ)));
            assert_eq!(after, Some((path.to_string(), REG_EXPAND_SZ)));
            assert_eq!(name.unwrap().0, "Finder");
            assert!(gone.is_none());
        }
    }
}

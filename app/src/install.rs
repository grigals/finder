//! What installing adds to Windows besides the files, all for this person only: a Start menu shortcut, an entry in
//! the list of installed apps, and the folder on the path so `sfind` works in a terminal.
use crate::walk::wide;
use crate::{com, shell, tray};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const APP: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Swiftfind";
const ENVIRONMENT: &str = "Environment";

fn here() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.to_path_buf())
}

fn installed_to() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("Programs")
            .join("Swiftfind"),
    )
}

fn start_menu() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("APPDATA")?)
            .join("Microsoft\\Windows\\Start Menu\\Programs\\Swiftfind.lnk"),
    )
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

/// Called by the installer, from the installed program.
pub fn register() -> bool {
    let (Some(dir), Some(link)) = (here(), start_menu()) else {
        return false;
    };
    let exe = dir.join("swiftfind.exe").to_string_lossy().into_owned();
    let ok = com::shortcut(&exe, &link.to_string_lossy()) & entries(&dir, true);
    changed();
    ok
}

fn entries(dir: &Path, add: bool) -> bool {
    let d = dir.to_string_lossy().into_owned();
    let mut ok = edit_path(|p| if add { with(p, &d) } else { without(p, &d) });
    if !add {
        let r = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(APP).as_ptr()) };
        return ok & matches!(r, ERROR_SUCCESS | ERROR_FILE_NOT_FOUND);
    }
    let exe = format!("{d}\\swiftfind.exe");
    for (n, v) in [
        ("DisplayName", "Swiftfind".to_string()),
        ("DisplayVersion", env!("CARGO_PKG_VERSION").to_string()),
        ("DisplayIcon", exe.clone()),
        ("Publisher", "Swiftfind contributors".to_string()),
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
            wide("Swiftfind").as_ptr(),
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
    if !silent
        && ask(
            "Remove Swiftfind from this PC?\n\nYour settings are kept.",
            MB_YESNO | MB_ICONQUESTION,
        ) != IDYES
    {
        return;
    }
    tray::quit_other();
    shell::start_with_windows(false);
    if let Some(l) = start_menu() {
        let _ = std::fs::remove_file(l);
    }
    entries(&dir, false);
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
    for f in [
        "sfind.exe",
        "LICENSE",
        "README.md",
        "THIRD-PARTY-LICENSES.txt",
    ] {
        let _ = std::fs::remove_file(dir.join(f));
    }
    // This program can't delete itself while it runs.
    if let Some(cmd) = shell::system_program("cmd.exe") {
        let (d, exe) = (dir.to_string_lossy(), dir.join("swiftfind.exe"));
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
    if !silent {
        ask("Swiftfind was removed.", MB_OK | MB_ICONINFORMATION);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_is_changed_only_where_needed() {
        let d = "C:\\P\\Swiftfind";
        assert_eq!(with("", d).unwrap(), d);
        assert_eq!(
            with("%A%\\x;C:\\b", d).unwrap(),
            "%A%\\x;C:\\b;C:\\P\\Swiftfind"
        );
        assert_eq!(with("C:\\b;", d).unwrap(), "C:\\b;C:\\P\\Swiftfind");
        assert_eq!(with("C:\\b;\"c:\\p\\swiftfind\\\"", d), None);
        assert_eq!(with("x", "C:\\a;b"), None);
        assert_eq!(
            without("%A%\\x;c:\\p\\swiftfind\\;C:\\b;", d).unwrap(),
            "%A%\\x;C:\\b;"
        );
        assert_eq!(without("C:\\b;C:\\P\\Swiftfind2", d), None);
    }

    /// The whole round, in a part of the registry of its own.
    #[test]
    fn registers_and_cleans_up() {
        let place = wide(&format!("Software\\SwiftfindTest{}", std::process::id()));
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
            let dir = Path::new("C:\\P\\Swiftfind");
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
            assert_eq!(
                with,
                Some((format!("{path};C:\\P\\Swiftfind"), REG_EXPAND_SZ))
            );
            assert_eq!(after, Some((path.to_string(), REG_EXPAND_SZ)));
            assert_eq!(name.unwrap().0, "Swiftfind");
            assert!(gone.is_none());
        }
    }
}

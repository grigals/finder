//! The installer: holds the program's files and puts them in the person's own programs folder. No administrator
//! rights are needed. `/S` asks nothing; `/D=folder` only unpacks there and changes nothing else.
//!
//! Built after the program itself, with SWIFTFIND_FILES naming the folder that holds the files.
#![windows_subsystem = "windows"]
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const FILES: [(&str, &[u8]); 5] = [
    (
        "swiftfind.exe",
        include_bytes!(concat!(env!("SWIFTFIND_FILES"), "/swiftfind.exe")),
    ),
    (
        "sfind.exe",
        include_bytes!(concat!(env!("SWIFTFIND_FILES"), "/sfind.exe")),
    ),
    (
        "LICENSE",
        include_bytes!(concat!(env!("SWIFTFIND_FILES"), "/LICENSE")),
    ),
    (
        "README.md",
        include_bytes!(concat!(env!("SWIFTFIND_FILES"), "/README.md")),
    ),
    (
        "THIRD-PARTY-LICENSES.txt",
        include_bytes!(concat!(
            env!("SWIFTFIND_FILES"),
            "/THIRD-PARTY-LICENSES.txt"
        )),
    ),
];

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn say(text: &str, kind: u32) -> i32 {
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(text).as_ptr(),
            wide("Swiftfind Setup").as_ptr(),
            kind,
        )
    }
}

fn unpack(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for (name, data) in FILES {
        let to = dir.join(name);
        let tmp = dir.join(format!("{name}.new"));
        std::fs::write(&tmp, data).map_err(|e| format!("{name}: {e}"))?;
        // A program that is just closing holds its file for another moment.
        let mut tries = 0;
        while let Err(e) = std::fs::rename(&tmp, &to) {
            tries += 1;
            if tries > 50 {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("{name}: {e}"));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(())
}

fn install(dir: &Path) -> Result<(), String> {
    let exe = dir.join("swiftfind.exe");
    if exe.exists() {
        let _ = Command::new(&exe).arg("--quit").status();
    }
    unpack(dir)?;
    let done = Command::new(&exe)
        .arg("--register")
        .status()
        .is_ok_and(|s| s.success());
    if done {
        Ok(())
    } else {
        Err("The files are in place, but the Start menu or path entry could not be made.".into())
    }
}

fn main() {
    unsafe { SetDllDirectoryW([0u16].as_ptr()) };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let silent = args.iter().any(|a| a.eq_ignore_ascii_case("/S"));
    let fail = |m: &str| {
        if !silent {
            say(
                &format!("Swiftfind could not be installed.\n\n{m}"),
                MB_OK | MB_ICONERROR,
            );
        }
        std::process::exit(1);
    };
    if let Some(d) = args.iter().find_map(|a| a.strip_prefix("/D=")) {
        if let Err(m) = unpack(Path::new(d)) {
            fail(&m);
        }
        return;
    }
    let Some(dir) = std::env::var_os("LOCALAPPDATA")
        .map(|d| PathBuf::from(d).join("Programs").join("Swiftfind"))
    else {
        return fail("There is no folder for this person's programs.");
    };
    let question = format!(
        "Install Swiftfind {} for you?\n\n{}",
        env!("CARGO_PKG_VERSION"),
        dir.display()
    );
    if !silent && say(&question, MB_OKCANCEL | MB_ICONQUESTION) != IDOK {
        return;
    }
    if let Err(m) = install(&dir) {
        fail(&m);
    }
    if !silent {
        let _ = Command::new(dir.join("swiftfind.exe")).spawn();
    }
}

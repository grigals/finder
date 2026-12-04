//! The installer: holds the program's files and puts them in the person's own programs folder. No administrator
//! rights are needed. `/S` asks nothing, and with `/START` starts the program afterwards; `/D=folder` only unpacks
//! there and changes nothing else.
//!
//! Built after the program itself, with SWIFTFIND_FILES naming the folder that holds the files.
#![windows_subsystem = "windows"]
// Parts of the program itself, which also has uses for what isn't needed here.
#[allow(dead_code)]
#[path = "../fonts.rs"]
mod fonts;
#[path = "../glass.rs"]
mod glass;
#[allow(dead_code)]
#[path = "../theme.rs"]
mod theme;
#[allow(dead_code)]
#[path = "../titlebar.rs"]
mod titlebar;
#[allow(dead_code)]
#[path = "../wizard.rs"]
mod wizard;
mod ui {
    pub use crate::fonts::{fonts, icon_font, symbol};
}
/// Choosing keys, which the title bar has to know about, is for the program only.
mod keys {
    pub static CAPTURE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    pub fn catch(_: u32) {}
}

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use wizard::{Choices, End, Task};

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

const RUNNING: &str = "Swiftfind is still running. Close it and try again.";

fn unpack(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Nothing is replaced until everything is there.
    let new = |name: &str| dir.join(format!("{name}.new"));
    let written = FILES
        .iter()
        .try_for_each(|(name, data)| {
            std::fs::write(new(name), data).map_err(|e| format!("{name}: {e}"))
        })
        .and_then(|()| {
            FILES
                .iter()
                .try_for_each(|(name, _)| put(&new(name), &dir.join(name)))
        });
    if written.is_err() {
        for (name, _) in FILES {
            let _ = std::fs::remove_file(new(name));
        }
    }
    written
}

fn put(from: &Path, to: &Path) -> Result<(), String> {
    // A program that is just closing holds its file for another moment.
    let mut tries = 0;
    while let Err(e) = std::fs::rename(from, to) {
        tries += 1;
        if tries > 50 {
            let program = to.extension().is_some_and(|x| x == "exe");
            return Err(
                if program && e.kind() == std::io::ErrorKind::PermissionDenied {
                    RUNNING.into()
                } else {
                    format!("{}: {e}", to.display())
                },
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

fn install(dir: &Path, extra: &[&str]) -> Result<(), String> {
    let exe = dir.join("swiftfind.exe");
    if exe.exists() {
        let _ = Command::new(&exe).arg("--quit").status();
    }
    unpack(dir)?;
    let done = Command::new(&exe)
        .arg("--register")
        .args(extra)
        .status()
        .is_ok_and(|s| s.success());
    if done {
        Ok(())
    } else {
        Err("The files are in place, but a shortcut, the path entry or the start with Windows could not be set up.".into())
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
    if silent {
        if let Err(m) = install(&dir, &[]) {
            fail(&m);
        }
        // An update started from the program: it was closed for this, so it opens again.
        if args.iter().any(|a| a.eq_ignore_ascii_case("/START")) {
            let _ = Command::new(dir.join("swiftfind.exe")).spawn();
        }
        return;
    }
    let task = if dir.join("swiftfind.exe").exists() {
        Task::Update
    } else {
        Task::Install
    };
    let to = dir.clone();
    let work = move |c: Choices| {
        let mut extra = vec![];
        if task == Task::Install {
            if c.start_with_windows {
                extra.push("--autostart");
            }
            if c.desktop {
                extra.push("--desktop");
            }
        }
        install(&to, &extra)
    };
    let open = match wizard::show(task, env!("CARGO_PKG_VERSION"), work, None) {
        End::Done(c) => c.open,
        End::Nothing => false,
        // Without a window of its own, Windows' plain ones have to do.
        End::NoWindow => {
            let question = format!(
                "Install Swiftfind {} for you?\n\n{}",
                env!("CARGO_PKG_VERSION"),
                dir.display()
            );
            if say(&question, MB_OKCANCEL | MB_ICONQUESTION) != IDOK {
                return;
            }
            if let Err(m) = install(&dir, &[]) {
                fail(&m);
            }
            true
        }
    };
    if open {
        let _ = Command::new(dir.join("swiftfind.exe")).spawn();
    }
}

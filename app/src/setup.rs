//! The program is its own installer: under a name with "setup" in it, or with `--install`, it copies itself and the
//! files it carries into the person's own programs folder. No administrator rights are needed.
//!
//! `--silent` (or `/S`, which older versions pass when they update) asks nothing; `--start` (or `/START`) starts the
//! program afterwards; `/D=folder` only unpacks there and changes nothing else.
use crate::tray;
use crate::walk::wide;
use crate::wizard::{self, Choices, End, Task};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// The files that go beside the program. `sfind.exe` is compiled by build.rs.
const FILES: [(&str, &[u8]); 3] = [
    (
        "sfind.exe",
        include_bytes!(concat!(env!("OUT_DIR"), "/sfind.exe")),
    ),
    ("LICENSE", include_bytes!("../../LICENSE")),
    (
        "THIRD-PARTY-LICENSES.txt",
        include_bytes!("../../THIRD-PARTY-LICENSES.txt"),
    ),
];

/// What was asked for on the command line.
#[derive(Debug, PartialEq)]
pub struct Wish {
    pub silent: bool,
    pub start: bool,
    /// Only unpack into this folder.
    pub only_to: Option<PathBuf>,
}

/// `Some` when this run is the installer: the file is called something with "setup", or `--install` was given.
pub fn wish(name: &str, args: &[String]) -> Option<Wish> {
    let has = |x: &str| args.iter().any(|a| a.eq_ignore_ascii_case(x));
    if has("--uninstall") || has("--cli") || has("--register") || has("--quit") {
        return None;
    }
    let setup = name.to_lowercase().contains("setup") || has("--install");
    setup.then(|| Wish {
        silent: has("--silent") || has("/S"),
        start: has("--start") || has("/START"),
        only_to: args
            .iter()
            .find_map(|a| a.strip_prefix("/D="))
            .map(PathBuf::from),
    })
}

fn say(text: &str, kind: u32) -> i32 {
    // SAFETY: both strings end in a nul and outlive the call; no owner window is needed.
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

/// Puts the program and its files in `dir`. Nothing is replaced until everything is there.
fn unpack(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let me = std::env::current_exe().map_err(|e| format!("This program: {e}"))?;
    let exe = dir.join("swiftfind.exe");
    if same_file(&me, &exe) {
        return Err("This is the installed copy. Run the setup you downloaded instead.".into());
    }
    let new = |name: &str| dir.join(format!("{name}.new"));
    let written = std::fs::copy(&me, new("swiftfind.exe"))
        .map(|_| ())
        .map_err(|e| format!("swiftfind.exe: {e}"))
        .and_then(|()| {
            FILES.iter().try_for_each(|(name, data)| {
                std::fs::write(new(name), data).map_err(|e| format!("{name}: {e}"))
            })
        })
        .and_then(|()| put(&new("swiftfind.exe"), &exe))
        .and_then(|()| {
            FILES
                .iter()
                .try_for_each(|(name, _)| put(&new(name), &dir.join(name)))
        });
    if written.is_err() {
        for name in FILES.iter().map(|(n, _)| *n).chain(["swiftfind.exe"]) {
            let _ = std::fs::remove_file(new(name));
        }
    }
    // Older versions also put the README there.
    let _ = std::fs::remove_file(dir.join("README.md"));
    written
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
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
    tray::quit_other();
    unpack(dir)?;
    let done = Command::new(dir.join("swiftfind.exe"))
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

/// Runs the installer; gives the exit code.
pub fn run(w: Wish) -> i32 {
    let fail = |m: &str| {
        if !w.silent {
            say(
                &format!("Swiftfind could not be installed.\n\n{m}"),
                MB_OK | MB_ICONERROR,
            );
        }
        1
    };
    if let Some(d) = &w.only_to {
        return match unpack(d) {
            Ok(()) => 0,
            Err(m) => fail(&m),
        };
    }
    let Some(dir) = std::env::var_os("LOCALAPPDATA")
        .map(|d| PathBuf::from(d).join("Programs").join("Swiftfind"))
    else {
        return fail("There is no folder for this person's programs.");
    };
    if w.silent {
        if let Err(m) = install(&dir, &[]) {
            return fail(&m);
        }
        // An update started from the program: it was closed for this, so it opens again.
        if w.start {
            let _ = Command::new(dir.join("swiftfind.exe")).spawn();
        }
        return 0;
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
                return 0;
            }
            if let Err(m) = install(&dir, &[]) {
                return fail(&m);
            }
            true
        }
    };
    if open {
        let _ = Command::new(dir.join("swiftfind.exe")).spawn();
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn knows_when_it_is_the_installer() {
        assert_eq!(wish("swiftfind.exe", &args(&[])), None);
        assert_eq!(wish("swiftfind.exe", &args(&["--search", "x"])), None);
        let quiet = Wish {
            silent: true,
            start: false,
            only_to: None,
        };
        assert_eq!(
            wish("swiftfind.exe", &args(&["--install", "--silent"])),
            Some(quiet)
        );
        assert!(wish("Swiftfind-Setup-1.0.0.exe", &args(&[])).is_some_and(|w| !w.silent));
        // How 0.4 and older start an update they downloaded.
        let update = wish("swiftfind-v9.0.0-setup.exe", &args(&["/S", "/START"]));
        assert!(update.is_some_and(|w| w.silent && w.start));
        let only = wish("Swiftfind-Setup-1.0.0.exe", &args(&["/D=C:\\x"]));
        assert_eq!(only.and_then(|w| w.only_to), Some(PathBuf::from("C:\\x")));
        assert_eq!(
            wish("x-setup.exe", &args(&["--uninstall", "--silent"])),
            None
        );
    }

    #[test]
    fn carries_its_files() {
        let (_, sfind) = FILES[0];
        // An empty sfind.exe is only made where the console program can't be linked, outside Windows.
        assert!(sfind.starts_with(b"MZ"));
        assert!(FILES.iter().all(|(_, d)| !d.is_empty()));
    }
}

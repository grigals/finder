//! The apps in the Start menu, for the quick search to start.
use crate::com;
use crate::index::fold;
use crate::walk::wide;
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Windows' own folder of everything that can be started.
pub const FOLDER: &str = "shell:AppsFolder\\";

/// Never so many that files are crowded out.
const MOST: usize = 4;

#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub name: String,
    /// What Windows calls it in `FOLDER`.
    pub id: String,
    /// The program itself, where there is a file to point to.
    pub target: String,
}

static LIST: Mutex<Option<Arc<Vec<App>>>> = Mutex::new(None);
static READ: Mutex<Option<Instant>> = Mutex::new(None);

/// Reads the apps in the background, unless that was done just now.
pub fn refresh() {
    let mut read = READ.lock();
    if read.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
        return;
    }
    *read = Some(Instant::now());
    std::thread::spawn(|| {
        unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        let found: Vec<App> = com::apps().into_iter().filter(wanted).collect();
        if !found.is_empty() {
            *LIST.lock() = Some(Arc::new(found));
        }
    });
}

pub fn list() -> Arc<Vec<App>> {
    LIST.lock().clone().unwrap_or_default()
}

/// Web pages and things that can't be passed on safely are left out.
fn wanted(a: &App) -> bool {
    !a.name.trim().is_empty() && safe_id(&a.id) && !a.id.contains("://")
}

fn safe_id(id: &str) -> bool {
    !id.is_empty() && !id.contains(['"', '*', '?', '<', '>', '|']) && !id.chars().any(|c| c < ' ')
}

/// The apps someone may mean, likeliest first.
pub fn matching<'a>(apps: &'a [App], text: &str) -> Vec<&'a App> {
    // Anything that looks like more than a name is a search for files.
    if text.contains([':', '*', '?', '|', '\\', '/', '"', '<', '>', '!', ';']) {
        return vec![];
    }
    let typed = fold(text.trim());
    if typed.is_empty() {
        return vec![];
    }
    let mut found: Vec<(u32, usize, &App)> = apps
        .iter()
        .filter_map(|a| Some((rank(&fold(&a.name), &typed)?, a.name.len(), a)))
        .collect();
    found.sort_by(|a, b| (a.0, a.1, &a.2.name).cmp(&(b.0, b.1, &b.2.name)));
    found.dedup_by(|a, b| a.2.name == b.2.name && a.2.target == b.2.target);
    found.into_iter().take(MOST).map(|f| f.2).collect()
}

fn words(s: &[u8]) -> impl Iterator<Item = &[u8]> {
    s.split(|c| c.is_ascii() && !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
}

fn rank(name: &[u8], typed: &[u8]) -> Option<u32> {
    let all = typed
        .split(|c| *c == b' ')
        .filter(|w| !w.is_empty())
        .all(|t| words(name).any(|w| w.starts_with(t)));
    let initials: Vec<u8> = words(name).map(|w| w[0]).collect();
    let r = if name == typed {
        0
    } else if name.starts_with(typed) {
        1
    } else if all {
        2
    } else if typed.len() > 1 && initials.starts_with(typed) {
        3
    } else if typed.len() > 2 && memchr::memmem::find(name, typed).is_some() {
        4
    } else {
        return None;
    };
    let aside = [&b"uninstall"[..], b"readme", b"release notes", b"website"]
        .iter()
        .any(|w| memchr::memmem::find(name, w).is_some());
    // Seldom what is meant, unless it is typed.
    Some(r + if aside && r > 1 { 10 } else { 0 })
}

pub fn start(id: &str) {
    if !safe_id(id) {
        return;
    }
    let item = format!("{FOLDER}{id}");
    std::thread::spawn(move || {
        if crate::shell::elevated() {
            // Hand it to the desktop, so it doesn't get administrator rights too.
            crate::shell::explore_item(&item);
        } else {
            unsafe {
                ShellExecuteW(
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    wide(&item).as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    SW_SHOWNORMAL,
                );
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, id: &str) -> App {
        App {
            name: name.into(),
            id: id.into(),
            target: String::new(),
        }
    }

    #[test]
    fn the_likeliest_app_comes_first() {
        let names = [
            "Uninstall Wordy",
            "WordPad",
            "Word",
            "Microsoft Word Viewer",
            "Visual Studio Code",
            "Password Safe",
            "Calculator",
        ];
        let apps: Vec<App> = names.iter().map(|n| app(n, n)).collect();
        let find = |t: &str| -> Vec<&str> {
            matching(&apps, t)
                .into_iter()
                .map(|a| a.name.as_str())
                .collect()
        };
        assert_eq!(
            find("word"),
            ["Word", "WordPad", "Microsoft Word Viewer", "Password Safe"]
        );
        assert_eq!(find("vsc"), ["Visual Studio Code"]);
        assert_eq!(find("CODE vis"), ["Visual Studio Code"]);
        assert_eq!(find("uninstall"), ["Uninstall Wordy"]);
        assert!(find("ext:word").is_empty() && find("*word").is_empty() && find(" ").is_empty());
    }

    #[test]
    fn only_safe_apps_are_kept() {
        assert!(wanted(&app("Word", "{6D80}\\word.exe")));
        assert!(wanted(&app("Store", "Microsoft.Store_8wekyb3d8bbwe!App")));
        assert!(!wanted(&app("Site", "https://example.com")));
        assert!(!wanted(&app("Odd", "a\" b")) && !wanted(&app(" ", "x")) && !wanted(&app("x", "")));
    }

    #[test]
    fn reads_the_apps_of_this_pc() {
        unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        let apps = com::apps();
        assert!(!apps.is_empty());
        let a = apps.iter().find(|a| wanted(a)).unwrap();
        let i = com::app_icon(&format!("{FOLDER}{}", a.id), 48).unwrap();
        assert_eq!(i.rgba.len(), i.w * i.h * 4);
    }
}

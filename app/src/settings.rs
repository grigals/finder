//! What the person chose, kept in a small file in their profile.
use crate::index::fold;
use crate::keys::{Hotkey, SUGGESTED};
use crate::query::Opts;
use crate::search::SortKey;
use crate::walk::Rules;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Theme {
    System,
    Light,
    Dark,
}

/// What shows through the main window, where Windows 11 can do that.
#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Glass {
    /// Blurred, like menus and flyouts.
    Acrylic,
    /// Tinted by the desktop picture, like most apps' main windows.
    Mica,
    /// Mica with a deeper tint, as in tabbed windows.
    DeepMica,
    Off,
}

impl<'de> Deserialize<'de> for Glass {
    /// Files from before there was a choice say `true` or `false`; `true` was acrylic.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Named {
            Acrylic,
            Mica,
            DeepMica,
            Off,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Either {
            Old(bool),
            New(Named),
        }
        Ok(match Either::deserialize(d)? {
            Either::Old(true) | Either::New(Named::Acrylic) => Glass::Acrylic,
            Either::Old(false) | Either::New(Named::Off) => Glass::Off,
            Either::New(Named::Mica) => Glass::Mica,
            Either::New(Named::DeepMica) => Glass::DeepMica,
        })
    }
}

impl Glass {
    /// What Windows calls it.
    pub fn backdrop(self) -> windows_sys::Win32::Graphics::Dwm::DWM_SYSTEMBACKDROP_TYPE {
        use windows_sys::Win32::Graphics::Dwm::*;
        match self {
            Glass::Acrylic => DWMSBT_TRANSIENTWINDOW,
            Glass::Mica => DWMSBT_MAINWINDOW,
            Glass::DeepMica => DWMSBT_TABBEDWINDOW,
            Glass::Off => DWMSBT_NONE,
        }
    }
}

/// The most results the quick search is asked for; beyond that the main window is the place to look.
pub const MOST_RESULTS: usize = 100_000;

/// The size of everything in the window, in percent.
pub const SIZE_LEAST: i32 = 70;
pub const SIZE_MOST: i32 = 200;
/// The size of the text in the list of results.
pub const TEXT_SIZE: u8 = 14;
pub const TEXT_SIZES: std::ops::RangeInclusive<u8> = 9..=28;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Bookmark {
    pub name: String,
    pub text: String,
    pub filter: usize,
    pub opts: Opts,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Column {
    pub key: SortKey,
    pub width: f32,
    pub shown: bool,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub all_drives: bool,
    /// Memory sticks and cards, while they are plugged in.
    pub usb: bool,
    pub drives: Vec<String>,
    pub folders: Vec<String>,
    pub excluded: Vec<String>,
    pub skip_hidden: bool,
    pub skip_system: bool,
    pub theme: Theme,
    /// The colour of what is chosen, as #RRGGBB.
    pub accent: String,
    pub zoom: f32,
    pub opts: Opts,
    pub filter: usize,
    pub sort: SortKey,
    pub desc: bool,
    pub folders_first: bool,
    pub columns: Vec<Column>,
    pub status_bar: bool,
    pub filter_bar: bool,
    /// Kinds of files and bookmarks, listed at the side.
    pub side_list: bool,
    /// Only their symbols.
    pub side_narrow: bool,
    pub stripes: bool,
    /// Lower rows, so that more of them fit.
    pub compact: bool,
    /// Of the text in the list of results; the size of everything else is `zoom`.
    pub text_size: u8,
    pub bookmarks: Vec<Bookmark>,
    pub history: Vec<String>,
    pub keep_history: bool,
    /// Closing the window leaves the program running. Saved under a new name since it became the default.
    #[serde(rename = "keep_running")]
    pub tray: bool,
    /// See-through main window, where Windows can do that.
    pub glass: Glass,
    /// How see-through they are, from 0 (solid) to 100; 50 is as designed.
    pub clear: u8,
    pub hotkey: bool,
    pub always_admin: bool,
    pub single_click: bool,
    /// The page about space shows blocks rather than a list.
    pub space_map: bool,
    pub preview: bool,
    /// The keys that open Glance, the quick search.
    #[serde(rename = "glance_keys", alias = "quick")]
    pub quick: Hotkey,
    /// How many results it lists, and how many of them it shows before scrolling.
    pub glance_results: usize,
    pub glance_rows: usize,
    pub glance_apps: bool,
    pub glance_clear: u8,
    pub updates: bool,
    /// Test versions count as updates too.
    pub update_early: bool,
    /// Where releases are, as owner/name on GitHub.
    pub update_from: String,
    /// When updates were last looked for, in unix seconds.
    pub update_checked: u64,
    pub window: Option<[f32; 2]>,
}

impl Default for Settings {
    fn default() -> Self {
        let col = |key, width, shown| Column { key, width, shown };
        Settings {
            all_drives: true,
            usb: true,
            drives: vec![],
            folders: vec![],
            excluded: vec![],
            skip_hidden: false,
            skip_system: false,
            theme: Theme::Light,
            accent: crate::theme::ACCENTS[0].0.into(),
            zoom: 1.0,
            opts: Opts::default(),
            filter: 0,
            sort: SortKey::Name,
            desc: false,
            folders_first: true,
            columns: vec![
                col(SortKey::Name, 290.0, true),
                col(SortKey::Path, 310.0, true),
                col(SortKey::Size, 90.0, true),
                col(SortKey::Modified, 140.0, true),
                col(SortKey::Ext, 80.0, false),
                col(SortKey::Type, 150.0, false),
                col(SortKey::Created, 150.0, false),
                col(SortKey::Attributes, 80.0, false),
            ],
            status_bar: true,
            filter_bar: true,
            side_list: true,
            side_narrow: false,
            stripes: false,
            compact: false,
            text_size: TEXT_SIZE,
            bookmarks: vec![],
            history: vec![],
            keep_history: true,
            tray: true,
            glass: Glass::Acrylic,
            clear: 50,
            hotkey: false,
            always_admin: false,
            single_click: false,
            space_map: false,
            preview: false,
            quick: SUGGESTED[0],
            glance_results: 50,
            glance_rows: 10,
            glance_apps: true,
            glance_clear: 50,
            updates: true,
            update_early: false,
            update_from: crate::update::project().into(),
            update_checked: 0,
            window: None,
        }
    }
}

fn dir(var: &str) -> Option<PathBuf> {
    // Kept from Swiftfind, the earlier name, so settings and the index carry over.
    Some(PathBuf::from(std::env::var_os(var)?).join("Swiftfind"))
}
pub fn file() -> Option<PathBuf> {
    Some(dir("APPDATA")?.join("settings.json"))
}
/// Where an update's setup is downloaded to.
pub fn updates_dir() -> Option<PathBuf> {
    Some(dir("LOCALAPPDATA")?.join("updates"))
}
pub fn db_file() -> Option<PathBuf> {
    Some(dir("LOCALAPPDATA")?.join("index.db"))
}

/// When the file was last written, as far as this program knows.
static SEEN: Mutex<Option<SystemTime>> = Mutex::new(None);

fn time() -> Option<SystemTime> {
    std::fs::metadata(file()?).ok()?.modified().ok()
}

/// Calls `changed` whenever someone else has changed the file.
pub fn watch(changed: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        let mut told = None;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let now = time();
            if now.is_some() && now != *SEEN.lock() && now != told {
                told = now;
                changed();
            }
        }
    });
}

impl Settings {
    pub fn load() -> Settings {
        let Some(f) = file() else {
            return Settings::default();
        };
        *SEEN.lock() = time();
        let Ok(b) = std::fs::read(&f) else {
            return Settings::default();
        };
        Settings::read(&b).unwrap_or_else(|_| {
            let _ = std::fs::copy(&f, f.with_extension("bad.json"));
            Settings::default()
        })
    }

    /// The file after someone changed it; tells what is wrong if it can't be read.
    pub fn reload() -> Result<Settings, String> {
        let f = file().ok_or("There is no settings file")?;
        *SEEN.lock() = time();
        let b = std::fs::read(&f).map_err(|e| e.to_string())?;
        let s = Settings::read(&b);
        if s.is_err() {
            let _ = std::fs::copy(&f, f.with_extension("bad.json"));
        }
        s
    }

    /// Takes every value that makes sense, and the usual one for the rest.
    fn read(b: &[u8]) -> Result<Settings, String> {
        let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b); // some editors put this first
        let mut v: serde_json::Map<String, serde_json::Value> =
            serde_json::from_slice(b).map_err(|e| e.to_string())?;
        let ok = |v: &serde_json::Map<String, serde_json::Value>| {
            serde_json::from_value::<Settings>(serde_json::Value::Object(v.clone()))
        };
        let mut s = ok(&v);
        if s.is_err() {
            v.retain(|k, x| ok(&[(k.clone(), x.clone())].into_iter().collect()).is_ok());
            s = ok(&v);
        }
        s.map(Settings::tidy).map_err(|e| e.to_string())
    }

    fn tidy(mut self) -> Settings {
        let s = &mut self;
        let usual = Settings::default();
        for d in usual.columns {
            if !s.columns.iter().any(|c| c.key == d.key) {
                s.columns.push(d);
            }
        }
        for c in &mut s.columns {
            c.width = c.width.clamp(40.0, 3000.0);
        }
        s.update_from = crate::update::address(&s.update_from)
            // The project's address before the rename: still our own, so updates keep installing from it.
            .filter(|r| !r.eq_ignore_ascii_case("grigals/swiftfind"))
            .unwrap_or(usual.update_from);
        s.zoom = s
            .zoom
            .clamp(SIZE_LEAST as f32 / 100.0, SIZE_MOST as f32 / 100.0);
        s.clear = s.clear.min(100);
        s.text_size = s.text_size.clamp(*TEXT_SIZES.start(), *TEXT_SIZES.end());
        s.glance_clear = s.glance_clear.min(100);
        s.glance_results = s.glance_results.clamp(1, MOST_RESULTS);
        s.glance_rows = s.glance_rows.clamp(1, 100);
        s.window = s
            .window
            .filter(|w| w.iter().all(|v| v.is_finite()))
            .map(|w| w.map(|v| v.clamp(100.0, 20_000.0)));
        self
    }

    pub fn save(&self) {
        let Some(f) = file() else { return };
        let mut seen = SEEN.lock();
        if time() != *seen {
            return; // changed by someone else; what they wrote is read first
        }
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(b) = serde_json::to_vec_pretty(self) {
            let tmp = f.with_extension("tmp");
            if std::fs::write(&tmp, b).is_ok() {
                let _ = std::fs::rename(tmp, f);
                *seen = time();
            }
        }
    }
    pub fn roots(&self) -> Vec<String> {
        let mut v = if self.all_drives {
            crate::shell::drives(self.usb)
        } else {
            self.drives.clone()
        };
        v.extend(self.folders.iter().cloned());
        let clean: Vec<String> = v
            .iter()
            .map(|r| {
                r.trim()
                    .replace('/', "\\")
                    .trim_end_matches('\\')
                    .to_string()
            })
            .filter(|r| r.len() > 1)
            .collect();
        let mut out: Vec<String> = vec![];
        for r in &clean {
            let f = fold(r);
            // A folder inside another indexed place is already covered.
            let inside = clean.iter().any(|o| {
                let o = fold(o);
                f.len() > o.len() && f.starts_with(&o) && f[o.len()] == b'\\'
            });
            if !inside && !out.iter().any(|o| fold(o) == f) {
                out.push(r.clone());
            }
        }
        out
    }
    pub fn rules(&self) -> Rules {
        Rules {
            excluded: self
                .excluded
                .iter()
                .map(|e| fold(e.trim().replace('/', "\\").trim_end_matches('\\')))
                .filter(|e| !e.is_empty())
                .collect(),
            skip_hidden: self.skip_hidden,
            skip_system: self.skip_system,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_folders(f: &[&str]) -> Settings {
        Settings {
            all_drives: false,
            folders: f.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn roots_are_cleaned_and_not_repeated() {
        assert_eq!(
            with_folders(&[" D:/work/ ", "d:\\WORK", ""]).roots(),
            ["D:\\work"]
        );
    }
    #[test]
    fn folders_inside_another_root_are_dropped() {
        // "D:\\workshop" only shares a prefix with "D:\\work"; it isn't inside it.
        assert_eq!(
            with_folders(&["D:\\work\\a", "D:\\work", "D:\\workshop"]).roots(),
            ["D:\\work", "D:\\workshop"]
        );
    }
    #[test]
    fn old_project_address_becomes_the_new_one() {
        for old in ["grigals/swiftfind", "https://github.com/grigals/Swiftfind/"] {
            let s = Settings {
                update_from: old.into(),
                ..Default::default()
            };
            assert_eq!(s.tidy().update_from, crate::update::project(), "{old}");
        }
        let other = Settings {
            update_from: "someone/fork".into(),
            ..Default::default()
        };
        assert_eq!(other.tidy().update_from, "someone/fork");
    }
    #[test]
    fn excluded_folders_become_rules() {
        let s = Settings {
            excluded: vec!["C:/Temp/".into(), "  ".into()],
            skip_hidden: true,
            ..Default::default()
        };
        let r = s.rules();
        assert_eq!(r.excluded, vec![fold("C:\\Temp")]);
        assert!(r.skip_hidden && !r.skip_system);
    }
    #[test]
    fn glass_goes_from_solid_to_clear() {
        use crate::ui::opacity;
        for usual in [0.35, 0.5, 0.84] {
            assert_eq!(opacity(usual, 0), 1.0);
            assert!((opacity(usual, 50) - usual).abs() < 1e-6);
            let all: Vec<f32> = (0..=100).map(|c| opacity(usual, c)).collect();
            assert!(all.windows(2).all(|w| w[1] < w[0]) && all[100] > 0.0);
            assert_eq!(opacity(usual, 255), all[100]);
        }
    }

    #[test]
    fn a_file_edited_by_hand_is_read_as_far_as_possible() {
        let s = Settings::read(
            "\u{feff}{\"zoom\":9,\"glance_keys\":\"nonsense\",\"glance_rows\":\"x\",\"glance_results\":0,\"stripes\":true,\"new\":1}".as_bytes(),
        )
        .unwrap();
        assert_eq!((s.zoom, s.glance_rows, s.glance_results), (2.0, 10, 1));
        assert!(s.stripes && s.quick == SUGGESTED[0]);
        let old = Settings::read(br#"{"quick":"AltSpace"}"#).unwrap();
        assert_eq!(old.quick.to_string(), "Alt+Space");
        assert!(Settings::read(b"{\"zoom\": 1,").is_err());
    }

    #[test]
    fn glass_from_before_the_choice_is_kept() {
        let read = |j: &str| serde_json::from_str::<Settings>(j).unwrap().glass;
        assert_eq!(read(r#"{"glass":true}"#), Glass::Acrylic);
        assert_eq!(read(r#"{"glass":false}"#), Glass::Off);
        assert_eq!(read(r#"{"glass":"deep_mica"}"#), Glass::DeepMica);
        let s = Settings {
            glass: Glass::Mica,
            ..Settings::default()
        };
        assert!(
            serde_json::to_string(&s)
                .unwrap()
                .contains(r#""glass":"mica""#)
        );
        // Anything else leaves the usual one, as for other settings.
        assert_eq!(
            Settings::read(br#"{"glass":"frosted"}"#).unwrap().glass,
            Glass::Acrylic
        );
    }

    #[test]
    fn keeps_running_unless_told_otherwise() {
        // Files from before this became the default say `tray`.
        let old: Settings = serde_json::from_str(r#"{"tray":false}"#).unwrap();
        assert!(old.tray && old.glass == Glass::Acrylic);
        let off: Settings = serde_json::from_str(r#"{"keep_running":false}"#).unwrap();
        assert!(!off.tray);
    }
    #[test]
    fn survives_saving_and_missing_fields() {
        let s = Settings {
            zoom: 1.5,
            theme: Theme::Dark,
            ..with_folders(&["D:\\x"])
        };
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), s);
        assert_eq!(
            serde_json::from_str::<Settings>("{}").unwrap(),
            Settings::default()
        );
    }
}

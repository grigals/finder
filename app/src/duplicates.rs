//! Looks for files with the same contents in chosen folders, and removes the ones that are not wanted.
use crate::index::{ATTR_DIR, Meta, fold};
use crate::journal::{AWAY, identity};
use crate::same::{Meter, matches};
use crate::shell;
use crate::walk::{Rules, list, long_path, stat};
use rayon::prelude::*;
use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_OPEN_NO_RECALL, FILE_SHARE_DELETE, FILE_SHARE_READ,
};

/// What to look for.
#[derive(Clone, Default)]
pub struct Want {
    pub folders: Vec<String>,
    pub skip: Vec<String>,
    /// Smaller files are left out.
    pub least: u64,
    /// Extensions in lower case, separated by semicolons; empty for all.
    pub kinds: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Copy {
    pub path: String,
    pub modified: u32,
    /// In a place where programs may need every copy.
    pub delicate: bool,
}

/// Files with the same contents.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub size: u64,
    pub copies: Vec<Copy>,
}

impl Group {
    /// The space that all but one copy take.
    pub fn wasted(&self) -> u64 {
        self.size * (self.copies.len() as u64).saturating_sub(1)
    }
}

#[derive(Default)]
pub struct Report {
    /// The most wasted space first.
    pub groups: Vec<Group>,
    pub files: usize,
    /// Online-only files that were not compared.
    pub away: usize,
    /// Files and folders that couldn't be read.
    pub unread: usize,
}

/// How far a scan is.
#[derive(Default)]
pub struct Progress {
    pub cancel: AtomicBool,
    pub found: AtomicUsize,
    pub comparing: AtomicBool,
    pub meter: Meter,
}

/// A copy in a group: where each is in its list.
pub type At = (usize, usize);

/// Google's own documents are only links, and Windows' folders are nobody's copies.
const LINKS: [&str; 13] = [
    "gdoc", "gsheet", "gslides", "gdraw", "gform", "gmap", "gsite", "gjam", "gscript", "gtable",
    "glink", "gnote", "gvid",
];
const NEVER: [&str; 2] = ["$recycle.bin", "system volume information"];

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map_or(String::new(), |e| e.1.to_lowercase())
}

/// A folder as typed, the way the rest of the program writes it.
pub fn tidy(folder: &str) -> String {
    folder
        .trim()
        .trim_matches('"')
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_string()
}

/// Whether a folder can be looked through.
pub fn usable(folder: &str) -> bool {
    shell::safe_path(folder) && stat(folder).is_some_and(|m| m.attr & ATTR_DIR != 0)
}

/// Programs, Windows and projects often need each of their copies.
fn delicate(path: &str, places: &[Vec<u8>]) -> bool {
    let f = fold(path);
    places
        .iter()
        .any(|p| f.starts_with(p) && f.get(p.len()) == Some(&b'\\'))
        || path.split('\\').any(|part| {
            ["node_modules", ".git", ".svn", ".hg", "site-packages"]
                .iter()
                .any(|d| part.eq_ignore_ascii_case(d))
        })
}

fn delicate_places() -> Vec<Vec<u8>> {
    [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "ProgramData",
        "APPDATA",
        "LOCALAPPDATA",
    ]
    .iter()
    .filter_map(|v| std::env::var(v).ok())
    .map(|p| fold(p.trim_end_matches('\\')))
    .filter(|p| p.len() > 3)
    .collect()
}

/// Folders and files in a folder, and whether that is all of them.
type Listed = (Vec<String>, Vec<(String, Meta)>, bool);

/// Every file below the folders, each once, and how many folders couldn't be read.
fn files(want: &Want, p: &Progress) -> Option<(Vec<(String, Meta)>, usize)> {
    let rules = Rules {
        excluded: want.skip.iter().map(|s| fold(&tidy(s))).collect(),
        ..Default::default()
    };
    // A folder inside another chosen one would be listed twice.
    let mut seen = HashSet::new();
    let mut next: Vec<String> = want.folders.iter().map(|f| tidy(f)).collect();
    next.retain(|f| rules.allows(f, 0));
    let mut out = vec![];
    let mut unread = 0;
    while !next.is_empty() {
        // Upper and lower case only: folders may differ in accents.
        next.retain(|d| seen.insert(d.to_lowercase()));
        let found: Vec<Listed> = next
            .par_iter()
            .map_init(Vec::new, |buf, dir| {
                let (mut dirs, mut files) = (vec![], vec![]);
                if p.cancel.load(Relaxed) {
                    return (dirs, files, true);
                }
                let all = list(dir, buf, |name, meta, descend| {
                    let name = String::from_utf16_lossy(name);
                    let path = format!("{dir}\\{name}");
                    if !rules.allows(&path, meta.attr) {
                    } else if meta.attr & ATTR_DIR != 0 {
                        if descend && !NEVER.contains(&name.to_lowercase().as_str()) {
                            dirs.push(path);
                        }
                    } else {
                        let ext = extension(&name);
                        if meta.size >= want.least.max(1)
                            && !LINKS.contains(&ext.as_str())
                            && (want.kinds.is_empty() || want.kinds.split(';').any(|k| k == ext))
                        {
                            files.push((path, meta));
                        }
                    }
                });
                p.found.fetch_add(files.len(), Relaxed);
                (dirs, files, all)
            })
            .collect();
        next.clear();
        for (d, f, all) in found {
            next.extend(d);
            out.extend(f);
            unread += !all as usize;
        }
        if p.cancel.load(Relaxed) {
            return None;
        }
    }
    Some((out, unread))
}

/// Looks for equal files. `None` when cancelled.
pub fn find(want: &Want, p: &Progress) -> Option<Report> {
    let (files, unread) = files(want, p)?;
    p.comparing.store(true, Relaxed);
    let m = matches(
        files.len(),
        |k| files[k].1.size,
        |k| files[k].0.clone(),
        &p.cancel,
        &p.meter,
    )?;
    let places = delicate_places();
    let mut groups: Vec<Group> = m
        .groups
        .iter()
        .map(|g| {
            let size = files[g[0]].1.size;
            let mut copies: Vec<Copy> = g
                .iter()
                // A folder's list can be behind what the file itself says.
                .filter_map(|&k| Some((k, stat(&files[k].0)?)))
                .filter(|(_, now)| now.size == size)
                .map(|(k, now)| Copy {
                    delicate: delicate(&files[k].0, &places),
                    path: files[k].0.clone(),
                    modified: now.mtime,
                })
                .collect();
            copies.sort_by_cached_key(|c| c.path.to_lowercase());
            Group { size, copies }
        })
        .filter(|g| g.copies.len() > 1)
        .collect();
    groups.sort_by(|a, b| (b.wasted(), &a.copies[0].path).cmp(&(a.wasted(), &b.copies[0].path)));
    Some(Report {
        groups,
        files: files.len(),
        away: m.away,
        unread: unread + m.unread,
    })
}

/// Which copies to keep.
#[derive(Clone, PartialEq, Debug)]
pub enum Keep {
    Newest,
    Oldest,
    ShortestPath,
    /// All in this folder; groups with none there are left alone.
    In(String),
    /// Those not named like a copy of another, such as `photo (1).jpg` or `photo - Copy.jpg` beside `photo.jpg`.
    Originals,
    /// Those whose names don't match any of these patterns, separated by semicolons, where `*` is any text and `?`
    /// one character.
    Unlike(String),
}

/// Extensions as typed, such as `.exe, *.dll; msi`, in the form [`Want::kinds`] takes.
pub fn extensions(typed: &str) -> String {
    let parts = typed.split([';', ',', ' ']).map(|e| {
        e.trim()
            .trim_start_matches('*')
            .trim_start_matches('.')
            .to_lowercase()
    });
    let mut seen = HashSet::new();
    let v: Vec<String> = parts
        .filter(|e| !e.is_empty() && seen.insert(e.clone()))
        .collect();
    v.join(";")
}

/// The part of a path after the last backslash.
fn file_name(path: &str) -> &str {
    path.rsplit('\\').next().unwrap_or(path)
}

/// The word for "copy" that Windows Explorer puts after " - " in its main languages, in lower case.
const COPY_WORDS: [&str; 18] = [
    "copy",
    "kopie",
    "copie",
    "copia",
    "cópia",
    "kopia",
    "kopio",
    "kopi",
    "kopya",
    "kópia",
    "másolat",
    "копия",
    "копія",
    "αντίγραφο",
    "コピー",
    "副本",
    "복사본",
    "העתק",
];

/// A name in lower case, split into the part before the last dot and the extension; `.gitignore` is all stem.
fn stem_and_ext(name: &str) -> (String, String) {
    let n = name.to_lowercase();
    match n.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.into(), e.into()),
        _ => (n, String::new()),
    }
}

fn digits(t: &str) -> bool {
    !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit())
}

/// `2nd`, `3rd`, `14th` and the like.
fn ordinal(t: &str) -> bool {
    ["st", "nd", "rd", "th"]
        .iter()
        .any(|s| t.strip_suffix(s).is_some_and(digits))
}

/// True for names that say by themselves that they are a copy:
/// - `photo (1).jpg`, `photo(1).jpg`: browsers, Windows "Keep both", Google Drive, KDE.
/// - `photo - Copy.jpg`, `photo - Copy (2).jpg`, `photo - Kopie.jpg`: Windows Explorer, in its languages.
/// - `Copy of photo.jpg`, `Copy (2) of photo.jpg`: older Windows.
/// - `photo (copy).jpg`, `photo (another copy).jpg`, `photo (3rd copy).jpg`, `photo (copy 2).jpg`: GNOME Files.
/// - `photo (Ann's conflicted copy 2026-04-15).jpg`: Dropbox and Nextcloud.
/// - `photo.sync-conflict-20260415-101010-ABCDEFG.jpg`: Syncthing.
pub fn copy_named(name: &str) -> bool {
    let (stem, _) = stem_and_ext(name);
    let s = stem.trim_end();
    if s.contains("conflicted copy") || name.to_lowercase().contains(".sync-conflict-") {
        return true;
    }
    if let Some(inner) = s.strip_suffix(')')
        && let Some((before, tag)) = inner.rsplit_once('(')
        && !before.trim().is_empty()
    {
        let tag = tag.trim();
        let gnome = tag == "copy"
            || tag == "another copy"
            || tag.strip_prefix("copy ").is_some_and(digits)
            || tag.strip_suffix(" copy").is_some_and(ordinal);
        if digits(tag) || gnome {
            return true;
        }
    }
    if let Some((before, tail)) = s.rsplit_once(" - ")
        && !before.trim().is_empty()
    {
        let word = match tail.rsplit_once(" (") {
            Some((w, n)) if n.strip_suffix(')').is_some_and(digits) => w,
            _ => tail,
        };
        if COPY_WORDS.contains(&word) {
            return true;
        }
    }
    if let Some(rest) = s.strip_prefix("copy ") {
        let rest = match rest.strip_prefix('(').and_then(|r| r.split_once(") ")) {
            Some((n, r)) if digits(n) => r,
            _ => rest,
        };
        if rest
            .strip_prefix("of ")
            .is_some_and(|r| !r.trim().is_empty())
        {
            return true;
        }
    }
    false
}

/// True when `name` is `other` with something added before the extension after a space, dash, underscore, bracket or
/// dot, as copies are named where no rule above fits: `photo 2.jpg` and `photo copy.jpg` (macOS),
/// `photo-LAPTOP.jpg` (OneDrive, with the computer's name), `photo_1.jpg`, `photo (Case Conflict).jpg`.
fn named_after(name: &str, other: &str) -> bool {
    let (s, e) = stem_and_ext(name);
    let (os, oe) = stem_and_ext(other);
    e == oe
        && !os.trim().is_empty()
        && s.strip_prefix(os.as_str())
            .and_then(|r| r.chars().next())
            .is_some_and(|c| " -_(.~".contains(c))
}

/// Whether a name matches a pattern where `*` is any text and `?` one character, ignoring case.
pub fn like(name: &str, pattern: &str) -> bool {
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let p: Vec<char> = pattern.trim().to_lowercase().chars().collect();
    let (mut i, mut j) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while i < n.len() {
        if j < p.len() && (p[j] == '?' || p[j] == n[i]) {
            i += 1;
            j += 1;
        } else if j < p.len() && p[j] == '*' {
            star = Some((j, i));
            j += 1;
        } else if let Some((sj, si)) = star {
            j = sj + 1;
            i = si + 1;
            star = Some((sj, si + 1));
        } else {
            return false;
        }
    }
    p[j..].iter().all(|&c| c == '*')
}

/// The copies a rule would remove. At least one of each group is never among them, and neither are delicate ones.
pub fn choose(groups: &[Group], keep: &Keep) -> HashSet<At> {
    let mut out = HashSet::new();
    for (g, group) in groups.iter().enumerate() {
        let c = &group.copies;
        let short = |k: usize| (c[k].path.chars().count(), c[k].path.as_str());
        let all = 0..c.len();
        let kept: Vec<usize> = match keep {
            Keep::Newest => {
                let k = all.min_by_key(|&k| (std::cmp::Reverse(c[k].modified), short(k)));
                k.into_iter().collect()
            }
            Keep::Oldest => all
                .min_by_key(|&k| (c[k].modified, short(k)))
                .into_iter()
                .collect(),
            Keep::ShortestPath => all.min_by_key(|&k| short(k)).into_iter().collect(),
            Keep::In(dir) => {
                let dir = tidy(dir).to_lowercase() + "\\";
                all.filter(|&k| c[k].path.to_lowercase().starts_with(&dir))
                    .collect()
            }
            Keep::Originals => {
                let names: Vec<&str> = c.iter().map(|x| file_name(&x.path)).collect();
                all.filter(|&k| {
                    !copy_named(names[k]) && !names.iter().any(|o| named_after(names[k], o))
                })
                .collect()
            }
            Keep::Unlike(patterns) => {
                let ps: Vec<&str> = patterns
                    .split(';')
                    .filter(|p| !p.trim().is_empty())
                    .collect();
                let hit = |k: usize| ps.iter().any(|p| like(file_name(&c[k].path), p));
                if ps.is_empty() {
                    vec![]
                } else {
                    all.filter(|&k| !hit(k)).collect()
                }
            }
        };
        if !kept.is_empty() {
            out.extend(
                (0..c.len())
                    .filter(|k| !kept.contains(k) && !c[*k].delicate)
                    .map(|k| (g, k)),
            );
        }
    }
    out
}

#[derive(Default, Debug)]
pub struct Outcome {
    pub removed: HashSet<At>,
    /// What was left alone, and why.
    pub left: Vec<(String, String)>,
    /// Nothing more was done after this.
    pub stopped: Option<String>,
}

/// Opens a file that stays as it is until it is closed: nobody can write to it, nor move it unless `movable`.
fn hold(c: &Copy, size: u64, movable: bool) -> Result<File, String> {
    let m = std::fs::symlink_metadata(long_path(&c.path)).map_err(|_| "It is gone")?;
    if m.file_attributes() & AWAY != 0 {
        return Err("It is online-only now".into());
    }
    let same = stat(&c.path).is_some_and(|m| m.size == size && m.mtime == c.modified);
    if !m.is_file() || !same {
        return Err("It has changed since the scan".into());
    }
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | if movable { FILE_SHARE_DELETE } else { 0 })
        .custom_flags(FILE_FLAG_OPEN_NO_RECALL)
        .open(long_path(&c.path))
        .map_err(|_| "It can't be read or is in use".into())
}

/// Fills as much of the buffer as there is.
fn fill(f: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

fn equal(a: &mut File, b: &mut File, cancel: &AtomicBool) -> Result<bool, String> {
    let wrong = |_| "It can't be read".to_string();
    a.rewind().map_err(wrong)?;
    b.rewind().map_err(wrong)?;
    let (mut x, mut y) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        if cancel.load(Relaxed) {
            return Err("Cancelled".into());
        }
        let n = fill(a, &mut x).map_err(wrong)?;
        let m = fill(b, &mut y).map_err(wrong)?;
        if n != m || x[..n] != y[..m] {
            return Ok(false);
        }
        if n == 0 {
            return Ok(true);
        }
    }
}

/// Hands each chosen copy to `recycle`, after comparing it byte by byte with one that stays. In the groups in `whole`,
/// which the person chose to remove entirely, every copy may go; each is only checked to be unchanged since the scan.
pub fn remove(
    groups: &[Group],
    chosen: &HashSet<At>,
    whole: &HashSet<usize>,
    cancel: &AtomicBool,
    done: &AtomicUsize,
    recycle: impl Fn(&str) -> Result<(), String>,
) -> Outcome {
    let mut out = Outcome::default();
    for (g, group) in groups.iter().enumerate() {
        let (go, stay): (Vec<usize>, Vec<usize>) =
            (0..group.copies.len()).partition(|&k| chosen.contains(&(g, k)));
        if go.is_empty() {
            continue;
        }
        if stay.is_empty() && whole.contains(&g) {
            for k in go {
                if cancel.load(Relaxed) {
                    return out;
                }
                let c = &group.copies[k];
                match last(c, group.size, &recycle) {
                    Ok(()) => {
                        out.removed.insert((g, k));
                    }
                    Err(why) => out.left.push((c.path.clone(), why)),
                }
                done.fetch_add(1, Relaxed);
            }
            continue;
        }
        // Held until the group is done, so that the copy that stays can't go meanwhile, by whatever name.
        let mut kept = stay.iter().find_map(|&k| {
            let c = &group.copies[k];
            Some((c, hold(c, group.size, false).ok()?))
        });
        for k in go {
            if cancel.load(Relaxed) {
                return out;
            }
            let c = &group.copies[k];
            let result = match &mut kept {
                None => Err("No unchanged copy would be left".to_string()),
                Some((stays, f)) => one(c, stays, f, group.size, cancel, &recycle),
            };
            match result {
                Ok(()) => {
                    out.removed.insert((g, k));
                    if let Some((stays, _)) = &kept
                        && stat(&stays.path).is_none()
                    {
                        out.stopped = Some(format!(
                            "{} can't be found any more. Look in the Recycle Bin.",
                            stays.path
                        ));
                        return out;
                    }
                }
                Err(why) => out.left.push((c.path.clone(), why)),
            }
            done.fetch_add(1, Relaxed);
        }
    }
    out
}

/// Removes a copy that has no other copy left to compare with.
fn last(c: &Copy, size: u64, recycle: &impl Fn(&str) -> Result<(), String>) -> Result<(), String> {
    let f = hold(c, size, true)?;
    recycle(&c.path)?;
    drop(f);
    if stat(&c.path).is_some() {
        return Err("Windows didn't move it".into());
    }
    Ok(())
}

fn one(
    c: &Copy,
    stays: &Copy,
    kept: &mut File,
    size: u64,
    cancel: &AtomicBool,
    recycle: &impl Fn(&str) -> Result<(), String>,
) -> Result<(), String> {
    let mut f = hold(c, size, true)?;
    let id = |p: &str| identity(p).map(|i| i.0).filter(|i| i.1 != 0);
    if id(&c.path).is_some() && id(&c.path) == id(&stays.path) {
        return Err("It is the same file as the one that stays".into());
    }
    if !equal(&mut f, kept, cancel)? {
        return Err("It is not the same as the one that stays".into());
    }
    recycle(&c.path)?;
    drop(f);
    if stat(&c.path).is_some() {
        return Err("Windows didn't move it".into());
    }
    Ok(())
}

impl Report {
    /// Takes out what was removed, and groups that have no duplicates any more.
    pub fn without(&self, gone: &HashSet<At>) -> Report {
        let groups = self.groups.iter().enumerate().map(|(g, group)| {
            let left = group.copies.iter().enumerate();
            Group {
                size: group.size,
                copies: left
                    .filter(|(k, _)| !gone.contains(&(g, *k)))
                    .map(|(_, c)| c.clone())
                    .collect(),
            }
        });
        Report {
            groups: groups.filter(|g| g.copies.len() > 1).collect(),
            ..*self
        }
    }

    pub fn csv(&self, chosen: &HashSet<At>) -> String {
        let mut out = String::from("\u{FEFF}Group,Path,Size,Date Modified,Selected\r\n");
        for (g, group) in self.groups.iter().enumerate() {
            for (k, c) in group.copies.iter().enumerate() {
                out.push_str(&format!(
                    "{},\"{}\",{},\"{}\",{}\r\n",
                    g + 1,
                    c.path.replace('"', "\"\""),
                    group.size,
                    shell::date(c.modified),
                    if chosen.contains(&(g, k)) { "yes" } else { "" }
                ));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Temp(PathBuf);
    impl Temp {
        fn new(tag: &str) -> Temp {
            let d =
                std::env::temp_dir().join(format!("swiftfind-dup-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Temp(d)
        }
        fn file(&self, name: &str, text: impl AsRef<[u8]>) -> String {
            let p = self.0.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
            p.to_string_lossy().into_owned()
        }
        fn path(&self, name: &str) -> String {
            self.0
                .join(name)
                .to_string_lossy()
                .trim_end_matches('\\')
                .to_string()
        }
        fn want(&self, folders: &[&str]) -> Want {
            Want {
                folders: folders.iter().map(|f| self.path(f)).collect(),
                ..Default::default()
            }
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scan(w: &Want) -> Report {
        find(w, &Progress::default()).unwrap()
    }
    fn names(r: &Report) -> Vec<Vec<String>> {
        let name = |c: &Copy| c.path.rsplit('\\').next().unwrap().to_string();
        r.groups
            .iter()
            .map(|g| g.copies.iter().map(name).collect())
            .collect()
    }
    fn delete(p: &str) -> Result<(), String> {
        std::fs::remove_file(p).map_err(|e| e.to_string())
    }
    fn run(r: &Report, chosen: &HashSet<At>) -> Outcome {
        remove(
            &r.groups,
            chosen,
            &HashSet::new(),
            &AtomicBool::new(false),
            &AtomicUsize::new(0),
            delete,
        )
    }

    #[test]
    fn finds_across_folders() {
        let t = Temp::new("find");
        t.file("a\\one.txt", "small");
        t.file("b\\deep\\two.txt", "small");
        t.file("a\\big1.bin", [7u8; 50_000]);
        t.file("b\\big2.bin", [7u8; 50_000]);
        t.file("b\\other.bin", [8u8; 50_000]);
        t.file("c\\three.txt", "small");
        t.file("a\\empty1", "");
        t.file("a\\empty2", "");
        let r = scan(&t.want(&["a", "b"]));
        assert_eq!(
            names(&r),
            [["big1.bin", "big2.bin"], ["one.txt", "two.txt"]]
        );
        assert_eq!((r.groups[0].wasted(), r.unread, r.away), (50_000, 0, 0));
    }
    #[test]
    fn overlapping_folders_and_links_are_one_file() {
        let t = Temp::new("overlap");
        let a = t.file("a\\in\\x.txt", "once");
        std::fs::hard_link(a, t.0.join("a\\link.txt")).unwrap();
        let mut w = t.want(&["", "a", "a\\in"]);
        w.folders
            .push(t.path("a").to_uppercase().replace('\\', "/") + "/");
        let r = scan(&w);
        assert!(r.groups.is_empty());
        assert_eq!(r.files, 2);
    }
    #[test]
    fn leaves_out_what_was_asked() {
        let t = Temp::new("rules");
        for d in ["a", "skip", "$RECYCLE.BIN"] {
            t.file(&format!("{d}\\x.txt"), "0123456789");
            t.file(&format!("{d}\\x.jpg"), "0123456789");
            t.file(&format!("{d}\\x.gdoc"), "0123456789");
            t.file(&format!("{d}\\s.txt"), "012");
        }
        let mut w = t.want(&[""]);
        w.skip = vec![t.path("skip") + "\\"];
        assert_eq!(names(&scan(&w)), [["x.jpg", "x.txt"]]);
        w.skip.clear();
        w.kinds = extensions(".TXT, *.md");
        w.least = 5;
        assert_eq!(names(&scan(&w)), [["x.txt", "x.txt"]]);
        assert_eq!(scan(&t.want(&["missing"])).unread, 1);
    }
    #[test]
    fn can_be_cancelled() {
        let t = Temp::new("cancel");
        t.file("x", "a");
        let p = Progress::default();
        p.cancel.store(true, Relaxed);
        assert!(find(&t.want(&[""]), &p).is_none());
    }

    fn group(copies: &[(&str, u32, bool)]) -> Group {
        Group {
            size: 10,
            copies: copies
                .iter()
                .map(|&(p, modified, delicate)| Copy {
                    path: p.into(),
                    modified,
                    delicate,
                })
                .collect(),
        }
    }
    fn set(v: &[At]) -> HashSet<At> {
        v.iter().copied().collect()
    }

    #[test]
    fn rules_choose() {
        let g = [
            group(&[
                ("D:\\long\\a", 5, false),
                ("D:\\b", 3, false),
                ("D:\\Pics\\c", 9, false),
            ]),
            group(&[("D:\\x", 1, false), ("D:\\y", 1, false)]),
        ];
        assert_eq!(choose(&g, &Keep::Newest), set(&[(0, 0), (0, 1), (1, 1)]));
        assert_eq!(choose(&g, &Keep::Oldest), set(&[(0, 0), (0, 2), (1, 1)]));
        assert_eq!(
            choose(&g, &Keep::ShortestPath),
            set(&[(0, 0), (0, 2), (1, 1)])
        );
        let dir = Keep::In("d:\\pics\\".into());
        assert_eq!(choose(&g, &dir), set(&[(0, 0), (0, 1)]));
        assert!(choose(&g, &Keep::In("D:\\Pic".into())).is_empty());
    }
    #[test]
    fn rules_by_name() {
        let g = [
            group(&[
                ("D:\\a\\photo (1).jpg", 1, false),
                ("D:\\b\\photo.jpg", 1, false),
                ("D:\\c\\photo (12).jpg", 1, false),
            ]),
            // All are named like copies, so it can't tell and none is chosen.
            group(&[("D:\\x (1)", 1, false), ("D:\\y (2)", 1, false)]),
            group(&[("D:\\Copy of z.txt", 1, false), ("D:\\z.txt", 1, false)]),
            // macOS and OneDrive copies are known by the original beside them.
            group(&[
                ("D:\\IMG_0321 2.JPG", 1, false),
                ("D:\\Mac\\IMG_0321.jpg", 1, false),
                ("D:\\IMG_0321 copy.JPG", 1, false),
            ]),
            group(&[
                ("D:\\Report-LAPTOP7.docx", 1, false),
                ("D:\\Report.docx", 1, false),
            ]),
            // Without the original, "Chapter 2" is a name of its own and "Chapter 12" is not one of "Chapter 1".
            group(&[("D:\\Chapter 2.pdf", 1, false), ("D:\\Other.pdf", 1, false)]),
            group(&[
                ("D:\\Chapter 1.pdf", 1, false),
                ("D:\\Chapter 12.pdf", 1, false),
            ]),
            // A copy of a copy goes, and the first copy stays when there is no original.
            group(&[
                ("D:\\a\\notes copy.txt", 1, false),
                ("D:\\b\\notes copy 2.txt", 1, false),
            ]),
        ];
        assert_eq!(
            choose(&g, &Keep::Originals),
            set(&[(0, 0), (0, 2), (2, 0), (3, 0), (3, 2), (4, 0), (7, 1)])
        );
        let copy_of = Keep::Unlike("copy of *; * (1).*".into());
        assert_eq!(choose(&g, &copy_of), set(&[(0, 0), (2, 0)]));
        assert!(choose(&g, &Keep::Unlike(" ; ".into())).is_empty());
    }
    #[test]
    fn names_and_patterns() {
        for n in [
            "a (1).jpg",
            "a(2).jpg",
            "notes (12)",
            "a.b (3).txt",
            "photo - Copy.jpg",
            "photo - Copy (2).jpg",
            "Photo - Kopie.JPG",
            "photo - copie (3).png",
            "rapport - Cópia.docx",
            "Copy of photo.jpg",
            "Copy (2) of photo.jpg",
            "photo (copy).jpg",
            "photo (another copy).jpg",
            "photo (3rd copy).jpg",
            "photo (22nd copy).jpg",
            "photo (copy 2).jpg",
            "Budget (Ann's conflicted copy 2026-04-15).xlsx",
            "Budget (conflicted copy 2026-04-15 101010).xlsx",
            "a.sync-conflict-20260415-101010-ABCDEFG.txt",
        ] {
            assert!(copy_named(n), "{n}");
        }
        for n in [
            "(1).jpg",
            "a (x).jpg",
            "a ().jpg",
            "a (1) b.jpg",
            "a.jpg",
            "a (1).jpg.bak",
            "IMG_0321 2.jpg",
            "Hard copy.pdf",
            "Report-LAPTOP.docx",
            " - Copy.jpg",
            "Copy of .jpg",
            "Copyright notice.txt",
            "Live - Encore.mp3",
            "photo (copy x).jpg",
            "photo (copies).jpg",
        ] {
            assert!(!copy_named(n), "{n}");
        }
        assert!(named_after("photo 2.jpg", "Photo.JPG") && named_after("a-PC.docx", "a.docx"));
        assert!(named_after("a_1.txt", "a.txt") && named_after("a (Case Conflict).txt", "a.txt"));
        for (n, o) in [
            ("a.txt", "a.txt"),
            ("ab.txt", "a.txt"),
            ("a 2.png", "a.jpg"),
            ("x 2.txt", ".txt"),
            ("Chapter 12.pdf", "Chapter 1.pdf"),
        ] {
            assert!(!named_after(n, o), "{n} after {o}");
        }
        assert!(like("Photo (1).JPG", "* (?).jpg"));
        assert!(like("Copy of a", "copy of *") && like("abc", "a*c") && like("abc", "*"));
        assert!(!like("abc", "a?") && !like("abcd", "a*c") && !like("", "?"));
        assert_eq!(extensions(" .EXE, *.dll;msi exe"), "exe;dll;msi");
    }
    #[test]
    fn whole_groups_go_only_when_asked() {
        let t = Temp::new("whole");
        t.file("a", "same");
        t.file("b", "same");
        let r = scan(&t.want(&[""]));
        let all = set(&[(0, 0), (0, 1)]);
        let go = |whole: &[usize]| {
            remove(
                &r.groups,
                &all,
                &whole.iter().copied().collect(),
                &AtomicBool::new(false),
                &AtomicUsize::new(0),
                delete,
            )
        };
        assert!(go(&[1]).removed.is_empty());
        t.file("b", "longer");
        let o = go(&[0]);
        assert_eq!(o.removed, set(&[(0, 0)]));
        assert_eq!(o.left[0].1, "It has changed since the scan");
        assert!(!t.0.join("a").exists() && t.0.join("b").exists());
    }
    #[test]
    fn rules_keep_delicate_ones() {
        let g = [group(&[
            ("C:\\Program Files\\a", 1, true),
            ("D:\\b", 2, false),
            ("D:\\c", 3, false),
        ])];
        assert_eq!(choose(&g, &Keep::Newest), set(&[(0, 1)]));
        let places = [fold("C:\\Windows")];
        assert!(delicate("c:\\windows\\x", &places));
        assert!(!delicate("C:\\Windows2\\x", &places));
        assert!(delicate("D:\\app\\Node_Modules\\x", &[]));
    }

    #[test]
    fn removes_and_keeps_one() {
        let t = Temp::new("remove");
        for n in ["a", "b", "c"] {
            t.file(n, "same");
        }
        let r = scan(&t.want(&[""]));
        let o = run(&r, &set(&[(0, 0), (0, 2)]));
        assert_eq!(o.removed, set(&[(0, 0), (0, 2)]));
        assert!(o.left.is_empty() && o.stopped.is_none());
        assert!(t.0.join("b").exists() && !t.0.join("a").exists());
        assert!(r.without(&o.removed).groups.is_empty());
        assert_eq!(r.without(&set(&[(0, 0)])).groups[0].copies.len(), 2);
    }
    #[test]
    fn never_removes_the_last() {
        let t = Temp::new("last");
        t.file("a", "same");
        t.file("b", "same");
        let r = scan(&t.want(&[""]));
        let o = run(&r, &set(&[(0, 0), (0, 1)]));
        assert!(o.removed.is_empty() && o.left.len() == 2);
        // The one that was to stay has gone since.
        std::fs::remove_file(t.0.join("a")).unwrap();
        let o = run(&r, &set(&[(0, 1)]));
        assert!(o.removed.is_empty() && t.0.join("b").exists());
    }
    #[test]
    fn changed_files_are_left_alone() {
        let t = Temp::new("changed");
        t.file("a", "same");
        let b = t.file("b", "same");
        let r = scan(&t.want(&[""]));
        let when = std::fs::metadata(&b).unwrap().modified().unwrap();
        t.file("b", "sama");
        let f = File::options().write(true).open(&b).unwrap();
        f.set_modified(when).unwrap(); // only its contents tell
        drop(f);
        for chosen in [(0, 0), (0, 1)] {
            let o = run(&r, &set(&[chosen]));
            assert!(o.removed.is_empty() && o.left.len() == 1);
        }
        t.file("b", "longer");
        assert_eq!(
            run(&r, &set(&[(0, 1)])).left[0].1,
            "It has changed since the scan"
        );
    }
    #[test]
    fn the_same_file_is_no_copy() {
        let t = Temp::new("link");
        let a = t.file("a", "same");
        let b = t.path("b");
        std::fs::hard_link(&a, &b).unwrap();
        let m = stat(&a).unwrap().mtime;
        let r = Report {
            groups: vec![Group {
                size: 4,
                copies: [&a, &b]
                    .map(|p| Copy {
                        path: p.clone(),
                        modified: m,
                        delicate: false,
                    })
                    .to_vec(),
            }],
            ..Default::default()
        };
        assert!(run(&r, &set(&[(0, 1)])).removed.is_empty());
        // Even where files have no numbers, the one that stays can't be moved.
        let _kept = hold(&r.groups[0].copies[0], 4, false).unwrap();
        assert!(std::fs::remove_file(&a).is_err());
    }
    #[test]
    fn failures_are_told() {
        let t = Temp::new("fail");
        t.file("a", "same");
        t.file("b", "same");
        let r = scan(&t.want(&[""]));
        let go = |f: &dyn Fn(&str) -> Result<(), String>| {
            remove(
                &r.groups,
                &set(&[(0, 1)]),
                &HashSet::new(),
                &AtomicBool::new(false),
                &AtomicUsize::new(0),
                f,
            )
        };
        assert_eq!(go(&|_| Err("no".into())).left[0].1, "no");
        assert_eq!(go(&|_| Ok(())).left[0].1, "Windows didn't move it");
        // Someone is writing to it.
        let _busy = File::options().append(true).open(t.0.join("b")).unwrap();
        assert!(run(&r, &set(&[(0, 1)])).removed.is_empty());
    }
    #[test]
    fn writes_csv() {
        let r = Report {
            groups: vec![group(&[("D:\\a,b", 0, false), ("D:\\c", 0, false)])],
            ..Default::default()
        };
        let c = r.csv(&set(&[(0, 1)]));
        assert!(c.contains("1,\"D:\\a,b\",10,") && c.trim_end().ends_with(",yes"));
        assert_eq!(c.lines().count(), 3);
    }
    /// Leaves a small file in the Recycle Bin.
    #[test]
    #[ignore]
    fn recycles_for_real() {
        let t = Temp::new("bin");
        t.file("a", "same");
        t.file("b", "same");
        let r = scan(&t.want(&[""]));
        let s = crate::recycle::Shell::new();
        let o = remove(
            &r.groups,
            &set(&[(0, 1)]),
            &HashSet::new(),
            &AtomicBool::new(false),
            &AtomicUsize::new(0),
            |p| s.recycle(p),
        );
        assert_eq!(o.removed.len(), 1, "{o:?}");
        assert!(t.0.join("a").exists() && !t.0.join("b").exists());
    }
}

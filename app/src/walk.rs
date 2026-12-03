//! Reads folders in parallel with the bulk directory API (no administrator rights needed).
use crate::index::{ATTR_DIR, ATTR_HIDDEN, ATTR_SYSTEM, Chunk, Meta, NONE, filetime_to_unix};
use parking_lot::{Condvar, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::*};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn long_path(s: &str) -> String {
    let s = if s.ends_with(':') {
        format!("{s}\\")
    } else {
        s.to_string()
    };
    if s.starts_with("\\\\?\\") {
        s
    } else if let Some(rest) = s.strip_prefix("\\\\") {
        format!("\\\\?\\UNC\\{rest}")
    } else {
        format!("\\\\?\\{s}")
    }
}

pub struct Handle(pub HANDLE);
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub fn open_dir(path: &str, flags: u32) -> Option<Handle> {
    let w = wide(&long_path(path));
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            FILE_LIST_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | flags,
            std::ptr::null_mut(),
        )
    };
    (h != INVALID_HANDLE_VALUE).then_some(Handle(h))
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Rules {
    /// Folded full paths, no trailing backslash.
    pub excluded: Vec<Vec<u8>>,
    pub skip_hidden: bool,
    pub skip_system: bool,
}

impl Rules {
    pub fn allows(&self, path: &str, attr: u32) -> bool {
        if self.skip_hidden && attr & ATTR_HIDDEN != 0
            || self.skip_system && attr & ATTR_SYSTEM != 0
        {
            return false;
        }
        if self.excluded.is_empty() {
            return true;
        }
        let f = crate::index::fold(path);
        !self
            .excluded
            .iter()
            .any(|e| f.starts_with(e) && (f.len() == e.len() || f[e.len()] == b'\\'))
    }
    fn needs_path(&self) -> bool {
        !self.excluded.is_empty()
    }
}

const BUF: usize = 128 * 1024;

/// Calls `f(name, meta, descend)` for each entry of a folder; true when that was all of them.
pub fn list(path: &str, buf: &mut Vec<u64>, mut f: impl FnMut(&[u16], Meta, bool)) -> bool {
    buf.resize(BUF / 8, 0);
    let Some(h) = open_dir(path, 0) else {
        return false;
    };
    loop {
        let ok = unsafe {
            GetFileInformationByHandleEx(
                h.0,
                FileFullDirectoryInfo,
                buf.as_mut_ptr().cast(),
                BUF as u32,
            )
        };
        if ok == 0 {
            return unsafe { GetLastError() } == ERROR_NO_MORE_FILES;
        }
        let base = buf.as_ptr().cast::<u8>();
        let mut off = 0usize;
        loop {
            // The system fills whole, 8-aligned records inside the buffer.
            let (next, name, meta, descend) = unsafe {
                let e = base.add(off).cast::<FILE_FULL_DIR_INFO>();
                let len = (*e).FileNameLength as usize / 2;
                let name = std::slice::from_raw_parts(
                    std::ptr::addr_of!((*e).FileName).cast::<u16>(),
                    len,
                );
                let attr = (*e).FileAttributes & 0x00FF_FFFF;
                let dir = attr & ATTR_DIR != 0;
                // For links, EaSize holds the kind; only real folders (and cloud folders) are entered.
                let tag = (*e).EaSize;
                let link = attr & FILE_ATTRIBUTE_REPARSE_POINT != 0
                    && (tag == 0xA000_0003 || tag == 0xA000_000C);
                let meta = Meta {
                    size: if dir { 0 } else { (*e).EndOfFile as u64 },
                    mtime: filetime_to_unix((*e).LastWriteTime),
                    ctime: filetime_to_unix((*e).CreationTime),
                    attr,
                };
                ((*e).NextEntryOffset as usize, name, meta, dir && !link)
            };
            if name != [46] && name != [46, 46] {
                f(name, meta, descend);
            }
            if next == 0 {
                break;
            }
            off += next;
        }
    }
}

pub fn stat(path: &str) -> Option<Meta> {
    let w = wide(&long_path(path));
    unsafe {
        let mut d: WIN32_FILE_ATTRIBUTE_DATA = std::mem::zeroed();
        if GetFileAttributesExW(w.as_ptr(), GetFileExInfoStandard, (&raw mut d).cast()) == 0 {
            return None;
        }
        let ft = |t: FILETIME| {
            filetime_to_unix(((t.dwHighDateTime as i64) << 32) | t.dwLowDateTime as i64)
        };
        let dir = d.dwFileAttributes & ATTR_DIR != 0;
        Some(Meta {
            size: if dir {
                0
            } else {
                ((d.nFileSizeHigh as u64) << 32) | d.nFileSizeLow as u64
            },
            mtime: ft(d.ftLastWriteTime),
            ctime: ft(d.ftCreationTime),
            attr: d.dwFileAttributes & 0x00FF_FFFF,
        })
    }
}

struct Queue {
    jobs: Mutex<Vec<(String, u32)>>,
    cv: Condvar,
    pending: AtomicUsize,
}

/// Walks every root. `tokens` hands out folder ids shared with other scanners.
pub fn walk(
    roots: &[String],
    rules: &Rules,
    tokens: &AtomicU32,
    found: &AtomicUsize,
    stop: &AtomicBool,
) -> Vec<Chunk> {
    let mut first = Chunk::default();
    let q = Queue {
        jobs: Mutex::new(vec![]),
        cv: Condvar::new(),
        pending: AtomicUsize::new(0),
    };
    for r in roots {
        let Some(mut m) = stat(r) else { continue };
        m.attr |= ATTR_DIR;
        m.attr &= !(ATTR_HIDDEN | ATTR_SYSTEM);
        let t = tokens.fetch_add(1, Relaxed);
        first.push(r, NONE, t, m);
        q.jobs.lock().push((r.clone(), t));
        q.pending.fetch_add(1, SeqCst);
    }
    // Mostly waiting for the disk and the virus scanner, so more threads than cores help.
    let threads = std::thread::available_parallelism()
        .map_or(16, |n| n.get() * 2)
        .clamp(8, 48);
    let mut out: Vec<Chunk> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..threads)
            .map(|_| s.spawn(|| worker(&q, rules, tokens, found, stop)))
            .collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    out.push(first);
    out
}

fn worker(
    q: &Queue,
    rules: &Rules,
    tokens: &AtomicU32,
    found: &AtomicUsize,
    stop: &AtomicBool,
) -> Chunk {
    // The window and the rest of the PC come first.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    let mut chunk = Chunk::default();
    let mut buf = vec![];
    let mut local: Vec<(String, u32)> = vec![];
    loop {
        let job = match local.pop() {
            Some(j) => j,
            None => {
                let mut g = q.jobs.lock();
                loop {
                    if let Some(j) = g.pop() {
                        break j;
                    }
                    if q.pending.load(SeqCst) == 0 || stop.load(Relaxed) {
                        q.cv.notify_all();
                        return chunk;
                    }
                    q.cv.wait_for(&mut g, std::time::Duration::from_millis(5));
                }
            }
        };
        if stop.load(Relaxed) {
            q.pending.store(0, SeqCst);
            q.cv.notify_all();
            return chunk;
        }
        let (dir, token) = job;
        let before = chunk.entries.len();
        list(&dir, &mut buf, |name, meta, descend| {
            let sub = (descend || rules.needs_path())
                .then(|| format!("{dir}\\{}", String::from_utf16_lossy(name)));
            if !rules.allows(sub.as_deref().unwrap_or(""), meta.attr) {
                return;
            }
            let mut t = NONE;
            if meta.attr & ATTR_DIR != 0 {
                t = tokens.fetch_add(1, Relaxed);
            }
            chunk.push_utf16(name, token, t, meta);
            if descend && let Some(sub) = sub {
                q.pending.fetch_add(1, SeqCst);
                local.push((sub, t));
            }
        });
        found.fetch_add(chunk.entries.len() - before, Relaxed);
        // Share work with idle threads.
        if local.len() > 1 {
            let mut g = q.jobs.lock();
            if g.len() < 64 {
                let k = local.len() / 2;
                g.extend(local.drain(..k.max(1)));
                drop(g);
                q.cv.notify_all();
            }
        }
        if q.pending.fetch_sub(1, SeqCst) == 1 {
            q.cv.notify_all();
        }
    }
}

/// Lists everything under one folder (used when a folder is moved in while running).
pub fn subtree(path: &str, rules: &Rules) -> Vec<(String, Meta)> {
    let mut out = vec![];
    let mut buf = vec![];
    let mut stack = vec![path.to_string()];
    while let Some(d) = stack.pop() {
        list(&d, &mut buf, |name, meta, descend| {
            let p = format!("{d}\\{}", String::from_utf16_lossy(name));
            if rules.allows(&p, meta.attr) {
                if descend {
                    stack.push(p.clone());
                }
                out.push((p, meta));
            }
        });
    }
    // Parents before children.
    out.sort_by_key(|(p, _)| p.matches('\\').count());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{Index, fold};

    struct Temp(std::path::PathBuf);
    impl Temp {
        /// sub/deep/b.txt, a.txt (5 bytes) and skip/c.txt in a folder of their own.
        fn new(tag: &str) -> Temp {
            let d =
                std::env::temp_dir().join(format!("swiftfind-walk-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(d.join("sub\\deep")).unwrap();
            std::fs::create_dir_all(d.join("skip")).unwrap();
            std::fs::write(d.join("a.txt"), "hello").unwrap();
            std::fs::write(d.join("sub\\deep\\b.txt"), "").unwrap();
            std::fs::write(d.join("skip\\c.txt"), "").unwrap();
            Temp(d)
        }
        fn path(&self) -> String {
            self.0.to_string_lossy().into_owned()
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn names(root: &str, rules: &Rules) -> Vec<String> {
        let chunks = walk(
            &[root.to_string()],
            rules,
            &AtomicU32::new(0),
            &AtomicUsize::new(0),
            &AtomicBool::new(false),
        );
        let ix = Index::build(chunks);
        let mut v: Vec<String> = (0..ix.len() as u32)
            .map(|i| ix.full_path(i))
            .filter_map(|p| Some(p.strip_prefix(root)?.strip_prefix('\\')?.to_string()))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn long_paths() {
        assert_eq!(long_path("C:"), "\\\\?\\C:\\");
        assert_eq!(long_path("C:\\a"), "\\\\?\\C:\\a");
        assert_eq!(long_path("\\\\srv\\share"), "\\\\?\\UNC\\srv\\share");
        assert_eq!(long_path("\\\\?\\C:\\a"), "\\\\?\\C:\\a");
    }
    #[test]
    fn rules() {
        let r = Rules {
            excluded: vec![fold("C:\\Temp")],
            skip_hidden: true,
            skip_system: false,
        };
        assert!(!r.allows("c:\\temp", 0));
        assert!(!r.allows("C:\\TEMP\\x.txt", 0));
        assert!(r.allows("C:\\Temporary", 0));
        assert!(!r.allows("C:\\x", ATTR_HIDDEN));
        assert!(r.allows("C:\\x", ATTR_SYSTEM));
    }
    #[test]
    fn finds_everything_below_a_folder() {
        let t = Temp::new("all");
        assert_eq!(
            names(&t.path(), &Rules::default()),
            [
                "a.txt",
                "skip",
                "skip\\c.txt",
                "sub",
                "sub\\deep",
                "sub\\deep\\b.txt"
            ]
        );
    }
    #[test]
    fn leaves_out_excluded_folders() {
        let t = Temp::new("skip");
        let r = Rules {
            excluded: vec![fold(&format!("{}\\skip", t.path()))],
            ..Default::default()
        };
        assert_eq!(
            names(&t.path(), &r),
            ["a.txt", "sub", "sub\\deep", "sub\\deep\\b.txt"]
        );
    }
    #[test]
    fn subtree_lists_parents_first() {
        let t = Temp::new("tree");
        let v: Vec<String> = subtree(&t.path(), &Rules::default())
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        let at = |s: &str| v.iter().position(|p| p.ends_with(s)).unwrap();
        assert_eq!(v.len(), 6);
        assert!(at("\\sub") < at("\\deep") && at("\\deep") < at("\\b.txt"));
    }
    #[test]
    fn stat_reads_sizes() {
        let t = Temp::new("stat");
        assert_eq!(stat(&format!("{}\\a.txt", t.path())).unwrap().size, 5);
        assert!(stat(&t.path()).unwrap().attr & ATTR_DIR != 0);
        assert!(stat(&format!("{}\\missing", t.path())).is_none());
    }
}

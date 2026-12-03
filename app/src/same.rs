//! Finds files with the same contents.
use crate::index::Index;
use crate::journal::{AWAY, identity};
use crate::walk::long_path;
use hashbrown::{HashMap, HashSet};
use rayon::prelude::*;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_NO_RECALL;

/// Enough to tell most files apart without reading all of them.
const START: u64 = 16 * 1024;

/// How far the reading is.
#[derive(Default)]
pub struct Meter {
    /// Bytes read of those that have to be read in full.
    pub done: AtomicU64,
    pub total: AtomicU64,
}

#[derive(Default)]
pub struct Matches {
    /// Positions of equal files, each group where its first file is.
    pub groups: Vec<Vec<usize>>,
    /// Online-only files that may have an equal.
    pub away: usize,
    /// Files that couldn't be read.
    pub unread: usize,
}

/// Keeps the files whose contents occur more than once, with equal files together. `None` when cancelled.
/// Names of one and the same file (hard links) count once, and online-only files are left out.
pub fn same(ix: &Index, ids: &[u32], cancel: &AtomicBool) -> Option<Vec<u32>> {
    let size = |k: usize| {
        if ix.is_dir(ids[k]) {
            0
        } else {
            ix.size[ids[k] as usize]
        }
    };
    let m = matches(
        ids.len(),
        size,
        |k| ix.path(ids[k]),
        cancel,
        &Meter::default(),
    )?;
    Some(m.groups.into_iter().flatten().map(|k| ids[k]).collect())
}

/// Finds equal ones among `n` files. Empty files are left out. `None` when cancelled.
pub fn matches(
    n: usize,
    size: impl Fn(usize) -> u64 + Sync,
    path: impl Fn(usize) -> String + Sync,
    cancel: &AtomicBool,
    meter: &Meter,
) -> Option<Matches> {
    let mut out = Matches::default();
    let mut by_size: HashMap<u64, u32> = HashMap::new();
    for k in 0..n {
        *by_size.entry(size(k)).or_default() += 1;
    }
    let maybe: Vec<usize> = (0..n)
        .filter(|&k| size(k) > 0 && by_size[&size(k)] > 1)
        .collect();
    enum First {
        Away,
        Unread,
        Read((u32, u64), u128),
    }
    let keys = (RandomState::new(), RandomState::new());
    let unused = AtomicU64::new(0);
    let first: Vec<First> = maybe
        .par_iter()
        .map(|&k| {
            let path = path(k);
            match identity(&path) {
                _ if cancel.load(Relaxed) => First::Unread,
                Some((_, attr)) if attr & AWAY != 0 => First::Away,
                Some((id, _)) => hash(&path, START, &keys, cancel, &unused)
                    .map_or(First::Unread, |h| First::Read(id, h)),
                None => First::Unread,
            }
        })
        .collect();
    let mut links = HashSet::new();
    let mut groups: HashMap<(u64, u128), Vec<usize>> = HashMap::new();
    for (&k, f) in maybe.iter().zip(first) {
        match f {
            First::Away => out.away += 1,
            First::Unread => out.unread += 1,
            // Some drives don't number their files.
            First::Read(id, h) => {
                if id.1 == 0 || links.insert(id) {
                    groups.entry((size(k), h)).or_default().push(k);
                }
            }
        }
    }
    let rest: Vec<(usize, u128)> = groups
        .into_iter()
        .filter(|g| g.1.len() > 1)
        .flat_map(|((_, h), v)| v.into_iter().map(move |k| (k, h)))
        .collect();
    let long = |k: usize| size(k) > START;
    let total = rest.iter().map(|r| r.0).filter(|&k| long(k)).map(&size);
    meter.total.store(total.sum(), Relaxed);
    let mut full: Vec<(usize, Option<u128>)> = rest
        .par_iter()
        .map(|&(k, h)| {
            let h = if long(k) {
                hash(&path(k), u64::MAX, &keys, cancel, &meter.done)
            } else {
                Some(h)
            };
            (k, h)
        })
        .collect();
    if cancel.load(Relaxed) {
        return None;
    }
    full.sort_unstable();
    let mut at: HashMap<(u64, u128), usize> = HashMap::new();
    for (k, h) in full {
        let Some(h) = h else {
            out.unread += 1;
            continue;
        };
        let g = *at.entry((size(k), h)).or_insert_with(|| {
            out.groups.push(vec![]);
            out.groups.len() - 1
        });
        out.groups[g].push(k);
    }
    out.groups.retain(|g| g.len() > 1);
    Some(out)
}

/// The keys are random for each search, so no file can be made to look like another.
fn hash(
    path: &str,
    most: u64,
    keys: &(RandomState, RandomState),
    cancel: &AtomicBool,
    done: &AtomicU64,
) -> Option<u128> {
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_NO_RECALL) // in case it has just become online-only
        .open(long_path(path))
        .ok()?
        .take(most);
    let (mut a, mut b) = (keys.0.build_hasher(), keys.1.build_hasher());
    let mut buf = vec![
        0u8;
        if most > START {
            1 << 20
        } else {
            START as usize
        }
    ];
    loop {
        if cancel.load(Relaxed) {
            return None;
        }
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            return Some((a.finish() as u128) << 64 | b.finish() as u128);
        }
        done.fetch_add(n as u64, Relaxed);
        a.write(&buf[..n]);
        b.write(&buf[..n]);
    }
}

#[cfg(test)]
mod tests {
    use crate::engine::scan;
    use crate::query::{Opts, parse};
    use crate::search::{Cache, Order, SortKey, run};
    use crate::walk::Rules;
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    #[test]
    fn finds_equal_files() {
        let dir = std::env::temp_dir().join(format!("swiftfind-same-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut big = vec![7u8; 100_000];
        std::fs::write(dir.join("big 1.bin"), &big).unwrap();
        std::fs::write(dir.join("z big 2.bin"), &big).unwrap();
        big[90_000] = 8; // the same size and the same start
        std::fs::write(dir.join("big 3.bin"), &big).unwrap();
        for (n, t) in [
            ("m 1.txt", "abc"),
            ("m 2.txt", "abc"),
            ("m 3.txt", "abd"),
            ("empty 1", ""),
            ("empty 2", ""),
            ("alone", "only one"),
        ] {
            std::fs::write(dir.join(n), t).unwrap();
        }
        std::fs::hard_link(dir.join("alone"), dir.join("alone link")).unwrap();
        let ix = scan(
            &[dir.to_string_lossy().into_owned()],
            &Rules::default(),
            false,
            &AtomicUsize::new(0),
            &AtomicBool::new(false),
        )
        .0;
        let find = |t: &str| {
            let o = Order {
                key: SortKey::Name,
                desc: false,
                folders_first: false,
            };
            let ids = run(
                &ix,
                &mut parse(t, Opts::default()),
                o,
                &mut Cache::default(),
                &AtomicBool::new(false),
            )
            .unwrap();
            ids.iter()
                .map(|&i| ix.name(i).to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            find("dupecontent:"),
            ["big 1.bin", "z big 2.bin", "m 1.txt", "m 2.txt"]
        );
        assert_eq!(find("dupecontent: ext:txt"), ["m 1.txt", "m 2.txt"]);
        assert_eq!(find("dupecontent: 3"), [""; 0]);
        assert!(parse("!dupecontent:", Opts::default()).error.is_some());
        assert!(parse("a|dupecontent:", Opts::default()).error.is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

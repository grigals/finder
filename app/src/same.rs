//! Finds files with the same contents.
use crate::index::Index;
use crate::journal::{AWAY, identity};
use crate::walk::long_path;
use hashbrown::{HashMap, HashSet};
use rayon::prelude::*;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Enough to tell most files apart without reading all of them.
const START: u64 = 16 * 1024;

/// Keeps the files whose contents occur more than once, with equal files together. `None` when cancelled.
/// Names of one and the same file (hard links) count once, and online-only files are left out.
pub fn same(ix: &Index, ids: &[u32], cancel: &AtomicBool) -> Option<Vec<u32>> {
    let size = |i: u32| ix.size[i as usize];
    let mut by_size: HashMap<u64, u32> = HashMap::new();
    for &i in ids {
        *by_size.entry(size(i)).or_default() += 1;
    }
    let maybe: Vec<u32> = ids
        .iter()
        .copied()
        .filter(|&i| !ix.is_dir(i) && size(i) > 0 && by_size[&size(i)] > 1)
        .collect();
    let keys = (RandomState::new(), RandomState::new());
    let first: Vec<Option<((u32, u64), u128)>> = maybe
        .par_iter()
        .map(|&i| {
            let path = ix.path(i);
            let (id, attr) = identity(&path)?;
            (attr & AWAY == 0).then_some((id, hash(&path, START, &keys, cancel)?))
        })
        .collect();
    let mut links = HashSet::new();
    let mut groups: HashMap<(u64, u128), Vec<u32>> = HashMap::new();
    for (&i, f) in maybe.iter().zip(first) {
        if let Some((id, h)) = f
            && links.insert(id)
        {
            groups.entry((size(i), h)).or_default().push(i);
        }
    }
    let rest: Vec<(u32, u128)> = groups
        .into_iter()
        .filter(|g| g.1.len() > 1)
        .flat_map(|((_, h), v)| v.into_iter().map(move |i| (i, h)))
        .collect();
    let full: Vec<Option<(u32, (u64, u128))>> = rest
        .par_iter()
        .map(|&(i, h)| {
            let h = if size(i) <= START {
                h
            } else {
                hash(&ix.path(i), u64::MAX, &keys, cancel)?
            };
            Some((i, (size(i), h)))
        })
        .collect();
    if cancel.load(Relaxed) {
        return None;
    }
    let mut key: HashMap<u32, (u64, u128)> = HashMap::new();
    let mut groups: HashMap<(u64, u128), Vec<u32>> = HashMap::new();
    for (i, k) in full.into_iter().flatten() {
        key.insert(i, k);
        groups.entry(k).or_default();
    }
    // In the order asked for, each group where its first file is.
    for i in ids {
        if let Some(k) = key.get(i) {
            groups.get_mut(k)?.push(*i);
        }
    }
    let mut out = vec![];
    for i in ids {
        if let Some(g) = key
            .get(i)
            .and_then(|k| groups.remove(k))
            .filter(|g| g.len() > 1)
        {
            out.extend(g);
        }
    }
    Some(out)
}

/// The keys are random for each search, so no file can be made to look like another.
fn hash(
    path: &str,
    most: u64,
    keys: &(RandomState, RandomState),
    cancel: &AtomicBool,
) -> Option<u128> {
    let mut f = std::fs::File::open(long_path(path)).ok()?.take(most);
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

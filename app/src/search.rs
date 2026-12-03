//! Runs a query over the index on all cores and sorts what it finds.
use crate::index::{Index, NONE, prefix_key};
use crate::query::{DupeKind, Field, Form, Node, Pat, Place, Query, Text};
use hashbrown::{HashMap, HashSet};
use rayon::prelude::*;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum SortKey {
    Name,
    Path,
    Size,
    Ext,
    Type,
    Modified,
    Created,
    Attributes,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Order {
    pub key: SortKey,
    pub desc: bool,
    pub folders_first: bool,
}

/// Folder paths (folded), kept between searches until the index changes.
#[derive(Default)]
pub struct Cache {
    stamp: (u64, u64),
    ready: bool,
    slot: Vec<u32>,
    paths: Vec<Vec<u8>>,
    rank_stamp: (u64, u64),
    rank: Vec<u32>,
}

impl Cache {
    fn prepare(&mut self, ix: &Index) {
        let stamp = (ix.epoch, ix.generation);
        if self.ready && self.stamp == stamp {
            return;
        }
        let dirs: Vec<u32> = (0..ix.len() as u32)
            .into_par_iter()
            .filter(|&i| ix.is_dir(i) && ix.is_alive(i))
            .collect();
        self.slot = vec![NONE; ix.len()];
        for (k, &d) in dirs.iter().enumerate() {
            self.slot[d as usize] = k as u32;
        }
        self.paths = dirs
            .par_iter()
            .map(|&d| {
                let mut chain = vec![];
                let mut c = d;
                while c != NONE && chain.len() < 1024 {
                    chain.push(c);
                    c = ix.parent[c as usize];
                }
                let mut p = Vec::with_capacity(chain.len() * 16);
                for &c in chain.iter().rev() {
                    p.extend_from_slice(ix.fold(c));
                    p.push(b'\\');
                }
                p
            })
            .collect();
        self.stamp = stamp;
        self.ready = true;
    }
    /// The entry's folder as a folded path ending in a backslash ("" for roots).
    fn folder<'a>(&'a self, ix: &Index, i: u32) -> &'a [u8] {
        let p = ix.parent[i as usize];
        if p == NONE {
            return b"";
        }
        self.slot
            .get(p as usize)
            .and_then(|&s| self.paths.get(s as usize))
            .map_or(b"", |v| &v[..])
    }
    /// Position of each folder in path order.
    fn ranks(&mut self, ix: &Index) {
        let stamp = (ix.epoch, ix.generation);
        if self.rank_stamp == stamp && !self.rank.is_empty() {
            return;
        }
        self.prepare(ix);
        let mut order: Vec<u32> = (0..self.paths.len() as u32).collect();
        let paths = &self.paths;
        order.par_sort_unstable_by(|a, b| paths[*a as usize].cmp(&paths[*b as usize]));
        let mut by_slot = vec![0u32; order.len()];
        for (r, s) in order.iter().enumerate() {
            by_slot[*s as usize] = r as u32 + 1;
        }
        self.rank = self
            .slot
            .par_iter()
            .map(|&s| if s == NONE { 0 } else { by_slot[s as usize] })
            .collect();
        self.rank_stamp = stamp;
    }
}

/// Facts about the whole index that some functions need.
#[derive(Default)]
struct Facts {
    children: Vec<u32>,
    dup_names: HashSet<u64>,
    dup_sizes: HashSet<u64>,
}

// One fixed hasher per process run, so hashes agree between passes.
fn stable_hash(f: &[u8]) -> u64 {
    static S: std::sync::OnceLock<hashbrown::DefaultHashBuilder> = std::sync::OnceLock::new();
    use std::hash::{BuildHasher, Hasher};
    let mut h = S.get_or_init(Default::default).build_hasher();
    h.write(f);
    h.finish()
}

fn needs(n: &Node, f: &mut dyn FnMut(&Node)) {
    f(n);
    match n {
        Node::And(v) | Node::Or(v) => v.iter().for_each(|n| needs(n, f)),
        Node::Not(n) => needs(n, f),
        _ => {}
    }
}

fn facts(ix: &Index, q: &Node) -> Facts {
    let (mut kids, mut names, mut sizes) = (false, false, false);
    needs(q, &mut |n| match n {
        Node::Empty | Node::Range(Field::Children, _) => kids = true,
        Node::Dupe(DupeKind::Name) => names = true,
        Node::Dupe(DupeKind::Size) => sizes = true,
        _ => {}
    });
    let mut out = Facts::default();
    if kids {
        out.children = vec![0; ix.len()];
        for i in 0..ix.len() {
            let p = ix.parent[i];
            if p != NONE && ix.is_alive(i as u32) {
                out.children[p as usize] += 1;
            }
        }
    }
    let repeated = |keys: Vec<u64>| {
        let mut seen: HashMap<u64, bool> = HashMap::with_capacity(keys.len() / 2);
        for k in keys {
            seen.entry(k).and_modify(|d| *d = true).or_insert(false);
        }
        seen.into_iter().filter(|e| e.1).map(|e| e.0).collect()
    };
    let live = || {
        (0..ix.len() as u32)
            .into_par_iter()
            .filter(|&i| ix.is_alive(i))
    };
    if names {
        out.dup_names = repeated(live().map(|i| stable_hash(ix.fold(i))).collect());
    }
    if sizes {
        out.dup_sizes = repeated(
            live()
                .filter(|&i| !ix.is_dir(i))
                .map(|i| ix.size[i as usize])
                .collect(),
        );
    }
    out
}

fn prepare(n: &mut Node, ix: &Index, cache: &mut Cache) {
    match n {
        Node::And(v) | Node::Or(v) => v.iter_mut().for_each(|n| prepare(n, ix, cache)),
        Node::Not(n) => prepare(n, ix, cache),
        Node::Text(t) if t.path => {
            cache.prepare(ix);
            if let (
                Pat::Sub {
                    find,
                    place: Place::Any,
                    word: false,
                },
                Form::Fold,
            ) = (&t.pat, t.form)
            {
                t.flags = cache
                    .paths
                    .par_iter()
                    .map(|p| find.find(p).is_some())
                    .collect();
            }
        }
        Node::In {
            path,
            direct,
            flags,
        } => {
            cache.prepare(ix);
            *flags = cache
                .paths
                .par_iter()
                .map(|p| {
                    let p = &p[..p.len() - 1];
                    p == &path[..]
                        || !*direct
                            && p.len() > path.len()
                            && p.starts_with(path)
                            && p[path.len()] == b'\\'
                })
                .collect();
        }
        Node::Child(name, flags) => {
            *flags = vec![false; ix.len()];
            for i in 0..ix.len() as u32 {
                let p = ix.parent[i as usize];
                if p != NONE && ix.is_alive(i) && ix.fold(i) == &name[..] {
                    flags[p as usize] = true;
                }
            }
        }
        _ => {}
    }
}

fn wordy(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b >= 0x80
}

fn sub(hay: &[u8], find: &memchr::memmem::Finder, place: Place, word: bool) -> bool {
    let pat = find.needle();
    match place {
        Place::Whole => hay == pat,
        Place::Start => hay.starts_with(pat),
        Place::End => hay.ends_with(pat),
        Place::Any if !word => find.find(hay).is_some(),
        Place::Any => {
            let mut from = 0;
            while let Some(k) = find.find(&hay[from..]) {
                let a = from + k;
                let b = a + pat.len();
                let left = a == 0 || !wordy(hay[a - 1]) || !wordy(hay[a]);
                let right = b == hay.len() || !wordy(hay[b]) || !wordy(hay[b - 1]);
                if left && right {
                    return true;
                }
                from = a + 1;
            }
            false
        }
    }
}

fn pat(hay: &[u8], p: &Pat) -> bool {
    match p {
        Pat::Sub { find, place, word } => sub(hay, find, *place, *word),
        Pat::Re(r) => r.is_match(hay),
    }
}

thread_local! {
    static BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

struct Eval<'a> {
    ix: &'a Index,
    cache: &'a Cache,
    facts: &'a Facts,
}

impl Eval<'_> {
    fn text(&self, t: &Text, i: u32) -> bool {
        let ix = self.ix;
        if !t.path {
            return match t.form {
                Form::Fold => pat(ix.fold(i), &t.pat),
                Form::Exact => pat(ix.name_bytes(i), &t.pat),
                f => BUF.with_borrow_mut(|b| {
                    b.clear();
                    f.apply(ix.raw_name(i), b);
                    pat(b, &t.pat)
                }),
            };
        }
        if t.form != Form::Fold {
            return BUF.with_borrow_mut(|b| {
                b.clear();
                t.form.apply(&ix.path(i), b);
                pat(b, &t.pat)
            });
        }
        let dir = self.cache.folder(ix, i);
        let name = ix.fold(i);
        let mut tail = dir;
        if !t.flags.is_empty() {
            let p = ix.parent[i as usize];
            if p != NONE
                && self
                    .cache
                    .slot
                    .get(p as usize)
                    .and_then(|&s| t.flags.get(s as usize))
                    == Some(&true)
            {
                return true;
            }
            // Only a match that reaches into the name is left to look for.
            if let Pat::Sub { find, .. } = &t.pat {
                let keep = (find.needle().len() - 1).min(dir.len());
                tail = &dir[dir.len() - keep..];
            }
        }
        BUF.with_borrow_mut(|b| {
            b.clear();
            b.extend_from_slice(tail);
            b.extend_from_slice(name);
            pat(b, &t.pat)
        })
    }
    fn test(&self, n: &Node, i: u32) -> bool {
        let ix = self.ix;
        match n {
            Node::All => true,
            Node::Nothing => false,
            Node::And(v) => v.iter().all(|n| self.test(n, i)),
            Node::Or(v) => v.iter().any(|n| self.test(n, i)),
            Node::Not(n) => !self.test(n, i),
            Node::Text(t) => self.text(t, i),
            Node::Exts(v) => !ix.is_dir(i) && v.binary_search_by(|e| e[..].cmp(ix.ext(i))).is_ok(),
            Node::Dir(d) => ix.is_dir(i) == *d,
            Node::Root => ix.parent[i as usize] == NONE,
            Node::Attr(m) => ix.attr[i as usize] & m == *m,
            Node::Range(f, r) => {
                let k = i as usize;
                let v = match f {
                    Field::Size if ix.is_dir(i) => return false,
                    Field::Size => ix.size[k],
                    Field::Modified => ix.mtime[k] as u64,
                    Field::Created => ix.ctime[k] as u64,
                    Field::Len => ix.name(i).chars().count() as u64,
                    Field::Depth => {
                        let (mut n, mut c) = (0, ix.parent[k]);
                        while c != NONE {
                            n += 1;
                            c = ix.parent[c as usize];
                        }
                        n
                    }
                    Field::Children if !ix.is_dir(i) => return false,
                    Field::Children => self.facts.children[k] as u64,
                };
                r.iter().any(|(a, b)| *a <= v && v <= *b)
            }
            Node::In { flags, .. } => {
                let p = ix.parent[i as usize];
                p != NONE
                    && self
                        .cache
                        .slot
                        .get(p as usize)
                        .and_then(|&s| flags.get(s as usize))
                        == Some(&true)
            }
            Node::Empty => ix.is_dir(i) && self.facts.children[i as usize] == 0,
            Node::Dupe(DupeKind::Name) => self.facts.dup_names.contains(&stable_hash(ix.fold(i))),
            Node::Dupe(DupeKind::Size) => {
                !ix.is_dir(i) && self.facts.dup_sizes.contains(&ix.size[i as usize])
            }
            Node::Dupe(DupeKind::Content) => !ix.is_dir(i) && ix.size[i as usize] > 0,
            Node::Child(_, flags) => flags[i as usize],
            Node::Content(p) => !ix.is_dir(i) && contains(&ix.path(i), ix.size[i as usize], p),
        }
    }
}

fn contains(path: &str, size: u64, pat: &[u8]) -> bool {
    use std::io::Read;
    if size == 0 || size > 1 << 30 {
        return false;
    }
    use std::os::windows::fs::MetadataExt;
    if std::fs::metadata(crate::walk::long_path(path))
        .is_ok_and(|m| m.file_attributes() & crate::journal::AWAY != 0)
    {
        return false;
    }
    let Ok(mut f) = std::fs::File::open(crate::walk::long_path(path)) else {
        return false;
    };
    let lower = pat.to_ascii_lowercase() == pat;
    let keep = pat.len().saturating_sub(1);
    let mut buf = vec![0u8; keep + (256 << 10)];
    let mut have = 0;
    loop {
        let Ok(n) = f.read(&mut buf[have..]) else {
            return false;
        };
        if n == 0 {
            return false;
        }
        let end = have + n;
        if lower {
            buf[have..end].make_ascii_lowercase();
        }
        if memchr::memmem::find(&buf[..end], pat).is_some() {
            return true;
        }
        let k = keep.min(end);
        buf.copy_within(end - k..end, 0);
        have = k;
    }
}

/// The literal every match must contain in its name, when there is one.
fn literal(n: &Node) -> Option<&Text> {
    fn lit(n: &Node) -> Option<(&Text, usize)> {
        match n {
            Node::Text(t) if !t.path && t.form == Form::Fold => match &t.pat {
                Pat::Sub { find, .. } => Some((t, find.needle().len())),
                _ => None,
            },
            _ => None,
        }
    }
    match n {
        Node::And(v) => v.iter().filter_map(lit).max_by_key(|l| l.1).map(|l| l.0),
        n => lit(n).map(|l| l.0),
    }
}

/// `None` when cancelled.
pub fn run(
    ix: &Index,
    q: &mut Query,
    order: Order,
    cache: &mut Cache,
    cancel: &AtomicBool,
) -> Option<Vec<u32>> {
    let n = ix.len();
    prepare(&mut q.root, ix, cache);
    let facts = facts(ix, &q.root);
    let ev = Eval {
        ix,
        cache,
        facts: &facts,
    };
    let root = &q.root;
    let step = if crate::query::cost(root) >= 1000 {
        64
    } else {
        16384
    };
    let starts: Vec<usize> = (0..n).step_by(step).collect();
    let scan = literal(root).filter(|_| step > 64);
    let parts: Vec<Vec<u32>> = starts
        .par_iter()
        .map(|&a| {
            let b = (a + step).min(n);
            let mut out = vec![];
            if cancel.load(Relaxed) {
                return out;
            }
            if let Some(t) = scan {
                let Pat::Sub { find, place, word } = &t.pat else {
                    return out;
                };
                let simple = *place == Place::Any && !*word && matches!(root, Node::Text(_));
                let end = ix.foff[b] as usize;
                let mut pos = ix.foff[a] as usize;
                let mut id = a;
                while pos < end {
                    let Some(k) = find.find(&ix.folds[pos..end]) else {
                        break;
                    };
                    let at = (pos + k) as u32;
                    // Gallop, then binary search, to the entry holding this match.
                    let mut hop = 1;
                    while id + hop < b && ix.foff[id + hop] <= at {
                        hop *= 2;
                    }
                    let hi = (id + hop).min(b);
                    let lo = id + hop / 2;
                    id = lo + ix.foff[lo..hi].partition_point(|&o| o <= at) - 1;
                    if ix.is_alive(id as u32) && (simple || ev.test(root, id as u32)) {
                        out.push(id as u32);
                    }
                    id += 1;
                    if id >= b {
                        break;
                    }
                    pos = ix.foff[id] as usize;
                }
            } else {
                for i in a as u32..b as u32 {
                    if step == 64 && cancel.load(Relaxed) {
                        break;
                    }
                    if ix.is_alive(i) && ev.test(root, i) {
                        out.push(i);
                    }
                }
            }
            out
        })
        .collect();
    if cancel.load(Relaxed) {
        return None;
    }
    let mut ids = parts.concat();
    sort(ix, &mut ids, order, cache);
    if crate::query::same_contents(&q.root) {
        ids = crate::same::same(ix, &ids, cancel)?;
    }
    if let Some(l) = q.limit {
        ids.truncate(l);
    }
    Some(ids)
}

fn by_name(ix: &Index, a: u32, b: u32) -> std::cmp::Ordering {
    if (a as usize) < ix.sorted && (b as usize) < ix.sorted {
        a.cmp(&b)
    } else {
        ix.fold(a).cmp(ix.fold(b)).then(a.cmp(&b))
    }
}

/// `ids` must be in id order.
pub fn sort(ix: &Index, ids: &mut Vec<u32>, o: Order, cache: &mut Cache) {
    // First into name order: only the few live additions at the end are out of place.
    let cut = ids.partition_point(|&i| (i as usize) < ix.sorted);
    if cut < ids.len() {
        let mut tail = ids.split_off(cut);
        tail.par_sort_unstable_by(|a, b| by_name(ix, *a, *b));
        let head = std::mem::take(ids);
        ids.reserve(head.len() + tail.len());
        let mut t = tail.into_iter().peekable();
        // Find each tail entry's place by binary search and copy the runs between.
        let mut from = 0;
        while let Some(x) = t.next() {
            let k = from + head[from..].partition_point(|&h| by_name(ix, h, x).is_lt());
            ids.extend_from_slice(&head[from..k]);
            ids.push(x);
            from = k;
        }
        ids.extend_from_slice(&head[from..]);
    }
    // Keys pair with the position in name order, so ties stay in name order.
    let desc = o.desc;
    let sort_u64 = |ids: &mut Vec<u32>, f: &(dyn Fn(u32) -> u64 + Sync)| {
        let mut v: Vec<(u64, u32)> = ids
            .par_iter()
            .enumerate()
            .map(|(p, &i)| (if desc { !f(i) } else { f(i) }, p as u32))
            .collect();
        v.par_sort_unstable();
        *ids = v.par_iter().map(|&(_, p)| ids[p as usize]).collect();
    };
    match o.key {
        SortKey::Name => {
            if desc {
                ids.reverse();
            }
        }
        SortKey::Size => sort_u64(ids, &|i| ix.size[i as usize]),
        SortKey::Modified => sort_u64(ids, &|i| ix.mtime[i as usize] as u64),
        SortKey::Created => sort_u64(ids, &|i| ix.ctime[i as usize] as u64),
        SortKey::Attributes => sort_u64(ids, &|i| ix.attr[i as usize] as u64),
        SortKey::Ext | SortKey::Type => sort_u64(ids, &|i| prefix_key(ix.ext(i))),
        SortKey::Path => {
            cache.ranks(ix);
            let rank = &cache.rank;
            sort_u64(ids, &|i| {
                let p = ix.parent[i as usize];
                if p == NONE {
                    0
                } else {
                    rank.get(p as usize).copied().unwrap_or(0) as u64
                }
            });
        }
    }
    if o.folders_first {
        let (dirs, files): (Vec<u32>, Vec<u32>) = ids.iter().partition(|&&i| ix.is_dir(i));
        let (a, b) = if desc { (files, dirs) } else { (dirs, files) };
        *ids = a;
        ids.extend(b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{ATTR_DIR, Chunk, Meta};
    use crate::query::{Opts, parse};

    fn sample() -> Index {
        let mut c = Chunk::default();
        let d = |t| Meta {
            attr: ATTR_DIR,
            mtime: t,
            ..Default::default()
        };
        let f = |size, mtime| Meta {
            size,
            mtime,
            attr: 0x20,
            ..Default::default()
        };
        c.push("C:", NONE, 0, d(0));
        c.push("Music", 0, 1, d(1));
        c.push("Docs", 0, 2, d(2));
        c.push("Void", 0, 3, d(3));
        c.push("Café Song.mp3", 1, NONE, f(5_000_000, 10));
        c.push("song two.flac", 1, NONE, f(20_000_000, 20));
        c.push("report.txt", 2, NONE, f(0, 30));
        c.push("Report-final.DOCX", 2, NONE, f(1500, 40));
        c.push("report.txt", 1, NONE, f(9, 50));
        Index::build(vec![c])
    }
    fn find_with(ix: &Index, s: &str, o: Opts, order: Order) -> Vec<String> {
        let mut q = parse(s, o);
        let ids = run(
            ix,
            &mut q,
            order,
            &mut Cache::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        ids.into_iter().map(|i| ix.name(i).to_string()).collect()
    }
    const NAME: Order = Order {
        key: SortKey::Name,
        desc: false,
        folders_first: false,
    };
    fn find(s: &str) -> Vec<String> {
        find_with(&sample(), s, Opts::default(), NAME)
    }

    #[test]
    fn text() {
        assert_eq!(find("SONG"), ["Café Song.mp3", "song two.flac"]);
        assert_eq!(find("cafe song"), ["Café Song.mp3"]);
        assert_eq!(find("\"song two\""), ["song two.flac"]);
        assert_eq!(find("song !two"), ["Café Song.mp3"]);
        assert_eq!(find("two|docx"), ["Report-final.DOCX", "song two.flac"]);
        assert_eq!(find("rep <txt|docx> !final"), ["report.txt", "report.txt"]);
        assert_eq!(find("*.mp3"), ["Café Song.mp3"]);
        assert_eq!(find("rep*.t?t"), ["report.txt", "report.txt"]);
        assert_eq!(find("c:\\music\\ song"), ["Café Song.mp3", "song two.flac"]);
        assert_eq!(find("docs\\rep"), ["Report-final.DOCX", "report.txt"]);
        assert_eq!(find("case:Report"), ["Report-final.DOCX"]);
        assert_eq!(find("diacritics:cafe").len(), 0);
        assert_eq!(find("diacritics:CAFÉ"), ["Café Song.mp3"]);
        assert_eq!(find("ww:final"), ["Report-final.DOCX"]);
        assert_eq!(find("ww:fin").len(), 0);
        assert_eq!(find("wfn:report.txt").len(), 2);
        assert_eq!(find("startwith:song"), ["song two.flac"]);
        assert_eq!(find("regex:^r.*t$").len(), 2);
        assert_eq!(find("").len(), 9);
    }
    #[test]
    fn functions() {
        assert_eq!(find("audio:"), ["Café Song.mp3", "song two.flac"]);
        assert_eq!(find("ext:docx;txt final"), ["Report-final.DOCX"]);
        assert_eq!(find("size:>10mb"), ["song two.flac"]);
        assert_eq!(find("size:empty"), ["report.txt"]);
        assert_eq!(find("folder:"), ["C:", "Docs", "Music", "Void"]);
        assert_eq!(find("empty:"), ["Void"]);
        assert_eq!(find("dupe:"), ["report.txt", "report.txt"]);
        assert_eq!(find("parent:c:\\docs"), ["Report-final.DOCX", "report.txt"]);
        assert_eq!(find("in:c: size:9"), ["report.txt"]);
        assert_eq!(find("childcount:>2"), ["C:", "Music"]);
        assert_eq!(find("child:report.txt").len(), 2);
        assert_eq!(find("root:"), ["C:"]);
        assert_eq!(find("depth:1"), ["Docs", "Music", "Void"]);
        assert_eq!(find("count:1 report").len(), 1);
        assert_eq!(find("regex:(").len(), 0);
    }
    #[test]
    fn toggles() {
        let ix = sample();
        let o = |o| find_with(&ix, "music", o, NAME);
        assert_eq!(
            o(Opts {
                path: true,
                ..Default::default()
            })
            .len(),
            4
        );
        assert_eq!(
            o(Opts {
                case: true,
                ..Default::default()
            })
            .len(),
            0
        );
        assert_eq!(
            find_with(
                &ix,
                "^s.*c$",
                Opts {
                    regex: true,
                    ..Default::default()
                },
                NAME
            ),
            ["song two.flac"]
        );
    }
    #[test]
    fn orders() {
        let mut ix = sample();
        let t = ix.make_lookup();
        ix.set_lookup(t);
        let root = ix.roots()[0];
        ix.add(
            root,
            "mmm.txt",
            Meta {
                size: 100,
                mtime: 60,
                ..Default::default()
            },
        );
        let by = |key, desc, folders_first| {
            find_with(
                &ix,
                "",
                Opts::default(),
                Order {
                    key,
                    desc,
                    folders_first,
                },
            )
        };
        assert_eq!(by(SortKey::Name, false, false)[3..5], ["mmm.txt", "Music"]);
        assert_eq!(by(SortKey::Size, true, false)[0], "song two.flac");
        assert_eq!(by(SortKey::Modified, true, false)[0], "mmm.txt");
        assert_eq!(by(SortKey::Path, false, false)[..2], ["C:", "Docs"]);
        assert_eq!(
            by(SortKey::Path, false, false).last().unwrap(),
            "song two.flac"
        );
        assert_eq!(by(SortKey::Name, false, true)[4], "Café Song.mp3");
    }
    #[test]
    fn scan_agrees_with_plain_test() {
        // Many names, random-ish content: the fast scan must equal a naive search.
        let mut c = Chunk::default();
        c.push(
            "C:",
            NONE,
            0,
            Meta {
                attr: ATTR_DIR,
                ..Default::default()
            },
        );
        let mut x = 12345u64;
        let mut all = vec!["c:".to_string()];
        for _ in 0..60_000 {
            let mut s = String::new();
            for _ in 0..(x >> 60) + 3 {
                x = x
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                s.push((b'a' + (x >> 33) as u8 % 6) as char);
            }
            c.push(&s, 0, NONE, Meta::default());
            all.push(s);
        }
        let ix = Index::build(vec![c]);
        for p in ["a", "ab", "abc", "fade", "ffff", "zz"] {
            let want = all.iter().filter(|s| s.contains(p)).count();
            assert_eq!(find_with(&ix, p, Opts::default(), NAME).len(), want, "{p}");
        }
    }
}

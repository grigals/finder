//! The in-memory file index: flat arrays sorted by name, plus a short unsorted tail for live changes.
use hashbrown::HashTable;
use rayon::prelude::*;
use unicode_normalization::char::{decompose_canonical, is_combining_mark};

pub const NONE: u32 = u32::MAX;
pub const DEAD: u32 = 1 << 31;
pub const ATTR_HIDDEN: u32 = 0x2;
pub const ATTR_SYSTEM: u32 = 0x4;
pub const ATTR_DIR: u32 = 0x10;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Meta {
    pub size: u64,
    pub mtime: u32,
    pub ctime: u32,
    pub attr: u32,
}

/// One entry as produced by a scanner. `token` names a folder so children can refer to it as `parent`.
#[derive(Clone, Copy, Debug)]
pub struct Raw {
    pub name_off: u32,
    pub name_len: u32,
    pub parent: u32,
    pub token: u32,
    pub meta: Meta,
}

#[derive(Default)]
pub struct Chunk {
    pub names: Vec<u8>,
    pub entries: Vec<Raw>,
}

impl Chunk {
    pub fn push(&mut self, name: &str, parent: u32, token: u32, meta: Meta) {
        let name_off = self.names.len() as u32;
        self.names.extend_from_slice(name.as_bytes());
        self.entries.push(Raw {
            name_off,
            name_len: name.len() as u32,
            parent,
            token,
            meta,
        });
    }
    pub fn push_utf16(&mut self, name: &[u16], parent: u32, token: u32, meta: Meta) {
        let name_off = self.names.len() as u32;
        if name.iter().all(|&c| c < 0x80) {
            self.names.extend(name.iter().map(|&c| c as u8));
        } else {
            for c in char::decode_utf16(name.iter().copied()) {
                let mut b = [0; 4];
                let c = c.unwrap_or('\u{FFFD}');
                self.names
                    .extend_from_slice(c.encode_utf8(&mut b).as_bytes());
            }
        }
        let name_len = self.names.len() as u32 - name_off;
        self.entries.push(Raw {
            name_off,
            name_len,
            parent,
            token,
            meta,
        });
    }
}

pub fn filetime_to_unix(ft: i64) -> u32 {
    let s = ft / 10_000_000 - 11_644_473_600;
    s.clamp(0, u32::MAX as i64) as u32
}

pub fn fold_char(c: char, lower: bool, strip: bool, out: &mut Vec<u8>) {
    let mut emit = |c: char| {
        let mut b = [0; 4];
        out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
    };
    if c.is_ascii() {
        emit(if lower { c.to_ascii_lowercase() } else { c });
        return;
    }
    // Hangul syllables and CJK have no diacritics worth stripping.
    let mut base = c;
    if strip && !('\u{2E80}'..='\u{D7FF}').contains(&c) {
        if is_combining_mark(c) {
            return;
        }
        let mut first = true;
        decompose_canonical(c, |d| {
            if first {
                base = d;
                first = false;
            }
        });
    }
    if lower {
        base.to_lowercase().for_each(emit);
    } else {
        emit(base);
    }
}

pub fn fold_into(s: &str, lower: bool, strip: bool, out: &mut Vec<u8>) {
    if s.is_ascii() {
        let a = out.len();
        out.extend_from_slice(s.as_bytes());
        if lower {
            out[a..].make_ascii_lowercase();
        }
        return;
    }
    s.chars().for_each(|c| fold_char(c, lower, strip, out));
}

pub fn fold(s: &str) -> Vec<u8> {
    let mut v = Vec::with_capacity(s.len());
    fold_into(s, true, true, &mut v);
    v
}

fn hash_key(parent: u32, fold: &[u8]) -> u64 {
    // Simple multiplicative mixing: fast and good enough for a lookup table that compares keys.
    let mut h = mix(parent as u64, 0);
    for c in fold.chunks(8) {
        let mut b = [0u8; 8];
        b[..c.len()].copy_from_slice(c);
        h = mix(u64::from_le_bytes(b), h);
    }
    h ^ (h >> 29)
}
#[inline]
fn mix(v: u64, h: u64) -> u64 {
    (h.rotate_left(5) ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

#[derive(Default)]
pub struct Index {
    pub names: Vec<u8>,
    pub noff: Vec<u32>,
    pub folds: Vec<u8>,
    pub foff: Vec<u32>,
    pub parent: Vec<u32>,
    pub size: Vec<u64>,
    pub mtime: Vec<u32>,
    pub ctime: Vec<u32>,
    pub attr: Vec<u32>,
    /// Ids below this are in name order.
    pub sorted: usize,
    pub alive: usize,
    /// Changes when ids are renumbered (a full rebuild).
    pub epoch: u64,
    /// Changes on every structural change.
    pub generation: u64,
    lookup: Option<HashTable<u32>>,
    dead_dirs: bool,
}

pub fn prefix_key(b: &[u8]) -> u64 {
    let mut k = [0u8; 8];
    let n = b.len().min(8);
    k[..n].copy_from_slice(&b[..n]);
    u64::from_be_bytes(k)
}

impl Index {
    pub fn len(&self) -> usize {
        self.parent.len()
    }
    #[inline]
    pub fn name_bytes(&self, i: u32) -> &[u8] {
        let i = i as usize;
        &self.names[self.noff[i] as usize..self.noff[i + 1] as usize - 1]
    }
    /// Name order; the same names go by the folders they are in, from the drive down. Ids alone don't settle that:
    /// folders are read on several threads, so the ids of equal names differ from one scan to the next.
    pub fn by_name_then_folder(&self, a: u32, b: u32) -> std::cmp::Ordering {
        let folders = |i: u32| {
            let mut v = vec![];
            let mut c = self.parent[i as usize];
            while c != NONE && v.len() < 1024 {
                v.push(c);
                c = self.parent[c as usize];
            }
            v
        };
        self.fold(a).cmp(self.fold(b)).then_with(|| {
            let (x, y) = (folders(a), folders(b));
            let names = |v: &[u32]| v.iter().rev().map(|&c| self.fold(c)).collect::<Vec<_>>();
            names(&x).cmp(&names(&y)).then(a.cmp(&b))
        })
    }
    /// The stored name (for a root: its full path).
    pub fn raw_name(&self, i: u32) -> &str {
        std::str::from_utf8(self.name_bytes(i)).unwrap_or("\u{FFFD}")
    }
    /// The name to show (for a root folder: its last part).
    pub fn name(&self, i: u32) -> &str {
        let n = self.raw_name(i);
        if self.parent[i as usize] == NONE {
            n.rsplit('\\').next().unwrap_or(n)
        } else {
            n
        }
    }
    #[inline]
    pub fn fold(&self, i: u32) -> &[u8] {
        let i = i as usize;
        &self.folds[self.foff[i] as usize..self.foff[i + 1] as usize - 1]
    }
    #[inline]
    pub fn is_dir(&self, i: u32) -> bool {
        self.attr[i as usize] & ATTR_DIR != 0
    }
    #[inline]
    pub fn is_alive(&self, i: u32) -> bool {
        self.attr[i as usize] & DEAD == 0
    }
    pub fn path(&self, i: u32) -> String {
        let mut chain = [0u32; 256];
        let mut n = 0;
        let mut c = i;
        while c != NONE && n < 256 {
            chain[n] = c;
            n += 1;
            c = self.parent[c as usize];
        }
        let mut s = String::with_capacity(n * 16);
        for k in (0..n).rev() {
            if !s.is_empty() {
                s.push('\\');
            }
            s.push_str(self.raw_name(chain[k]));
        }
        s
    }
    /// The folder an entry is in, as shown in the Path column.
    pub fn folder(&self, i: u32) -> String {
        let p = self.parent[i as usize];
        if p == NONE {
            let n = self.raw_name(i);
            return n.rfind('\\').map_or(String::new(), |k| n[..k].to_string());
        }
        let mut s = self.path(p);
        if s.ends_with(':') {
            s.push('\\');
        }
        s
    }
    pub fn full_path(&self, i: u32) -> String {
        let mut s = self.path(i);
        if s.ends_with(':') {
            s.push('\\');
        }
        s
    }
    pub fn ext(&self, i: u32) -> &[u8] {
        if self.is_dir(i) {
            return b"";
        }
        let f = self.fold(i);
        memchr::memrchr(b'.', f).map_or(b"", |k| &f[k + 1..])
    }
    pub fn memory(&self) -> usize {
        self.names.capacity()
            + self.folds.capacity()
            + self.noff.capacity() * 4
            + self.foff.capacity() * 4
            + self.parent.capacity() * 4
            + self.size.capacity() * 8
            + self.mtime.capacity() * 4
            + self.ctime.capacity() * 4
            + self.attr.capacity() * 4
            + self.lookup.as_ref().map_or(0, |l| l.capacity() * 5)
    }

    /// Builds an index from scanner output, sorting everything by name.
    pub fn build(mut chunks: Vec<Chunk>) -> Index {
        // Large chunks are split so that folding spreads over all cores.
        let total: usize = chunks.iter().map(|c| c.entries.len()).sum();
        chunks.retain(|c| !c.entries.is_empty());
        let mut parts: Vec<(usize, usize, usize)> = vec![];
        for (ci, c) in chunks.iter().enumerate() {
            let mut a = 0;
            while a < c.entries.len() {
                let b = (a + 16384).min(c.entries.len());
                parts.push((ci, a, b));
                a = b;
            }
        }
        let folded: Vec<(Vec<u8>, Vec<u32>)> = parts
            .par_iter()
            .map(|&(ci, a, b)| {
                let c = &chunks[ci];
                let mut buf = Vec::with_capacity((b - a) * 24);
                let mut off = Vec::with_capacity(b - a + 1);
                off.push(0);
                for e in &c.entries[a..b] {
                    let s = &c.names[e.name_off as usize..(e.name_off + e.name_len) as usize];
                    fold_into(std::str::from_utf8(s).unwrap_or(""), true, true, &mut buf);
                    off.push(buf.len() as u32);
                }
                (buf, off)
            })
            .collect();
        let get = |p: u32, i: u32| -> &[u8] {
            let (b, o) = &folded[p as usize];
            &b[o[i as usize] as usize..o[i as usize + 1] as usize]
        };
        let mut keys: Vec<(u64, u32, u32)> = parts
            .par_iter()
            .enumerate()
            .flat_map_iter(|(p, &(_, a, b))| (0..(b - a) as u32).map(move |i| (p as u32, i)))
            .map(|(p, i)| (prefix_key(get(p, i)), p, i))
            .collect();
        keys.par_sort_unstable_by(|x, y| {
            x.0.cmp(&y.0)
                .then_with(|| get(x.1, x.2).cmp(get(y.1, y.2)))
                .then_with(|| (x.1, x.2).cmp(&(y.1, y.2)))
        });
        let raw = |p: u32, i: u32| -> (&Chunk, &Raw) {
            let (ci, a, _) = parts[p as usize];
            let c = &chunks[ci];
            (c, &c.entries[a + i as usize])
        };
        let max_token = chunks
            .par_iter()
            .flat_map_iter(|c| c.entries.iter())
            .map(|e| if e.token == NONE { 0 } else { e.token })
            .max()
            .unwrap_or(0);
        let mut map = vec![NONE; max_token as usize + 1];
        for (id, k) in keys.iter().enumerate() {
            let t = raw(k.1, k.2).1.token;
            if t != NONE {
                map[t as usize] = id as u32;
            }
        }
        struct Block {
            names: Vec<u8>,
            folds: Vec<u8>,
            nlen: Vec<u32>,
            flen: Vec<u32>,
            meta: Vec<(u32, Meta)>,
        }
        let blocks: Vec<Block> = keys
            .par_chunks(16384)
            .map(|ks| {
                let mut b = Block {
                    names: Vec::with_capacity(ks.len() * 24),
                    folds: Vec::with_capacity(ks.len() * 24),
                    nlen: Vec::with_capacity(ks.len()),
                    flen: Vec::with_capacity(ks.len()),
                    meta: Vec::with_capacity(ks.len()),
                };
                for &(_, p, i) in ks {
                    let (c, e) = raw(p, i);
                    b.names.extend_from_slice(
                        &c.names[e.name_off as usize..(e.name_off + e.name_len) as usize],
                    );
                    b.names.push(0);
                    b.nlen.push(e.name_len + 1);
                    let f = get(p, i);
                    b.folds.extend_from_slice(f);
                    b.folds.push(0);
                    b.flen.push(f.len() as u32 + 1);
                    let mut m = e.meta;
                    m.attr &= !DEAD;
                    let mut parent = NONE;
                    if e.parent != NONE {
                        parent = map.get(e.parent as usize).copied().unwrap_or(NONE);
                        if parent == NONE {
                            m.attr |= DEAD; // its folder was never seen
                        }
                    }
                    b.meta.push((parent, m));
                }
                b
            })
            .collect();
        drop(keys);
        drop(folded);
        drop(chunks);
        let mut ix = Index {
            names: Vec::with_capacity(blocks.iter().map(|b| b.names.len()).sum::<usize>() + 65536),
            folds: Vec::with_capacity(blocks.iter().map(|b| b.folds.len()).sum::<usize>() + 65536),
            noff: Vec::with_capacity(total + 1),
            foff: Vec::with_capacity(total + 1),
            parent: Vec::with_capacity(total),
            size: Vec::with_capacity(total),
            mtime: Vec::with_capacity(total),
            ctime: Vec::with_capacity(total),
            attr: Vec::with_capacity(total),
            sorted: total,
            generation: 1,
            ..Default::default()
        };
        let (mut no, mut fo) = (0u32, 0u32);
        ix.noff.push(0);
        ix.foff.push(0);
        for b in blocks {
            ix.names.extend_from_slice(&b.names);
            ix.folds.extend_from_slice(&b.folds);
            for (n, f) in b.nlen.iter().zip(&b.flen) {
                no += n;
                fo += f;
                ix.noff.push(no);
                ix.foff.push(fo);
            }
            for (p, m) in b.meta {
                ix.parent.push(p);
                ix.size.push(m.size);
                ix.mtime.push(m.mtime);
                ix.ctime.push(m.ctime);
                ix.attr.push(m.attr);
            }
        }
        ix.dead_dirs = ix.attr.iter().any(|a| a & DEAD != 0 && a & ATTR_DIR != 0);
        ix.break_cycles();
        ix.sweep();
        ix.recount();
        ix
    }

    fn recount(&mut self) {
        self.alive = self.attr.par_iter().filter(|a| *a & DEAD == 0).count();
    }

    /// Damaged data could make a folder its own ancestor; such folders are dropped.
    fn break_cycles(&mut self) {
        let bad: Vec<u32> = (0..self.len() as u32)
            .into_par_iter()
            .filter(|&i| {
                let (mut c, mut n) = (i, 0);
                while c != NONE && n < 1024 {
                    c = self.parent[c as usize];
                    n += 1;
                }
                c != NONE
            })
            .collect();
        for i in bad {
            self.parent[i as usize] = NONE;
            self.attr[i as usize] |= DEAD;
            self.dead_dirs = true;
        }
    }

    pub fn meta(&self, i: u32) -> Meta {
        let i = i as usize;
        Meta {
            size: self.size[i],
            mtime: self.mtime[i],
            ctime: self.ctime[i],
            attr: self.attr[i],
        }
    }

    /// Drives and indexed folders.
    pub fn roots(&self) -> Vec<u32> {
        (0..self.len() as u32)
            .filter(|&i| self.parent[i as usize] == NONE && self.is_alive(i))
            .collect()
    }

    // ---- live changes ----

    pub fn has_lookup(&self) -> bool {
        self.lookup.is_some()
    }
    pub fn make_lookup(&self) -> HashTable<u32> {
        let hashes: Vec<u64> = (0..self.len() as u32)
            .into_par_iter()
            .map(|i| hash_key(self.parent[i as usize], self.fold(i)))
            .collect();
        let mut t = HashTable::with_capacity(self.alive + self.alive / 8 + 1024);
        for i in 0..self.len() as u32 {
            if self.is_alive(i) {
                t.insert_unique(hashes[i as usize], i, |&j| hashes[j as usize]);
            }
        }
        t
    }
    pub fn set_lookup(&mut self, t: HashTable<u32>) {
        self.lookup = Some(t);
    }
    pub fn find(&self, parent: u32, name: &str) -> Option<u32> {
        let f = fold(name);
        let t = self.lookup.as_ref()?;
        let h = hash_key(parent, &f);
        let same = |i: &u32| self.parent[*i as usize] == parent && self.fold(*i) == &f[..];
        // Names differing only in case or accents share a key: prefer the exact one,
        // then one that differs in case only.
        let mut best = None;
        for &i in t.iter_hash(h) {
            if same(&i) {
                let n = self.raw_name(i);
                if n == name {
                    return Some(i);
                }
                if n.to_lowercase() == name.to_lowercase() {
                    best = Some(i);
                }
            }
        }
        best
    }
    pub fn find_path(&self, root: u32, rel: &str) -> Option<u32> {
        rel.split('\\')
            .filter(|p| !p.is_empty())
            .try_fold(root, |d, p| self.find(d, p))
    }
    fn lookup_insert(&mut self, i: u32) {
        if let Some(mut t) = self.lookup.take() {
            let h = hash_key(self.parent[i as usize], self.fold(i));
            t.insert_unique(h, i, |&j| hash_key(self.parent[j as usize], self.fold(j)));
            self.lookup = Some(t);
        }
    }
    fn lookup_remove(&mut self, i: u32) {
        if let Some(mut t) = self.lookup.take() {
            let h = hash_key(self.parent[i as usize], self.fold(i));
            if let Ok(e) = t.find_entry(h, |&j| j == i) {
                e.remove();
            }
            self.lookup = Some(t);
        }
    }
    /// Adds an entry; `None` when the index is at its size limit.
    pub fn add(&mut self, parent: u32, name: &str, m: Meta) -> Option<u32> {
        if name.is_empty()
            || self.names.len() + name.len() > u32::MAX as usize - 16
            || self.folds.len() + name.len() * 3 > u32::MAX as usize - 16
        {
            return None;
        }
        let id = self.len() as u32;
        self.names.extend_from_slice(name.as_bytes());
        self.names.push(0);
        fold_into(name, true, true, &mut self.folds);
        self.folds.push(0);
        if self.noff.is_empty() {
            self.noff.push(0);
            self.foff.push(0);
        }
        self.noff.push(self.names.len() as u32);
        self.foff.push(self.folds.len() as u32);
        self.parent.push(parent);
        self.size.push(m.size);
        self.mtime.push(m.mtime);
        self.ctime.push(m.ctime);
        self.attr.push(m.attr & !DEAD);
        self.alive += 1;
        self.generation += 1;
        self.lookup_insert(id);
        Some(id)
    }
    pub fn set_meta(&mut self, i: u32, m: Meta) {
        let k = i as usize;
        self.size[k] = m.size;
        self.mtime[k] = m.mtime;
        self.ctime[k] = m.ctime;
        self.attr[k] = (m.attr & !DEAD & !ATTR_DIR) | (self.attr[k] & (DEAD | ATTR_DIR));
    }
    /// Removes an entry. After removing folders call `sweep` to drop what was inside.
    pub fn remove(&mut self, i: u32) {
        if !self.is_alive(i) {
            return;
        }
        self.lookup_remove(i);
        self.attr[i as usize] |= DEAD;
        self.alive -= 1;
        self.generation += 1;
        self.dead_dirs |= self.is_dir(i);
    }
    pub fn rename(&mut self, i: u32, new_name: &str) -> Option<u32> {
        let m = self.meta(i);
        let p = self.parent[i as usize];
        let n = self.add(p, new_name, m)?;
        if self.is_dir(i) {
            let kids: Vec<u32> = self
                .parent
                .iter()
                .enumerate()
                .filter(|(_, p)| **p == i)
                .map(|(k, _)| k as u32)
                .collect();
            for k in kids {
                let live = self.is_alive(k);
                if live {
                    self.lookup_remove(k);
                }
                self.parent[k as usize] = n;
                if live {
                    self.lookup_insert(k);
                }
            }
        }
        self.remove(i);
        Some(n)
    }
    /// Drops everything inside removed folders.
    pub fn sweep(&mut self) {
        if !self.dead_dirs {
            return;
        }
        self.dead_dirs = false;
        let n = self.len();
        let mut st = vec![0u8; n]; // 0 unknown, 1 alive, 2 dead
        let mut chain = vec![];
        for i in 0..n {
            let mut c = i;
            chain.clear();
            let v = loop {
                if st[c] != 0 {
                    break st[c];
                }
                chain.push(c);
                if self.attr[c] & DEAD != 0 {
                    break 2;
                }
                if self.parent[c] == NONE || chain.len() > 4096 {
                    break 1;
                }
                c = self.parent[c] as usize;
            };
            for &k in &chain {
                st[k] = v;
            }
            if v == 2 && self.attr[i] & DEAD == 0 {
                self.remove(i as u32);
            }
        }
        self.dead_dirs = false;
    }

    /// Repacks the index: tail merged into sorted order, removed entries gone.
    pub fn compacted(&self) -> Index {
        let mut c = Chunk::default();
        for i in 0..self.len() as u32 {
            if self.is_alive(i) {
                let token = if self.is_dir(i) { i } else { NONE };
                c.push(
                    self.raw_name(i),
                    self.parent[i as usize],
                    token,
                    self.meta(i),
                );
            }
        }
        Index::build(vec![c])
    }

    // ---- saving ----

    const MAGIC: &'static [u8; 8] = b"SWFIDX04";

    pub fn save(
        &self,
        path: &std::path::Path,
        roots_key: &str,
        extra: &str,
    ) -> std::io::Result<()> {
        use std::io::Write;
        let tmp = path.with_extension("tmp");
        let mut f = std::fs::File::create(&tmp)?;
        let mut head = Vec::new();
        head.extend_from_slice(Self::MAGIC);
        for v in [
            self.len(),
            self.names.len(),
            self.folds.len(),
            self.sorted,
            roots_key.len(),
            extra.len(),
        ] {
            head.extend_from_slice(&(v as u64).to_le_bytes());
        }
        head.extend_from_slice(roots_key.as_bytes());
        head.extend_from_slice(extra.as_bytes());
        f.write_all(&head)?;
        f.write_all(&self.names)?;
        f.write_all(&self.folds)?;
        for v in [
            &self.noff,
            &self.foff,
            &self.parent,
            &self.mtime,
            &self.ctime,
            &self.attr,
        ] {
            f.write_all(bytemuck::cast_slice(v))?;
        }
        f.write_all(bytemuck::cast_slice(&self.size))?;
        drop(f);
        std::fs::rename(tmp, path)
    }

    /// The index and the extra text saved with it.
    pub fn load(path: &std::path::Path, roots_key: &str) -> Option<(Index, String)> {
        use std::io::Read;
        let mut f = std::fs::File::open(path).ok()?;
        let flen = f.metadata().ok()?.len();
        let mut head = [0u8; 56];
        f.read_exact(&mut head).ok()?;
        if &head[..8] != Self::MAGIC {
            return None;
        }
        let g = |k: usize| {
            let mut b = [0u8; 8];
            b.copy_from_slice(&head[8 + k * 8..16 + k * 8]);
            u64::from_le_bytes(b)
        };
        let (n, nl, fl, sorted, kl, xl) = (g(0), g(1), g(2), g(3), g(4), g(5));
        if n == 0
            || [n, nl, fl].iter().any(|v| *v >= u32::MAX as u64)
            || sorted > n
            || kl > 1 << 20
            || xl > 1 << 20
        {
            return None;
        }
        if flen != 56 + kl + xl + nl + fl + (n + 1) * 8 + n * 16 + n * 8 {
            return None;
        }
        let mut key = vec![0; kl as usize];
        f.read_exact(&mut key).ok()?;
        if key != roots_key.as_bytes() {
            return None;
        }
        let mut extra = vec![0; xl as usize];
        f.read_exact(&mut extra).ok()?;
        let mut bytes = |n: u64| -> Option<Vec<u8>> {
            let mut v = vec![0u8; n as usize];
            f.read_exact(&mut v).ok()?;
            Some(v)
        };
        let names = bytes(nl)?;
        let folds = bytes(fl)?;
        let mut words = |n: u64| -> Option<Vec<u32>> {
            let mut v = vec![0u32; n as usize];
            f.read_exact(bytemuck::cast_slice_mut(&mut v)).ok()?;
            Some(v)
        };
        let noff = words(n + 1)?;
        let foff = words(n + 1)?;
        let parent = words(n)?;
        let mtime = words(n)?;
        let ctime = words(n)?;
        let attr = words(n)?;
        let mut size = vec![0u64; n as usize];
        f.read_exact(bytemuck::cast_slice_mut(&mut size)).ok()?;
        // A damaged file must never crash the program.
        let ok = |o: &[u32], b: &[u8]| {
            o.first() == Some(&0)
                && o.last().is_some_and(|&l| l as usize == b.len())
                && o.par_windows(2).all(|w| w[0] < w[1])
        };
        if !ok(&noff, &names)
            || !ok(&foff, &folds)
            || !parent.par_iter().all(|&p| p == NONE || (p as u64) < n)
        {
            return None;
        }
        if !noff
            .par_windows(2)
            .all(|w| std::str::from_utf8(&names[w[0] as usize..w[1] as usize]).is_ok())
        {
            return None;
        }
        let mut ix = Index {
            names,
            noff,
            folds,
            foff,
            parent,
            size,
            mtime,
            ctime,
            attr,
            sorted: sorted as usize,
            generation: 1,
            ..Default::default()
        };
        ix.break_cycles();
        ix.sweep();
        ix.recount();
        Some((ix, String::from_utf8(extra).unwrap_or_default()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn m(dir: bool, size: u64) -> Meta {
        Meta {
            size,
            attr: if dir { ATTR_DIR } else { 0 },
            ..Default::default()
        }
    }
    pub fn sample() -> Index {
        let mut a = Chunk::default();
        a.push("C:", NONE, 0, m(true, 0));
        a.push("Zoo", 0, 1, m(true, 0));
        a.push("Été.txt", 1, NONE, m(false, 5));
        a.push("alpha.TXT", 1, NONE, m(false, 7));
        let mut b = Chunk::default();
        b.push("deep", 1, 2, m(true, 0));
        b.push("x.bin", 2, NONE, m(false, 1));
        b.push("orphan", 77, NONE, m(false, 1));
        Index::build(vec![a, b])
    }
    #[test]
    fn builds_sorted_with_paths() {
        let ix = sample();
        assert_eq!(ix.alive, 6);
        let names: Vec<_> = (0..ix.len() as u32)
            .filter(|&i| ix.is_alive(i))
            .map(|i| ix.path(i))
            .collect();
        assert_eq!(
            names,
            [
                "C:\\Zoo\\alpha.TXT",
                "C:",
                "C:\\Zoo\\deep",
                "C:\\Zoo\\Été.txt",
                "C:\\Zoo\\deep\\x.bin",
                "C:\\Zoo"
            ]
        );
    }
    #[test]
    fn live_changes() {
        let mut ix = sample();
        let t = ix.make_lookup();
        ix.set_lookup(t);
        let root = ix.roots()[0];
        let zoo = ix.find(root, "ZOO").unwrap();
        let new = ix.rename(zoo, "Ark").unwrap();
        assert!(ix.find(root, "zoo").is_none());
        let x = ix.find_path(root, "ark\\deep\\X.BIN").unwrap();
        assert_eq!(ix.path(x), "C:\\Ark\\deep\\x.bin");
        ix.sweep();
        assert_eq!(ix.alive, 6);
        ix.remove(new);
        ix.sweep();
        assert_eq!(ix.alive, 1);
        assert_eq!(ix.compacted().len(), 1);
    }
    #[test]
    fn save_load() {
        let ix = sample();
        let p = std::env::temp_dir().join(format!("finder-test-{}.db", std::process::id()));
        ix.save(&p, "k", "more").unwrap();
        assert!(Index::load(&p, "other").is_none());
        let (b, more) = Index::load(&p, "k").unwrap();
        assert_eq!(more, "more");
        assert_eq!((b.alive, &b.names), (ix.alive, &ix.names));
        let mut d = std::fs::read(&p).unwrap();
        d.truncate(d.len() - 3);
        std::fs::write(&p, &d).unwrap();
        assert!(Index::load(&p, "k").is_none());
        let _ = std::fs::remove_file(&p);
    }
    /// A damaged index file may be refused or give odd results, but must never crash.
    #[test]
    fn damaged_files_never_crash() {
        let p = std::env::temp_dir().join(format!("finder-damage-{}.db", std::process::id()));
        sample().save(&p, "k", "more").unwrap();
        let good = std::fs::read(&p).unwrap();
        for at in 0..good.len() {
            for v in [0, 0xFF] {
                let mut d = good.clone();
                if d[at] == v {
                    continue;
                }
                d[at] = v;
                std::fs::write(&p, &d).unwrap();
                if let Some((ix, _)) = Index::load(&p, "k") {
                    for i in 0..ix.len() as u32 {
                        let _ = (
                            ix.full_path(i),
                            ix.folder(i),
                            ix.ext(i).len(),
                            ix.fold(i).len(),
                        );
                    }
                }
            }
        }
        std::fs::remove_file(&p).unwrap();
        assert!(Index::load(&p, "k").is_none());
    }
}

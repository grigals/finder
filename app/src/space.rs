//! What takes up space: how much is in every folder, from the sizes in the index. Nothing is read from the disk.
use crate::index::{DEAD, Index, NONE};
use crate::journal::AWAY;
use crate::shell;

/// What is in every folder, with the folders inside it.
#[derive(Default)]
pub struct Sizes {
    pub epoch: u64,
    pub generation: u64,
    bytes: Vec<u64>,
    files: Vec<u32>,
    away: Vec<u32>,
}

/// One folder or file.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: String,
    pub dir: bool,
    pub bytes: u64,
    pub files: u32,
    /// Files that are online-only; they take no space here.
    pub away: u32,
    /// Of a drive: how much is free, and how much there is in all.
    pub drive: Option<(u64, u64)>,
}

/// One folder and what is in it, largest first.
#[derive(Default)]
pub struct View {
    /// The names from the drive down; empty for all drives.
    pub trail: Vec<String>,
    pub rows: Vec<Row>,
    pub bytes: u64,
    pub files: u64,
    pub away: u64,
    pub drive: Option<(u64, u64)>,
    pub epoch: u64,
    pub generation: u64,
}

impl Sizes {
    pub fn of(ix: &Index) -> Sizes {
        let n = ix.len();
        let mut s = Sizes {
            epoch: ix.epoch,
            generation: ix.generation,
            bytes: vec![0; n],
            files: vec![0; n],
            away: vec![0; n],
        };
        let mut depth = vec![0u16; n]; // 0: not known yet
        let mut dirs: Vec<Vec<u32>> = vec![];
        let mut chain = vec![];
        for i in 0..n as u32 {
            let k = i as usize;
            if ix.attr[k] & DEAD != 0 {
                continue;
            }
            if !ix.is_dir(i) {
                let p = ix.parent[k];
                if p != NONE {
                    let away = ix.attr[k] & AWAY != 0;
                    let bytes = if away { 0 } else { ix.size[k] };
                    s.add(p, bytes, 1, away as u32);
                }
                continue;
            }
            let mut c = i;
            while c != NONE && depth[c as usize] == 0 && chain.len() < 4096 {
                chain.push(c);
                c = ix.parent[c as usize];
            }
            let mut d = if c == NONE { 0 } else { depth[c as usize] };
            while let Some(x) = chain.pop() {
                d = d.saturating_add(1);
                depth[x as usize] = d;
            }
            let d = depth[k] as usize;
            if dirs.len() <= d {
                dirs.resize(d + 1, vec![]);
            }
            dirs[d].push(i);
        }
        // The deepest first, so that every folder is complete before it counts for the one it is in.
        for &i in dirs.iter().rev().flatten() {
            let p = ix.parent[i as usize];
            if p != NONE {
                let k = i as usize;
                s.add(p, s.bytes[k], s.files[k], s.away[k]);
            }
        }
        s
    }

    fn add(&mut self, to: u32, bytes: u64, files: u32, away: u32) {
        let k = to as usize;
        self.bytes[k] = self.bytes[k].saturating_add(bytes);
        self.files[k] = self.files[k].saturating_add(files);
        self.away[k] = self.away[k].saturating_add(away);
    }

    fn dir(&self, ix: &Index, i: u32) -> Row {
        let k = i as usize;
        Row {
            name: ix.raw_name(i).to_string(),
            dir: true,
            bytes: self.bytes[k],
            files: self.files[k],
            away: self.away[k],
            drive: None,
        }
    }

    /// The folder at the end of the names, or the nearest one above it that is there.
    pub fn view(&self, ix: &Index, trail: &[String]) -> View {
        let mut v = View {
            epoch: ix.epoch,
            generation: ix.generation,
            ..Default::default()
        };
        let inside = |of: u32| {
            (0..self.bytes.len().min(ix.len()) as u32)
                .filter(move |&i| ix.parent[i as usize] == of && ix.is_alive(i))
        };
        let mut at = NONE;
        for name in trail {
            let Some(i) = inside(at).find(|&i| ix.is_dir(i) && ix.raw_name(i) == name) else {
                break;
            };
            at = i;
            v.trail.push(name.clone());
        }
        v.rows = inside(at)
            .map(|i| {
                if ix.is_dir(i) {
                    self.dir(ix, i)
                } else {
                    Row::file(ix, i)
                }
            })
            .collect();
        v.rows
            .sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
        for r in &v.rows {
            v.bytes = v.bytes.saturating_add(r.bytes);
            v.files += r.files as u64;
            v.away += r.away as u64;
        }
        v
    }
}

impl Row {
    fn file(ix: &Index, i: u32) -> Row {
        let away = ix.attr[i as usize] & AWAY != 0;
        Row {
            name: ix.raw_name(i).to_string(),
            dir: false,
            bytes: if away { 0 } else { ix.size[i as usize] },
            files: 1,
            away: away as u32,
            drive: None,
        }
    }
}

impl View {
    /// Asks Windows how full the drives are.
    pub fn look_at_drives(&mut self) {
        match self.trail.as_slice() {
            [] => {
                for r in &mut self.rows {
                    r.drive = shell::room(&r.name);
                }
            }
            [d] => self.drive = shell::room(d),
            _ => {}
        }
    }

    /// What is in use on the drive beyond what is listed, where that can be told.
    pub fn elsewhere(&self) -> Option<u64> {
        let (free, all) = self.drive?;
        let rest = all.checked_sub(free)?.checked_sub(self.bytes)?;
        (rest > 0).then_some(rest)
    }

    pub fn path(&self, row: &Row) -> String {
        let mut p = self.trail.join("\\");
        if !p.is_empty() {
            p.push('\\');
        }
        p.push_str(&row.name);
        if p.ends_with(':') {
            p.push('\\');
        }
        p
    }
}

/// A part of the map: left, top, width and height.
pub type Block = [f32; 4];

/// Blocks that fill an area, as large as the values say and as square as they can be. The values must be more than 0,
/// the largest first.
pub fn blocks(values: &[f64], area: Block) -> Vec<Block> {
    let total: f64 = values.iter().sum();
    let mut out = Vec::with_capacity(values.len());
    if values.is_empty() || total <= 0.0 {
        return out;
    }
    let [mut x, mut y, mut w, mut h] = area.map(|v| v as f64);
    let scale = w * h / total;
    let mut k = 0;
    while k < values.len() {
        let short = w.min(h).max(1e-6);
        // The least square block when these are put in a row along the short side.
        let worst = |sum: f64, small: f64, large: f64| {
            let s2 = sum * sum;
            (short * short * large / s2).max(s2 / (short * short * small))
        };
        let large = values[k] * scale;
        let (mut sum, mut end) = (large, k + 1);
        while end < values.len() {
            let a = values[end] * scale;
            let last = values[end - 1] * scale;
            if worst(sum + a, a, large) > worst(sum, last, large) {
                break;
            }
            sum += a;
            end += 1;
        }
        let deep = sum / short;
        let mut along = 0.0;
        for v in &values[k..end] {
            let len = v * scale / deep;
            out.push(if w >= h {
                [x, y + along, deep, len].map(|v| v as f32)
            } else {
                [x + along, y, len, deep].map(|v| v as f32)
            });
            along += len;
        }
        if w >= h {
            x += deep;
            w = (w - deep).max(0.0);
        } else {
            y += deep;
            h = (h - deep).max(0.0);
        }
        k = end;
    }
    out
}

/// What to search for to list everything in a folder.
pub fn search(folder: &str) -> String {
    format!("in:\"{}\" ", folder.trim_end_matches('\\'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{ATTR_DIR, Chunk, Meta};

    fn m(dir: bool, size: u64) -> Meta {
        Meta {
            size,
            attr: if dir { ATTR_DIR } else { 0 },
            ..Default::default()
        }
    }
    fn names(v: &View) -> Vec<(&str, u64)> {
        v.rows.iter().map(|r| (r.name.as_str(), r.bytes)).collect()
    }
    fn trail(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| s.to_string()).collect()
    }
    fn sample() -> Index {
        let mut c = Chunk::default();
        // Folders come after what is in them, and before it.
        c.push("a.bin", 3, NONE, m(false, 10));
        c.push("deep", 2, 3, m(true, 0));
        c.push("Z", 1, 2, m(true, 0));
        c.push("C:", NONE, 1, m(true, 0));
        c.push("b.bin", 2, NONE, m(false, 5));
        c.push("empty", 1, 4, m(true, 0));
        c.push("big.bin", 1, NONE, m(false, 100));
        let mut away = m(false, 1000);
        away.attr |= AWAY;
        c.push("cloud.bin", 2, NONE, away);
        c.push("D:", NONE, 5, m(true, 0));
        Index::build(vec![c])
    }

    #[test]
    fn adds_up() {
        let ix = sample();
        let s = Sizes::of(&ix);
        let top = s.view(&ix, &[]);
        assert_eq!(names(&top), [("C:", 115), ("D:", 0)]);
        assert_eq!((top.bytes, top.files, top.away), (115, 4, 1));
        let c = s.view(&ix, &trail(&["C:"]));
        assert_eq!(names(&c), [("big.bin", 100), ("Z", 15), ("empty", 0)]);
        assert_eq!(c.path(&c.rows[1]), "C:\\Z");
        assert_eq!(top.path(&top.rows[0]), "C:\\");
        let z = s.view(&ix, &trail(&["C:", "Z"]));
        assert_eq!(names(&z), [("deep", 10), ("b.bin", 5), ("cloud.bin", 0)]);
    }
    #[test]
    fn stays_where_it_can() {
        let mut ix = sample();
        let z = (0..ix.len() as u32)
            .find(|&i| ix.raw_name(i) == "deep")
            .unwrap();
        ix.remove(z);
        ix.sweep();
        let s = Sizes::of(&ix);
        let v = s.view(&ix, &trail(&["C:", "Z", "deep"]));
        assert_eq!(v.trail, ["C:", "Z"]);
        assert_eq!(names(&v), [("b.bin", 5), ("cloud.bin", 0)]);
        // A file is nothing to go into, and other letters are another name.
        assert_eq!(s.view(&ix, &trail(&["C:", "big.bin"])).trail, ["C:"]);
        assert!(s.view(&ix, &trail(&["c:"])).trail.is_empty());
        // What was added since the sizes were taken is left for the next time.
        ix.add(NONE, "E:", m(true, 0));
        assert_eq!(s.view(&ix, &[]).rows.len(), 2);
        assert_eq!(Sizes::of(&ix).view(&ix, &[]).rows.len(), 3);
        assert!(
            Sizes::of(&Index::default())
                .view(&Index::default(), &[])
                .rows
                .is_empty()
        );
    }
    #[test]
    fn the_rest_of_a_drive() {
        let mut v = View {
            bytes: 60,
            drive: Some((30, 100)),
            ..Default::default()
        };
        assert_eq!(v.elsewhere(), Some(10));
        v.bytes = 80; // files with more than one name count more than once
        assert_eq!(v.elsewhere(), None);
        v.drive = None;
        assert_eq!(v.elsewhere(), None);
    }
    #[test]
    fn blocks_fill_the_area() {
        for (w, h) in [(600.0, 300.0), (200.0, 500.0), (50.0, 50.0)] {
            let values = [500.0, 300.0, 120.0, 50.0, 20.0, 5.0, 5.0, 0.001];
            let b = blocks(&values, [10.0, 20.0, w, h]);
            assert_eq!(b.len(), values.len());
            let total: f64 = values.iter().sum();
            for (b, v) in b.iter().zip(values) {
                let share = (b[2] * b[3] / (w * h)) as f64;
                assert!((share - v / total).abs() < 1e-3);
                assert!(b[0] >= 9.9 && b[1] >= 19.9);
                assert!(b[0] + b[2] <= 10.1 + w && b[1] + b[3] <= 20.1 + h);
            }
        }
        assert!(blocks(&[], [0.0; 4]).is_empty());
        assert_eq!(blocks(&[1.0], [0.0, 0.0, 9.0, 4.0]), [[0.0, 0.0, 9.0, 4.0]]);
    }
    #[test]
    fn searches_in_a_folder() {
        use crate::search::{Cache, Order, SortKey, run};
        let mut c = Chunk::default();
        c.push("C:", NONE, 0, m(true, 0));
        c.push("My (old) files!", 0, 1, m(true, 0));
        c.push("in.txt", 1, NONE, m(false, 1));
        c.push("out.txt", 0, NONE, m(false, 1));
        let ix = Index::build(vec![c]);
        let order = Order {
            key: SortKey::Name,
            desc: false,
            folders_first: false,
        };
        for (p, n) in [("C:\\My (old) files!", 1), ("C:\\", 3)] {
            let mut q = crate::query::parse(&search(p), Default::default());
            let stop = std::sync::atomic::AtomicBool::new(false);
            let ids = run(&ix, &mut q, order, &mut Cache::default(), &stop);
            assert_eq!(ids.unwrap().len(), n, "{p}");
        }
    }
}

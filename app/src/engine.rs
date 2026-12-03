//! Keeps the index up to date in the background and answers searches.
use crate::index::{ATTR_DIR, Chunk, Index, Meta, NONE};
use crate::query::{Node, Opts, cost, parse};
use crate::search::{Cache, Order, run};
use crate::settings::Settings;
use crate::walk::{self, Handle, Rules};
use crate::{drives, journal, mft, shell};
use parking_lot::{Condvar, Mutex, RwLock};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};
use windows_sys::Win32::Storage::FileSystem::*;

#[derive(Clone, Default)]
pub struct Status {
    pub indexing: bool,
    pub drives: String,
    pub last_scan: Option<Duration>,
    pub loaded_in: Option<Duration>,
    pub fast: bool,
    /// The index has been brought up to date since the start.
    pub ready: bool,
}

#[derive(Clone)]
pub struct Request {
    pub text: String,
    /// A search of its own that everything found must also match.
    pub filter: String,
    pub opts: Opts,
    pub order: Order,
}

pub struct Results {
    pub ids: Vec<u32>,
    pub epoch: u64,
    pub text: String,
    pub marks: Vec<Vec<u8>>,
    pub error: Option<String>,
    pub took: Duration,
    pub serial: u64,
}

pub enum Msg {
    Change {
        watch: u64,
        root: usize,
        action: u32,
        rel: String,
    },
    Overflow {
        watch: u64,
    },
    /// A drive or folder is no longer being watched.
    Lost {
        watch: u64,
    },
    /// A drive may have come or gone.
    Drives,
    Rescan,
    Configure(Box<Settings>),
    Quit(Sender<()>),
}

pub struct Engine {
    pub index: RwLock<Index>,
    pub status: Mutex<Status>,
    pub found: AtomicUsize,
    pub results: Mutex<Option<Arc<Results>>>,
    pub searching: AtomicBool,
    wake: OnceLock<Box<dyn Fn() + Send + Sync>>,
    request: Mutex<(Option<Request>, u64)>,
    cv: Condvar,
    cancel: Mutex<Arc<AtomicBool>>,
    epoch: AtomicU64,
    stop_scan: AtomicBool,
    stale: AtomicBool,
    tx: Mutex<Sender<Msg>>,
}

pub struct Options {
    /// Where the saved index lives; `None` never saves.
    pub db: Option<PathBuf>,
    /// Whether the saved index is also written, not only read.
    pub save: bool,
    pub watch: bool,
}

impl Engine {
    pub fn start(settings: Settings, o: Options) -> Arc<Engine> {
        let (tx, rx) = channel();
        let e = Arc::new(Engine {
            index: Default::default(),
            status: Default::default(),
            found: AtomicUsize::new(0),
            results: Mutex::new(None),
            searching: AtomicBool::new(false),
            wake: OnceLock::new(),
            request: Mutex::new((None, 0)),
            cv: Condvar::new(),
            cancel: Mutex::new(Default::default()),
            epoch: AtomicU64::new(0),
            stop_scan: AtomicBool::new(false),
            stale: AtomicBool::new(false),
            tx: Mutex::new(tx.clone()),
        });
        let a = e.clone();
        std::thread::spawn(move || a.searcher());
        let a = e.clone();
        if o.watch {
            let t = Mutex::new(tx.clone());
            drives::listen(move || {
                let _ = t.lock().send(Msg::Drives);
            });
        }
        std::thread::spawn(move || {
            let u = Updater {
                e: a,
                settings,
                o,
                rx,
                tx,
                watch: 0,
                roots: vec![],
                rules: Rules::default(),
                watchers: vec![],
                lost: false,
                cursors: HashMap::new(),
                sample: None,
                dirty: false,
                backlog: vec![],
            };
            u.run()
        });
        e
    }
    pub fn set_wake(&self, f: impl Fn() + Send + Sync + 'static) {
        let _ = self.wake.set(Box::new(f));
    }
    fn wake(&self) {
        if let Some(w) = self.wake.get() {
            w();
        }
    }
    pub fn send(&self, m: Msg) {
        if matches!(m, Msg::Configure(_) | Msg::Quit(_)) {
            self.stop_scan.store(true, SeqCst);
        }
        let _ = self.tx.lock().send(m);
    }
    /// Saves the index and stops the updater.
    pub fn quit(&self) {
        let (tx, rx) = channel();
        self.send(Msg::Quit(tx));
        let _ = rx.recv_timeout(Duration::from_secs(5));
    }

    pub fn search(&self, r: Request) {
        self.cancel.lock().store(true, SeqCst);
        let mut g = self.request.lock();
        g.0 = Some(r);
        g.1 += 1;
        self.cv.notify_one();
    }
    /// Runs the current search again because the index changed.
    fn refresh(&self) {
        // Nobody sees the list of a hidden window; it is brought up to date when shown.
        if crate::tray::is_hidden() {
            self.stale.store(true, SeqCst);
            return;
        }
        let mut g = self.request.lock();
        if g.0
            .as_ref()
            .is_some_and(|r| !r.text.to_ascii_lowercase().contains("content:"))
        {
            g.1 += 1;
            self.cv.notify_one();
        }
    }

    /// Call when the window is shown again.
    pub fn shown(&self) {
        if self.stale.swap(false, SeqCst) {
            self.refresh();
        }
    }

    fn searcher(&self) {
        let mut done = 0;
        let mut serial = 0;
        let mut cache = Cache::default();
        loop {
            let (req, ticket) = {
                let mut g = self.request.lock();
                while g.1 == done {
                    self.cv.wait(&mut g);
                }
                // A fresh flag, so cancelling can only hit this run.
                *self.cancel.lock() = Default::default();
                (g.0.clone(), g.1)
            };
            done = ticket;
            let Some(req) = req else { continue };
            let cancel = self.cancel.lock().clone();
            self.searching.store(true, Relaxed);
            let t = Instant::now();
            let mut q = parse(&req.text, req.opts);
            let f = parse(&req.filter, Opts::default()).root;
            if !matches!(f, Node::All) {
                let mut all = match std::mem::replace(&mut q.root, Node::All) {
                    Node::And(v) => v,
                    n => vec![n],
                };
                all.push(f);
                all.sort_by_key(cost);
                q.root = Node::And(all);
            }
            let (ids, epoch) = {
                let ix = self.index.read();
                (run(&ix, &mut q, req.order, &mut cache, &cancel), ix.epoch)
            };
            self.searching.store(false, Relaxed);
            if let Some(ids) = ids {
                serial += 1;
                *self.results.lock() = Some(Arc::new(Results {
                    ids,
                    epoch,
                    text: req.text,
                    marks: q.marks,
                    error: q.error,
                    took: t.elapsed(),
                    serial,
                }));
            }
            self.wake();
        }
    }
    /// Waits without queueing, so the window never stalls behind a long search.
    fn write(&self) -> parking_lot::RwLockWriteGuard<'_, Index> {
        loop {
            if let Some(g) = self.index.try_write() {
                return g;
            }
            std::thread::sleep(Duration::from_micros(500));
        }
    }
    pub fn install(&self, mut ix: Index) {
        ix.epoch = self.epoch.fetch_add(1, SeqCst) + 1;
        let old = std::mem::replace(&mut *self.write(), ix);
        drop(old);
        self.refresh();
        self.wake();
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn scan(
    roots: &[String],
    rules: &Rules,
    elevated: bool,
    found: &AtomicUsize,
    stop: &AtomicBool,
) -> (Index, bool) {
    merge(None, roots, rules, elevated, found, stop)
}

/// Reads `roots`, and keeps what `old` knows about its own roots named with it.
fn merge(
    old: Option<(&Index, &[String])>,
    roots: &[String],
    rules: &Rules,
    elevated: bool,
    found: &AtomicUsize,
    stop: &AtomicBool,
) -> (Index, bool) {
    let tokens = AtomicU32::new(old.map_or(0, |o| o.0.len() as u32));
    let (raw, rest): (Vec<_>, Vec<_>) = roots
        .iter()
        .cloned()
        .partition(|r| elevated && r.ends_with(':') && shell::filesystem(r) == "NTFS");
    let mut walked = rest;
    let mut chunks = vec![];
    let mut fast = false;
    let results: Vec<_> = std::thread::scope(|s| {
        let hs: Vec<_> = raw
            .iter()
            .map(|r| s.spawn(|| mft::scan(r, &tokens, found)))
            .collect();
        let w = s.spawn(|| {
            if walked.is_empty() {
                vec![]
            } else {
                walk::walk(&walked, rules, &tokens, found, stop)
            }
        });
        let v: Vec<_> = hs.into_iter().map(|h| h.join().ok().flatten()).collect();
        chunks.extend(w.join().unwrap_or_default());
        v
    });
    walked.clear();
    for (r, c) in raw.iter().zip(results) {
        match c {
            Some(c) => {
                fast = true;
                chunks.extend(c);
            }
            None => walked.push(r.clone()),
        }
    }
    if !walked.is_empty() {
        chunks.extend(walk::walk(&walked, rules, &tokens, found, stop));
    }
    if let Some((ix, keep)) = old {
        chunks.push(kept(ix, keep));
    }
    let mut ix = Index::build(chunks);
    if fast {
        mft::apply_rules(&mut ix, rules);
    }
    (ix, fast)
}

/// Everything below the named roots, ready to be built into another index.
fn kept(ix: &Index, keep: &[String]) -> Chunk {
    let n = ix.len();
    let mut st = vec![0u8; n]; // 0 unknown, 1 kept, 2 not
    let mut chain = vec![];
    let mut c = Chunk::default();
    for i in 0..n {
        let mut at = i;
        chain.clear();
        let v = loop {
            if st[at] != 0 {
                break st[at];
            }
            chain.push(at);
            if ix.parent[at] == NONE {
                break if keep.iter().any(|k| k == ix.raw_name(at as u32)) {
                    1
                } else {
                    2
                };
            }
            at = ix.parent[at] as usize;
        };
        chain.iter().for_each(|&k| st[k] = v);
        let id = i as u32;
        if v == 1 && ix.is_alive(id) {
            c.push(
                ix.raw_name(id),
                ix.parent[i],
                if ix.is_dir(id) { id } else { NONE },
                ix.meta(id),
            );
        }
    }
    c
}

/// What to do to one entry, named by its path below a root.
enum Op {
    Put(Meta, Vec<(String, Meta)>),
    Del,
    Move(String, Option<Meta>, Vec<(String, Meta)>),
}

struct Updater {
    e: Arc<Engine>,
    settings: Settings,
    o: Options,
    rx: Receiver<Msg>,
    tx: Sender<Msg>,
    watch: u64,
    roots: Vec<String>,
    rules: Rules,
    watchers: Vec<(Weak<Handle>, Arc<AtomicBool>)>,
    /// Changes are being missed somewhere, so the cursors must stay where they are.
    lost: bool,
    /// Where each root's change journal stood at a moment whose changes are all in the index.
    cursors: HashMap<String, journal::Cursor>,
    /// Cursors that become valid once everything that was under way then has arrived.
    sample: Option<(Instant, Vec<journal::Cursor>)>,
    dirty: bool,
    backlog: Vec<Msg>,
}

impl Updater {
    fn run(mut self) {
        self.configure();
        if let Some(p) = &self.o.db {
            let t = Instant::now();
            if let Some((ix, extra)) = Index::load(p, &self.key()) {
                self.e.status.lock().loaded_in = Some(t.elapsed());
                self.cursors = serde_json::from_str::<Vec<journal::Cursor>>(&extra)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|c| (c.root.clone(), c))
                    .collect();
                self.e.install(ix);
                let t = self.e.index.read().make_lookup();
                self.e.write().set_lookup(t);
            }
        }
        self.refresh(false);
        let mut last_save = Instant::now();
        let mut last_scan = Instant::now();
        let mut overflow = false;
        loop {
            let mut batch = std::mem::take(&mut self.backlog);
            let mut drained = false;
            if batch.is_empty() {
                match self.rx.recv_timeout(Duration::from_secs(30)) {
                    Ok(m) => batch.push(m),
                    Err(RecvTimeoutError::Timeout) => drained = true,
                    Err(_) => return,
                }
                // Gather what else arrives in the next moment.
                let until =
                    Instant::now() + Duration::from_millis(if batch.is_empty() { 0 } else { 150 });
                while let Some(left) = until.checked_duration_since(Instant::now()) {
                    if batch.iter().any(|m| !matches!(m, Msg::Change { .. }))
                        || batch.len() > 20_000
                    {
                        break;
                    }
                    match self.rx.recv_timeout(left) {
                        Ok(m) => batch.push(m),
                        Err(_) => {
                            drained = true;
                            break;
                        }
                    }
                }
            }
            let mut changes = vec![];
            let mut again = None;
            for m in batch {
                match m {
                    Msg::Change {
                        watch,
                        root,
                        action,
                        rel,
                    } if watch == self.watch => changes.push((root, action, rel)),
                    Msg::Overflow { watch } if watch == self.watch => overflow = true,
                    Msg::Lost { watch } if watch == self.watch => self.lost = true,
                    Msg::Change { .. } | Msg::Overflow { .. } | Msg::Lost { .. } => {}
                    Msg::Rescan => again = Some(true),
                    Msg::Configure(s) => {
                        self.settings = *s;
                        let full = self.settings.rules() != self.rules
                            || again == Some(true)
                            || !self.e.status.lock().ready;
                        self.configure();
                        again = Some(full);
                    }
                    Msg::Drives => {
                        if self.lost || self.settings.roots() != self.roots {
                            self.configure();
                            again = again.or(Some(false));
                        }
                    }
                    Msg::Quit(done) => {
                        self.unwatch();
                        if self.dirty {
                            self.save();
                        }
                        let _ = done.send(());
                        return;
                    }
                }
            }
            if overflow && last_scan.elapsed() > Duration::from_secs(30) {
                again = again.or(Some(false));
            }
            if let Some(full) = again {
                overflow = false;
                self.refresh(full);
                last_scan = Instant::now();
                last_save = Instant::now();
            } else if !changes.is_empty() {
                self.apply(changes);
            }
            if drained && !overflow && !self.lost {
                self.advance();
            }
            if self.dirty && last_save.elapsed() > Duration::from_secs(900) {
                self.save();
                last_save = Instant::now();
            }
        }
    }

    fn key(&self) -> String {
        // An index made with administrator rights can name things this person may not see.
        format!("{:?}{}", self.rules, shell::elevated())
    }

    fn configure(&mut self) {
        self.roots = self.settings.roots();
        self.rules = self.settings.rules();
        self.e.status.lock().drives = self.roots.join(" ");
        self.unwatch();
        self.watch += 1;
        self.lost = false;
        self.sample = None;
        self.e.stop_scan.store(false, SeqCst);
        if !self.o.watch {
            return;
        }
        for (k, r) in self.roots.iter().enumerate() {
            let Some(h) = walk::open_dir(r, 0) else {
                self.lost = true;
                continue;
            };
            let (h, stop) = (Arc::new(h), Arc::new(AtomicBool::new(false)));
            drives::release_on_eject(&h, &stop);
            self.watchers.push((Arc::downgrade(&h), stop.clone()));
            let (tx, watch) = (self.tx.clone(), self.watch);
            std::thread::spawn(move || {
                watcher(h, &tx, stop, watch, k);
                let _ = tx.send(Msg::Lost { watch });
            });
        }
    }

    fn unwatch(&mut self) {
        for (h, stop) in self.watchers.drain(..) {
            drives::release(&h, &stop);
        }
    }

    /// Moves the journal cursors forward, always a little behind what has been taken in.
    fn advance(&mut self) {
        if let Some((at, list)) = &self.sample {
            if at.elapsed() < Duration::from_secs(5) {
                return;
            }
            self.cursors
                .extend(list.iter().map(|c| (c.root.clone(), c.clone())));
        }
        self.sample = Some((
            Instant::now(),
            self.roots.iter().filter_map(|r| journal::now(r)).collect(),
        ));
    }

    /// Brings the index up to date: from the change journals where possible, otherwise by reading the drives.
    fn refresh(&mut self, full: bool) {
        self.e.status.lock().indexing = true;
        self.e.found.store(0, Relaxed);
        self.e.wake();
        let t = Instant::now();
        self.sample = None;
        let now: Vec<journal::Cursor> = self.roots.iter().filter_map(|r| journal::now(r)).collect();
        let usable = !full && self.e.index.read().has_lookup();
        let (mut keep, mut read) = (vec![], vec![]);
        for k in 0..self.roots.len() {
            let list = if usable && self.catch_up(k) {
                &mut keep
            } else {
                &mut read
            };
            list.push(self.roots[k].clone());
        }
        let gone = usable && {
            let ix = self.e.index.read();
            ix.roots()
                .iter()
                .any(|&r| !self.roots.iter().any(|k| k == ix.raw_name(r)))
        };
        let mut fast = None;
        if !read.is_empty() || gone || !usable {
            let (ix, f) = {
                let old = self.e.index.read();
                let old = (!keep.is_empty()).then_some((&*old, &keep[..]));
                merge(
                    old,
                    &read,
                    &self.rules,
                    shell::elevated(),
                    &self.e.found,
                    &self.e.stop_scan,
                )
            };
            fast = Some(f);
            if !self.e.stop_scan.load(SeqCst) {
                // Changes that happened meanwhile are waiting in the queue and get replayed.
                self.e.install(ix);
                let t = self.e.index.read().make_lookup();
                self.e.write().set_lookup(t);
            }
        }
        let stopped = self.e.stop_scan.load(SeqCst);
        {
            let mut s = self.e.status.lock();
            s.indexing = false;
            s.fast = fast.unwrap_or(s.fast);
            if !stopped {
                s.ready = true;
                if fast.is_some() {
                    s.last_scan = Some(t.elapsed());
                }
            }
        }
        if !stopped {
            self.cursors = now.into_iter().map(|c| (c.root.clone(), c)).collect();
            self.save();
        }
        self.e.wake();
    }

    /// Takes in what one root's change journal says; false when the root must be read instead.
    fn catch_up(&mut self, k: usize) -> bool {
        use rayon::prelude::*;
        let root = self.roots[k].clone();
        let Some(id) = self.e.index.read().find(NONE, &root) else {
            return false;
        };
        let Some(ch) = self.cursors.get(&root).and_then(journal::since) else {
            return false;
        };
        // Folders inside a new folder are read along with it.
        let (Some(fresh), Some(dirty)) = (
            journal::below(&root, &ch.fresh),
            journal::below(&root, &ch.dirty),
        ) else {
            return false;
        };
        let mut fresh: Vec<String> = fresh.into_iter().filter(|p| !p.is_empty()).collect();
        fresh.sort_by_key(|p| p.matches('\\').count());
        let mut tops: HashSet<String> = HashSet::new();
        let inside = |tops: &HashSet<String>, p: &str| {
            p.match_indices('\\').any(|(i, _)| tops.contains(&p[..i]))
        };
        for p in fresh {
            if !inside(&tops, &p) {
                tops.insert(p);
            }
        }
        let dirty: Vec<String> = dirty
            .into_iter()
            .filter(|p| !tops.contains(p) && !inside(&tops, p))
            .collect();
        let engine = self.e.clone();
        let ix = engine.index.read();
        let known: HashMap<u32, String> = dirty
            .into_iter()
            .filter_map(|p| Some((ix.find_path(id, &p)?, p)))
            .collect();
        let mut kids: HashMap<u32, HashMap<&str, u32>> =
            known.keys().map(|&d| (d, HashMap::new())).collect();
        for i in 0..ix.len() as u32 {
            if ix.is_alive(i)
                && let Some(m) = kids.get_mut(&ix.parent[i as usize])
            {
                m.insert(ix.raw_name(i), i);
            }
        }
        let rules = &self.rules;
        let found: Vec<Vec<(String, Op)>> = known
            .par_iter()
            .map_init(Vec::new, |buf, (d, rel)| {
                let at = |name: &str| {
                    if rel.is_empty() {
                        name.to_string()
                    } else {
                        format!("{rel}\\{name}")
                    }
                };
                let dir = if rel.is_empty() {
                    root.clone()
                } else {
                    format!("{root}\\{rel}")
                };
                let had = &kids[d];
                let (mut ops, mut seen, mut now) = (vec![], HashSet::new(), vec![]);
                let all = walk::list(&dir, buf, |name, m, descend| {
                    now.push((String::from_utf16_lossy(name), m, descend))
                });
                for (name, m, descend) in now {
                    let full = format!("{dir}\\{name}");
                    if !rules.allows(&full, m.attr) {
                        continue;
                    }
                    let old = had
                        .get(&name[..])
                        .copied()
                        .filter(|&i| ix.is_dir(i) == (m.attr & ATTR_DIR != 0));
                    if !tops.contains(&at(&name)) && old.is_none_or(|i| ix.meta(i) != m) {
                        let sub = if descend && old.is_none() {
                            walk::subtree(&full, rules)
                        } else {
                            vec![]
                        };
                        ops.push((at(&name), Op::Put(m, sub)));
                    }
                    seen.insert(name);
                }
                // A folder that couldn't be read completely keeps what it had.
                if all {
                    ops.extend(
                        had.keys()
                            .filter(|n| !seen.contains(**n))
                            .map(|n| (at(n), Op::Del)),
                    );
                }
                ops
            })
            .collect();
        drop(kids);
        drop(ix);
        let mut ops: Vec<(usize, String, Op)> = found
            .into_iter()
            .flatten()
            .map(|(p, o)| (k, p, o))
            .collect();
        for p in tops {
            let full = format!("{root}\\{p}");
            ops.push((k, p.clone(), Op::Del));
            if let Some(m) = walk::stat(&full).filter(|m| rules.allows(&full, m.attr)) {
                let link = m.attr & FILE_ATTRIBUTE_REPARSE_POINT != 0;
                let sub = if m.attr & ATTR_DIR != 0 && !link {
                    walk::subtree(&full, rules)
                } else {
                    vec![]
                };
                ops.push((k, p, Op::Put(m, sub)));
            }
        }
        // Removals first, then folders before what is in them.
        ops.sort_by_key(|(_, p, o)| (!matches!(o, Op::Del), p.matches('\\').count()));
        self.commit(ops);
        true
    }

    fn save(&mut self) {
        self.dirty = false;
        if let Some(p) = self.o.db.as_ref().filter(|_| self.o.save) {
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let list: Vec<_> = self
                .roots
                .iter()
                .filter_map(|r| self.cursors.get(r))
                .collect();
            let extra = serde_json::to_string(&list).unwrap_or_default();
            let _ = self.e.index.read().save(p, &self.key(), &extra);
        }
    }

    fn apply(&mut self, changes: Vec<(usize, u32, String)>) {
        // The disk is asked first, without holding the index.
        let mut seen = HashSet::new();
        let mut ops: Vec<(usize, String, Op)> = vec![];
        let mut old: Option<(usize, String)> = None;
        let db_dir = self
            .o
            .db
            .as_ref()
            .and_then(|p| p.parent())
            .map(|p| p.to_string_lossy().to_lowercase());
        for (root, action, rel) in changes {
            let full = format!("{}\\{rel}", self.roots[root]);
            if db_dir
                .as_ref()
                .is_some_and(|d| full.to_lowercase().starts_with(d.as_str()))
            {
                continue; // our own saved index
            }
            let look = |rules: &Rules| -> Option<(Meta, Vec<(String, Meta)>)> {
                let m = walk::stat(&full)
                    .filter(|m| allowed(rules, &self.roots[root], &rel, m.attr))?;
                let link = m.attr & FILE_ATTRIBUTE_REPARSE_POINT != 0;
                let sub = if m.attr & ATTR_DIR != 0 && !link && action != FILE_ACTION_MODIFIED {
                    walk::subtree(&full, rules)
                } else {
                    vec![]
                };
                Some((m, sub))
            };
            match action {
                FILE_ACTION_REMOVED => ops.push((root, rel, Op::Del)),
                FILE_ACTION_RENAMED_OLD_NAME => old = Some((root, rel)),
                FILE_ACTION_RENAMED_NEW_NAME => {
                    let l = look(&self.rules);
                    let from = old.take().filter(|o| o.0 == root);
                    let (m, sub) = l.map_or((None, vec![]), |(m, s)| (Some(m), s));
                    match (from, m) {
                        (Some(o), m) => ops.push((root, rel, Op::Move(o.1, m, sub))),
                        (None, Some(m)) => ops.push((root, rel, Op::Put(m, sub))),
                        _ => {}
                    }
                }
                _ => {
                    if action == FILE_ACTION_MODIFIED && !seen.insert((root, rel.clone())) {
                        continue;
                    }
                    if let Some((m, sub)) = look(&self.rules) {
                        ops.push((root, rel, Op::Put(m, sub)));
                    }
                }
            }
        }
        if ops.is_empty() {
            return;
        }
        self.commit(ops);
        // Leave room for searches when a lot is going on.
        std::thread::sleep(Duration::from_millis(100));
    }

    fn commit(&mut self, ops: Vec<(usize, String, Op)>) {
        if ops.is_empty() {
            return;
        }
        let roots = &self.roots;
        let mut guard = self.e.write();
        let ix = &mut *guard;
        fn put(ix: &mut Index, root: u32, rel: &str, m: Meta) {
            let (dir, name) = rel.rsplit_once('\\').unwrap_or(("", rel));
            let Some(p) = ix.find_path(root, dir) else {
                return;
            };
            if let Some(i) = ix.find(p, name) {
                if ix.is_dir(i) == (m.attr & ATTR_DIR != 0) {
                    ix.set_meta(i, m);
                    return;
                }
                ix.remove(i);
            }
            ix.add(p, name, m);
        }
        for (r, rel, op) in ops {
            let Some(root) = ix.find(NONE, &roots[r]) else {
                continue;
            };
            let strip = roots[r].len() + 1;
            match op {
                Op::Del => {
                    if let Some(i) = ix.find_path(root, &rel) {
                        ix.remove(i);
                    }
                }
                Op::Put(m, sub) => {
                    put(ix, root, &rel, m);
                    for (p, m) in sub {
                        put(ix, root, &p[strip..], m);
                    }
                }
                Op::Move(from, m, sub) => {
                    let src = ix.find_path(root, &from);
                    let dst = ix.find_path(root, &rel).filter(|d| Some(*d) != src);
                    if let Some(d) = dst {
                        ix.remove(d);
                    }
                    match (src, m) {
                        (Some(i), Some(m)) => {
                            let name = rel.rsplit('\\').next().unwrap_or(&rel);
                            if let Some(n) = ix.rename(i, name) {
                                ix.set_meta(n, m);
                            }
                        }
                        // Renamed again or deleted since, or now excluded.
                        (Some(i), None) => ix.remove(i),
                        (None, Some(m)) => {
                            put(ix, root, &rel, m);
                            for (p, m) in sub {
                                put(ix, root, &p[strip..], m);
                            }
                        }
                        (None, None) => {}
                    }
                }
            }
        }
        ix.sweep();
        let grown = ix.len() - ix.sorted > 100_000 || ix.len() - ix.alive > 200_000 + ix.alive / 4;
        drop(guard);
        self.dirty = true;
        if grown {
            let c = self.e.index.read().compacted();
            self.e.install(c);
            let t = self.e.index.read().make_lookup();
            self.e.write().set_lookup(t);
        } else {
            // Size and date changes matter to the list too.
            self.e.refresh();
        }
    }
}

/// Excluded or hidden parents also exclude what is inside them.
fn allowed(rules: &Rules, root: &str, rel: &str, attr: u32) -> bool {
    rules.allows(&format!("{root}\\{rel}"), attr)
}

fn watcher(h: Arc<Handle>, tx: &Sender<Msg>, stop: Arc<AtomicBool>, watch: u64, root: usize) {
    let mut buf = vec![0u32; 64 * 1024];
    let filter = FILE_NOTIFY_CHANGE_FILE_NAME
        | FILE_NOTIFY_CHANGE_DIR_NAME
        | FILE_NOTIFY_CHANGE_SIZE
        | FILE_NOTIFY_CHANGE_LAST_WRITE
        | FILE_NOTIFY_CHANGE_ATTRIBUTES;
    while !stop.load(Relaxed) {
        let mut got = 0u32;
        let ok = unsafe {
            ReadDirectoryChangesW(
                h.0,
                buf.as_mut_ptr().cast(),
                (buf.len() * 4) as u32,
                1,
                filter,
                &mut got,
                std::ptr::null_mut(),
                None,
            )
        };
        if stop.load(Relaxed) || ok == 0 {
            return;
        }
        if got == 0 {
            if tx.send(Msg::Overflow { watch }).is_err() {
                return;
            }
            continue;
        }
        let base = buf.as_ptr().cast::<u8>();
        let mut off = 0usize;
        loop {
            // The system fills whole, 4-aligned records inside the buffer.
            let (next, action, rel) = unsafe {
                let n = base.add(off).cast::<FILE_NOTIFY_INFORMATION>();
                let len = (*n).FileNameLength as usize / 2;
                let s = std::slice::from_raw_parts(
                    std::ptr::addr_of!((*n).FileName).cast::<u16>(),
                    len,
                );
                (
                    (*n).NextEntryOffset as usize,
                    (*n).Action,
                    String::from_utf16_lossy(s),
                )
            };
            if tx
                .send(Msg::Change {
                    watch,
                    root,
                    action,
                    rel,
                })
                .is_err()
            {
                return;
            }
            if next == 0 {
                break;
            }
            off += next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::SortKey;

    /// The whole loop on a real folder: scan, then live create, rename, move in and delete.
    #[test]
    fn follows_a_folder() {
        let dir = std::env::temp_dir().join(format!("swiftfind-live-{}", std::process::id()));
        let out = dir.with_extension("outside");
        std::fs::create_dir_all(dir.join("one/two")).unwrap();
        std::fs::create_dir_all(out.join("deep")).unwrap();
        std::fs::write(out.join("deep/moved.txt"), "x").unwrap();
        std::fs::write(dir.join("one/two/Ünï.txt"), "hello").unwrap();
        let s = Settings {
            all_drives: false,
            folders: vec![dir.to_string_lossy().into_owned()],
            ..Default::default()
        };
        let e = Engine::start(
            s,
            Options {
                db: None,
                save: false,
                watch: true,
            },
        );
        let hits = |t: &str, want: usize| {
            let until = Instant::now() + Duration::from_secs(8);
            loop {
                let mut q = parse(t, Opts::default());
                let o = Order {
                    key: SortKey::Name,
                    desc: false,
                    folders_first: false,
                };
                let ix = e.index.read();
                let ids = run(
                    &ix,
                    &mut q,
                    o,
                    &mut Cache::default(),
                    &AtomicBool::new(false),
                )
                .unwrap();
                if ids.len() == want && !e.status.lock().indexing && ix.has_lookup() {
                    return ids.iter().map(|&i| ix.path(i)).collect::<Vec<_>>();
                }
                assert!(
                    Instant::now() < until,
                    "{t}: {} hits, wanted {want}",
                    ids.len()
                );
                drop(ix);
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        hits("uni.txt", 1);
        std::fs::write(dir.join("one/new file.log"), "abc").unwrap();
        hits("\"new file.log\" size:3", 1);
        std::fs::rename(dir.join("one"), dir.join("uno")).unwrap();
        assert!(hits("uni.txt", 1)[0].len() > 1);
        assert!(hits("path:uno\\two\\uni", 1)[0].ends_with("uno\\two\\Ünï.txt"));
        std::fs::rename(out.join("deep"), dir.join("deep")).unwrap();
        hits("moved.txt", 1);
        std::fs::remove_dir_all(dir.join("uno")).unwrap();
        hits("uni.txt|\"new file.log\"", 0);
        std::fs::remove_dir_all(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&out);
        e.quit();
    }

    /// Changes made while the program is closed are found at the next start without reading everything again.
    #[test]
    fn catches_up_after_a_restart() {
        let plain = |d: &std::path::Path| {
            let full = std::fs::canonicalize(d).unwrap();
            full.to_string_lossy()
                .trim_start_matches(r"\\?\")
                .to_string()
        };
        catches_up("plain", plain);
    }

    /// The journal only knows full names, whatever the folder was called when it was chosen.
    #[test]
    fn catches_up_by_a_short_name() {
        use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
        catches_up("short", |d| {
            let w = walk::wide(&d.to_string_lossy());
            let mut b = [0u16; 1024];
            // Drives without short names give the usual one.
            let n = unsafe { GetShortPathNameW(w.as_ptr(), b.as_mut_ptr(), b.len() as u32) };
            String::from_utf16_lossy(&b[..n as usize])
        });
    }

    #[test]
    fn catches_up_through_a_link() {
        let link = std::cell::RefCell::new(std::path::PathBuf::new());
        catches_up("link", |d| {
            let l = d.with_extension("link");
            let made = std::process::Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .args([&l, d])
                .output()
                .unwrap();
            assert!(made.status.success());
            link.replace(l.clone());
            l.to_string_lossy().into_owned()
        });
        std::fs::remove_dir(link.into_inner()).unwrap();
    }

    fn catches_up(kind: &str, named: impl Fn(&std::path::Path) -> String) {
        let dir = std::env::var_os("SWIFTFIND_TEST_DIR")
            .map_or_else(std::env::temp_dir, Into::into)
            .join(format!("swiftfind-restart-{kind}-{}", std::process::id()));
        let db = dir.with_extension("db");
        for d in ["keep", "gone/deep", "old name/in", "swap a", "swap b"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        for f in [
            "keep/stays.txt",
            "keep/goes.txt",
            "gone/deep/lost.txt",
            "old name/in/moved.txt",
            "swap a/first.txt",
            "swap b/second.txt",
        ] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let root = named(&dir);
        let open = || {
            let s = Settings {
                all_drives: false,
                folders: vec![root.clone()],
                ..Default::default()
            };
            let e = Engine::start(
                s,
                Options {
                    db: Some(db.clone()),
                    save: true,
                    watch: true,
                },
            );
            let until = Instant::now() + Duration::from_secs(10);
            while !e.status.lock().ready {
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(20));
            }
            e
        };
        let e = open();
        assert!(e.status.lock().last_scan.is_some());
        e.quit();
        std::fs::remove_file(dir.join("keep/goes.txt")).unwrap();
        std::fs::write(dir.join("keep/added.txt"), "12345").unwrap();
        std::fs::write(dir.join("keep/stays.txt"), "longer").unwrap();
        std::fs::remove_dir_all(dir.join("gone")).unwrap();
        std::fs::rename(dir.join("old name"), dir.join("keep/new name")).unwrap();
        std::fs::create_dir_all(dir.join("fresh/a/b")).unwrap();
        std::fs::write(dir.join("fresh/a/b/far.txt"), "").unwrap();
        std::fs::rename(dir.join("swap a"), dir.join("t")).unwrap();
        std::fs::rename(dir.join("swap b"), dir.join("swap a")).unwrap();
        std::fs::rename(dir.join("t"), dir.join("swap b")).unwrap();
        let e = open();
        if journal::now(&root).is_some() {
            assert!(e.status.lock().last_scan.is_none(), "read everything again");
        }
        let list = |ix: &Index| {
            let mut v: Vec<_> = (0..ix.len() as u32)
                .filter(|&i| ix.is_alive(i))
                .map(|i| (ix.path(i), ix.meta(i).size))
                .collect();
            v.sort();
            v
        };
        let want = scan(
            std::slice::from_ref(&root),
            &Rules::default(),
            false,
            &AtomicUsize::new(0),
            &AtomicBool::new(false),
        )
        .0;
        assert_eq!(list(&e.index.read()), list(&want));
        e.quit();
        std::fs::remove_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(&db);
    }

    #[test]
    fn keeps_some_roots_and_reads_others() {
        let dir = std::env::temp_dir().join(format!("swiftfind-merge-{}", std::process::id()));
        let root = |n: &str| dir.join(n).to_string_lossy().into_owned();
        for n in ["a", "b", "c"] {
            std::fs::create_dir_all(dir.join(n).join("sub")).unwrap();
            std::fs::write(dir.join(n).join("sub/x.txt"), "").unwrap();
        }
        let (found, stop) = (AtomicUsize::new(0), AtomicBool::new(false));
        let old = scan(
            &[root("a"), root("b")],
            &Rules::default(),
            false,
            &found,
            &stop,
        )
        .0;
        let keep = [root("a")];
        let ix = merge(
            Some((&old, &keep)),
            &[root("c")],
            &Rules::default(),
            false,
            &found,
            &stop,
        )
        .0;
        let want = scan(
            &[root("a"), root("c")],
            &Rules::default(),
            false,
            &found,
            &stop,
        )
        .0;
        let list = |ix: &Index| {
            let mut v: Vec<_> = (0..ix.len() as u32).map(|i| ix.path(i)).collect();
            v.sort();
            v
        };
        assert_eq!(list(&ix), list(&want));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

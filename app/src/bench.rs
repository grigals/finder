//! `--bench [--root <folder>]...`: how long indexing and searching take, on real folders and on a million made-up files.
use crate::index::{ATTR_DIR, Chunk, Index, Meta, NONE};
use crate::query::{Opts, parse};
use crate::search::{Cache, Order, SortKey, run};
use crate::walk::{Rules, walk};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize};
use std::time::Instant;

fn made_up(n: usize) -> Index {
    const A: [&str; 24] = [
        "report", "invoice", "photo", "holiday", "IMG", "main", "index", "setup", "driver",
        "Läufer", "update", "config", "music", "track", "backup", "final", "draft", "notes",
        "window", "system", "cache", "module", "test", "数据",
    ];
    const E: [&str; 12] = [
        "txt", "jpg", "dll", "png", "rs", "js", "pdf", "mp3", "zip", "docx", "json", "exe",
    ];
    let mut x = 88172645463325252u64;
    let mut rnd = move |m: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % m as u64) as usize
    };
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
    let mut dirs = 1u32;
    for _ in 1..n {
        let parent = rnd(dirs as usize) as u32;
        let (a, b, k) = (A[rnd(24)], A[rnd(24)], rnd(100_000));
        let m = Meta {
            size: rnd(1 << 24) as u64,
            mtime: 1_500_000_000 + rnd(200_000_000) as u32,
            ctime: 1_500_000_000,
            attr: 0x20,
        };
        if rnd(8) == 0 {
            c.push(
                &format!("{a} {b}{k}"),
                parent,
                dirs,
                Meta {
                    attr: ATTR_DIR,
                    ..m
                },
            );
            dirs += 1;
        } else {
            c.push(&format!("{a}_{b}{k}.{}", E[rnd(12)]), parent, NONE, m);
        }
    }
    Index::build(vec![c])
}

fn queries(ix: &Index) {
    let name = Order {
        key: SortKey::Name,
        desc: false,
        folders_first: true,
    };
    let mut cache = Cache::default();
    let list = [
        "",
        "e",
        "re",
        "report",
        "invoice final",
        "holiday jpg !draft",
        "*.dll",
        "ext:png;jpg size:>1mb",
        "dm:2019",
        "regex:^img.*9\\.png$",
        "path:system report",
        "case:IMG",
        "music|track",
        "dupe:",
        "zzzzqq",
    ];
    for q in list {
        let mut best = f64::MAX;
        let mut sum = 0.0;
        let mut hits = 0;
        for _ in 0..15 {
            let t = Instant::now();
            let mut p = parse(q, Opts::default());
            hits =
                run(ix, &mut p, name, &mut cache, &AtomicBool::new(false)).map_or(0, |v| v.len());
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            best = best.min(ms);
            sum += ms;
        }
        println!(
            "  search {q:28} {hits:>9} hits   best {best:7.2} ms   mean {:7.2} ms",
            sum / 15.0
        );
    }
    for (n, key) in [
        ("path", SortKey::Path),
        ("size", SortKey::Size),
        ("modified", SortKey::Modified),
        ("extension", SortKey::Ext),
    ] {
        let mut best = f64::MAX;
        for _ in 0..8 {
            let t = Instant::now();
            run(
                ix,
                &mut parse("", Opts::default()),
                Order {
                    key,
                    desc: true,
                    folders_first: false,
                },
                &mut cache,
                &AtomicBool::new(false),
            );
            best = best.min(t.elapsed().as_secs_f64() * 1000.0);
        }
        println!("  sort everything by {n:10} best {best:7.2} ms");
    }
    let mut best = f64::MAX;
    for _ in 0..5 {
        let t = Instant::now();
        crate::space::Sizes::of(ix).view(ix, &[]);
        best = best.min(t.elapsed().as_secs_f64() * 1000.0);
    }
    println!("  add up every folder          best {best:7.2} ms");
}

pub fn all(args: &crate::Args) {
    for r in &args.roots {
        for pass in 1..=2 {
            let t = Instant::now();
            let stop = AtomicBool::new(false);
            let c = walk(
                std::slice::from_ref(r),
                &Rules::default(),
                &AtomicU32::new(0),
                &AtomicUsize::new(0),
                &stop,
            );
            let scan = t.elapsed();
            let t = Instant::now();
            let ix = Index::build(c);
            println!(
                "{r} pass {pass}: {} entries, read {:.0} ms, built {:.0} ms",
                ix.alive,
                scan.as_secs_f64() * 1e3,
                t.elapsed().as_secs_f64() * 1e3
            );
            if pass == 2 {
                queries(&ix);
            }
        }
    }
    let t = Instant::now();
    let ix = made_up(1_000_000);
    println!(
        "made-up: {} entries built in {:.0} ms, {:.0} MB",
        ix.alive,
        t.elapsed().as_secs_f64() * 1e3,
        ix.memory() as f64 / 1048576.0
    );
    queries(&ix);
    let p = std::env::temp_dir().join(format!("swiftfind-bench-{}.db", std::process::id()));
    let t = Instant::now();
    let saved = ix.save(&p, "b", "").is_ok();
    let save = t.elapsed();
    let t = Instant::now();
    let ok = Index::load(&p, "b").is_some();
    println!(
        "saved ({saved}) in {:.0} ms, loaded ({ok}) in {:.0} ms",
        save.as_secs_f64() * 1e3,
        t.elapsed().as_secs_f64() * 1e3
    );
    let _ = std::fs::remove_file(p);
    let t = Instant::now();
    let l = ix.make_lookup();
    println!(
        "live-change lookup for {} entries in {:.0} ms",
        l.len(),
        t.elapsed().as_secs_f64() * 1e3
    );
}

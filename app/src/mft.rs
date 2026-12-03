//! Reads an NTFS drive's file table directly. Needs administrator rights; callers fall back to walking.
use crate::index::{ATTR_DIR, Chunk, Meta, NONE, filetime_to_unix};
use crate::walk::{Handle, Rules, wide};
use rayon::prelude::*;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::*};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::*;

fn open_volume(root: &str) -> Option<Handle> {
    let w = wide(&format!("\\\\.\\{}", root.trim_end_matches('\\')));
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    (h != INVALID_HANDLE_VALUE).then_some(Handle(h))
}

fn read_at(h: &Handle, off: u64, buf: &mut [u8]) -> bool {
    unsafe {
        let mut got = 0;
        SetFilePointerEx(h.0, off as i64, std::ptr::null_mut(), FILE_BEGIN) != 0
            && ReadFile(
                h.0,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut got,
                std::ptr::null_mut(),
            ) != 0
            && got as usize == buf.len()
    }
}

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], o: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(o..o + 8)?.try_into().ok()?))
}

/// Undoes the per-sector check marks NTFS writes into each record.
fn fixup(rec: &mut [u8], sector: usize) -> Option<()> {
    if rec.get(..4)? != b"FILE" {
        return None;
    }
    let off = u16_at(rec, 4)? as usize;
    let n = u16_at(rec, 6)? as usize;
    let seq = u16_at(rec, off)?;
    for i in 1..n {
        let end = i * sector;
        if end > rec.len() {
            break;
        }
        if u16_at(rec, end - 2)? != seq {
            return None;
        }
        let fix = [*rec.get(off + i * 2)?, *rec.get(off + i * 2 + 1)?];
        rec[end - 2..end].copy_from_slice(&fix);
    }
    Some(())
}

fn runs(mut b: &[u8]) -> Option<Vec<(u64, u64)>> {
    let mut out = vec![];
    let mut lcn = 0i64;
    while *b.first()? != 0 {
        let (l, o) = ((b[0] & 15) as usize, (b[0] >> 4) as usize);
        if l > 8 || o > 8 || b.len() < 1 + l + o {
            return None;
        }
        let mut v = [0u8; 8];
        v[..l].copy_from_slice(&b[1..1 + l]);
        let len = u64::from_le_bytes(v);
        if o > 0 {
            let neg = b[l + o] & 0x80 != 0;
            let mut v = [if neg { 0xFF } else { 0 }; 8];
            v[..o].copy_from_slice(&b[1 + l..1 + l + o]);
            lcn = lcn.checked_add(i64::from_le_bytes(v))?;
            out.push((u64::try_from(lcn).ok()?, len));
        } else {
            return None; // the file table is never sparse
        }
        b = &b[1 + l + o..];
    }
    Some(out)
}

fn attributes(rec: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    let mut o = u16_at(rec, 0x14).unwrap_or(0) as usize;
    std::iter::from_fn(move || {
        let t = u32_at(rec, o)?;
        if t == 0xFFFF_FFFF {
            return None;
        }
        let l = u32_at(rec, o + 4)? as usize;
        if l < 24 {
            return None;
        }
        let a = rec.get(o..o + l)?;
        o += l;
        Some((t, a))
    })
}

#[derive(Default, Clone, Copy)]
struct Part {
    rec: u32,
    base: bool,
    dir: bool,
    size: Option<u64>,
    std: Option<(u32, u32, u32)>,
}

#[derive(Default)]
struct Parsed {
    parts: Vec<Part>,
    names: Vec<(u32, u32, u32, u32)>, // record, parent, offset, length (in utf-16)
    text: Vec<u16>,
}

fn parse_record(rec: &[u8], number: u32, out: &mut Parsed) -> Option<()> {
    let flags = u16_at(rec, 0x16)?;
    if flags & 1 == 0 {
        return None;
    }
    let base = u64_at(rec, 0x20)? & 0xFFFF_FFFF_FFFF;
    let base = u32::try_from(base).ok()?;
    let mut p = Part {
        rec: if base == 0 { number } else { base },
        base: base == 0,
        dir: base == 0 && flags & 2 != 0,
        ..Default::default()
    };
    for (t, a) in attributes(rec) {
        let resident = a[8] == 0;
        let name_len = a[9];
        let value = || {
            let len = u32_at(a, 0x10)? as usize;
            let off = u16_at(a, 0x14)? as usize;
            a.get(off..off + len)
        };
        match t {
            0x10 if resident => {
                if let Some(v) = value() {
                    let ct = filetime_to_unix(u64_at(v, 0)? as i64);
                    let mt = filetime_to_unix(u64_at(v, 8)? as i64);
                    p.std = Some((mt, ct, u32_at(v, 0x20)?));
                }
            }
            0x30 if resident => {
                if let Some(v) = value() {
                    let n = *v.get(0x40)? as usize;
                    if *v.get(0x41)? != 2 {
                        let parent = (u64_at(v, 0)? & 0xFFFF_FFFF_FFFF) as u32;
                        if let Some(nb) = v.get(0x42..0x42 + n * 2) {
                            let off = out.text.len() as u32;
                            out.text.extend(
                                nb.as_chunks::<2>()
                                    .0
                                    .iter()
                                    .map(|c| u16::from_le_bytes([c[0], c[1]])),
                            );
                            out.names.push((p.rec, parent, off, n as u32));
                        }
                    }
                }
            }
            0x80 if name_len == 0 => {
                if resident {
                    p.size = Some(u32_at(a, 0x10)? as u64);
                } else if u64_at(a, 0x10)? == 0 {
                    p.size = Some(u64_at(a, 0x30)?);
                }
            }
            _ => {}
        }
    }
    out.parts.push(p);
    Some(())
}

const READ: u64 = 4 << 20;

pub fn scan(root: &str, tokens: &AtomicU32, found: &AtomicUsize) -> Option<Vec<Chunk>> {
    let h = open_volume(root)?;
    let mut vd: NTFS_VOLUME_DATA_BUFFER = unsafe { std::mem::zeroed() };
    let mut got = 0;
    let ok = unsafe {
        DeviceIoControl(
            h.0,
            FSCTL_GET_NTFS_VOLUME_DATA,
            std::ptr::null(),
            0,
            (&raw mut vd).cast(),
            size_of_val(&vd) as u32,
            &mut got,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    let cluster = vd.BytesPerCluster as u64;
    let rec = vd.BytesPerFileRecordSegment as usize;
    let sector = vd.BytesPerSector as usize;
    if cluster == 0
        || cluster > READ
        || rec < 512
        || sector < 512
        || !READ.is_multiple_of(rec as u64)
    {
        return None;
    }
    let mut first = vec![0u8; rec.max(cluster as usize)];
    if !read_at(&h, vd.MftStartLcn as u64 * cluster, &mut first) {
        return None;
    }
    let r0 = &mut first[..rec];
    fixup(r0, sector.min(512))?;
    let data = attributes(r0)
        .find(|(t, a)| *t == 0x80 && a[8] == 1 && a[9] == 0)?
        .1;
    let list = runs(data.get(u16_at(data, 0x20)? as usize..)?)?;
    let valid = vd.MftValidDataLength as u64;
    // Everything below comes from the disk, so nothing is added up without checking.
    let mut mapped = 0u64;
    for (lcn, len) in &list {
        let bytes = len.checked_mul(cluster)?;
        lcn.checked_mul(cluster)?.checked_add(bytes)?;
        mapped = mapped.checked_add(bytes)?;
    }
    if mapped < valid || valid / rec as u64 >= u32::MAX as u64 / 2 {
        return None; // the table's own map is split over several records: walk instead
    }
    // (disk offset, table offset, length)
    let mut segs = vec![];
    let mut done = 0u64;
    for (lcn, len) in list {
        let (mut o, mut left) = (lcn * cluster, len * cluster);
        while left > 0 && done < valid {
            let l = left
                .min(READ)
                .min((valid - done).next_multiple_of(cluster.max(rec as u64)));
            segs.push((o, done, l));
            o += l;
            done += l;
            left -= l;
        }
    }
    if segs
        .iter()
        .any(|s| s.1 % rec as u64 != 0 || s.2 % rec as u64 != 0)
    {
        return None;
    }
    let parsed: Option<Vec<Parsed>> = segs
        .par_iter()
        .map_init(
            || (open_volume(root), vec![]),
            |(h, buf), &(o, at, l)| {
                buf.resize(l as usize, 0u8);
                if !read_at(h.as_ref()?, o, buf) {
                    return None;
                }
                let mut out = Parsed::default();
                for (i, r) in buf.chunks_exact_mut(rec).enumerate() {
                    let n = (at / rec as u64) as u32 + i as u32;
                    // Records below 16 are NTFS's own, except 5: the root folder.
                    if (n >= 16 || n == 5) && fixup(r, 512).is_some() {
                        parse_record(r, n, &mut out);
                    }
                }
                found.fetch_add(out.names.len(), Relaxed);
                Some(out)
            },
        )
        .collect();
    Some(assemble(
        root,
        parsed?,
        (valid / rec as u64) as u32 + 1,
        tokens,
    ))
}

fn assemble(root: &str, parsed: Vec<Parsed>, records: u32, tokens: &AtomicU32) -> Vec<Chunk> {
    // Record numbers beyond the table are damage; they must not decide how much memory is used.
    let max = records.max(5) + 1;
    let base = tokens.fetch_add(max, Relaxed);
    let mut meta = vec![Meta::default(); max as usize];
    let mut used = vec![false; max as usize];
    for p in parsed.iter().flat_map(|p| &p.parts).filter(|p| p.rec < max) {
        let m = &mut meta[p.rec as usize];
        used[p.rec as usize] |= p.base;
        if let Some((mt, ct, at)) = p.std {
            m.mtime = mt;
            m.ctime = ct;
            m.attr |= at & 0x00FF_FFFF & !ATTR_DIR;
        }
        if p.dir {
            m.attr |= ATTR_DIR;
        }
        if let Some(s) = p.size {
            m.size = s;
        }
    }
    let mut chunks: Vec<Chunk> = parsed
        .into_par_iter()
        .map(|p| {
            let mut c = Chunk::default();
            for (r, parent, off, len) in &p.names {
                if *r == 5 || !used.get(*r as usize).is_some_and(|u| *u) {
                    continue;
                }
                let mut m = meta[*r as usize];
                let mut t = NONE;
                if m.attr & ATTR_DIR != 0 {
                    m.size = 0;
                    t = base + r;
                }
                let parent = if *parent < max {
                    base + parent
                } else {
                    NONE - 1
                };
                c.push_utf16(&p.text[*off as usize..(*off + *len) as usize], parent, t, m);
            }
            c
        })
        .collect();
    let mut c = Chunk::default();
    let mut m = meta[5];
    m.attr = ATTR_DIR;
    m.size = 0;
    c.push(root.trim_end_matches('\\'), NONE, base + 5, m);
    chunks.push(c);
    chunks
}

/// Drops entries the rules exclude, after a raw scan (which cannot skip while reading).
pub fn apply_rules(ix: &mut crate::index::Index, rules: &Rules) {
    if rules.excluded.is_empty() && !rules.skip_hidden && !rules.skip_system {
        return;
    }
    let drop: Vec<u32> = (0..ix.len() as u32)
        .into_par_iter()
        .filter(|&i| {
            ix.is_alive(i) && ix.parent[i as usize] != NONE && {
                let p = if rules.excluded.is_empty() {
                    String::new()
                } else {
                    ix.path(i)
                };
                !rules.allows(&p, ix.attr[i as usize])
            }
        })
        .collect();
    for i in drop {
        ix.remove(i);
    }
    ix.sweep();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attr(t: u32, val: &[u8]) -> Vec<u8> {
        let len = (24 + val.len()).next_multiple_of(8);
        let mut a = vec![0u8; len];
        a[..4].copy_from_slice(&t.to_le_bytes());
        a[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        a[0x10..0x14].copy_from_slice(&(val.len() as u32).to_le_bytes());
        a[0x14] = 24;
        a[24..24 + val.len()].copy_from_slice(val);
        a
    }
    fn file_name(parent: u64, ns: u8, name: &str) -> Vec<u8> {
        let w: Vec<u16> = name.encode_utf16().collect();
        let mut v = vec![0u8; 0x42];
        v[..8].copy_from_slice(&(parent | 7 << 48).to_le_bytes());
        v[0x40] = w.len() as u8;
        v[0x41] = ns;
        w.iter().for_each(|c| v.extend(c.to_le_bytes()));
        attr(0x30, &v)
    }
    fn std_info(attrs: u32) -> Vec<u8> {
        let mut v = vec![0u8; 0x48];
        let ft = (1_700_000_000u64 + 11_644_473_600) * 10_000_000;
        v[..8].copy_from_slice(&ft.to_le_bytes());
        v[8..16].copy_from_slice(&(ft + 600_000_000).to_le_bytes());
        v[0x20..0x24].copy_from_slice(&attrs.to_le_bytes());
        attr(0x10, &v)
    }
    fn record(flags: u16, base: u64, attrs: &[Vec<u8>]) -> Vec<u8> {
        let mut r = vec![0u8; 1024];
        r[..4].copy_from_slice(b"FILE");
        r[4] = 0x30;
        r[6] = 3;
        r[0x14] = 0x38;
        r[0x16..0x18].copy_from_slice(&flags.to_le_bytes());
        r[0x20..0x28].copy_from_slice(&base.to_le_bytes());
        let mut o = 0x38;
        for a in attrs {
            r[o..o + a.len()].copy_from_slice(a);
            o += a.len();
        }
        r[o..o + 4].copy_from_slice(&[255; 4]);
        // sector marks
        let (a, b) = ([r[510], r[511]], [r[1022], r[1023]]);
        r[0x30..0x36].copy_from_slice(&[9, 0, a[0], a[1], b[0], b[1]]);
        r[510..512].copy_from_slice(&[9, 0]);
        r[1022..1024].copy_from_slice(&[9, 0]);
        r
    }

    #[test]
    fn reads_records() {
        let mut big = vec![0u8; 0x48];
        big[..4].copy_from_slice(&0x80u32.to_le_bytes());
        big[4] = 0x48;
        big[8] = 1;
        big[0x30..0x38].copy_from_slice(&5_000_000_000u64.to_le_bytes());
        let recs = vec![
            (5, record(3, 0, &[std_info(6), file_name(5, 3, ".")])),
            (
                30,
                record(
                    3,
                    0,
                    &[
                        std_info(0),
                        file_name(5, 1, "Long Folder"),
                        file_name(5, 2, "LONGFO~1"),
                    ],
                ),
            ),
            (
                31,
                record(
                    1,
                    0,
                    &[
                        std_info(0x22),
                        file_name(30, 1, "héllo.txt"),
                        file_name(5, 1, "link.txt"),
                        attr(0x80, b"12345"),
                    ],
                ),
            ),
            (
                32,
                record(1, 0, &[std_info(0x20), file_name(30, 1, "big.bin")]),
            ),
            (33, record(1, 32, &[big])),
            (34, record(0, 0, &[file_name(30, 1, "deleted")])),
        ];
        let mut out = Parsed::default();
        for (n, mut r) in recs {
            fixup(&mut r, 512).unwrap();
            parse_record(&r, n, &mut out);
        }
        let ix = crate::index::Index::build(assemble("C:", vec![out], 40, &AtomicU32::new(0)));
        let mut got: Vec<_> = (0..ix.len() as u32)
            .map(|i| (ix.path(i), ix.size[i as usize], ix.attr[i as usize]))
            .collect();
        got.sort();
        assert_eq!(
            got,
            [
                ("C:".to_string(), 0, 0x10),
                ("C:\\Long Folder".to_string(), 0, 0x10),
                ("C:\\Long Folder\\big.bin".to_string(), 5_000_000_000, 0x20),
                ("C:\\Long Folder\\héllo.txt".to_string(), 5, 0x22),
                ("C:\\link.txt".to_string(), 5, 0x22),
            ]
        );
        assert!(
            (0..ix.len()).all(|i| ix.ctime[i] == 1_700_000_000 && ix.mtime[i] == 1_700_000_060)
        );
    }
    #[test]
    fn run_lists() {
        assert_eq!(
            runs(&[0x21, 0x18, 0x34, 0x56, 0x11, 4, 0xFF, 0]).unwrap(),
            [(0x5634, 0x18), (0x5633, 4)]
        );
    }
    #[test]
    fn bad_marks_are_rejected() {
        let mut r = record(1, 0, &[]);
        r[510] = 1;
        assert!(fixup(&mut r, 512).is_none());
    }
    #[test]
    fn bad_run_lists_are_rejected() {
        assert!(runs(&[]).is_none());
        assert!(runs(&[0x21, 1]).is_none());
        assert!(runs(&[0x99; 30]).is_none());
        assert!(runs(&[0x11, 1, 0xFF, 0]).is_none()); // before the start of the disk
        let far = [0x81, 1, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F];
        assert!(runs(&[&far[..], &far[..], &[0]].concat()).is_none()); // past any possible disk
    }
    #[test]
    fn wild_record_numbers_are_ignored() {
        let mut out = Parsed::default();
        for base in [u32::MAX as u64, 4_000_000_000, 0xFFFF_FFFF_FFFF] {
            let mut r = record(1, base, &[std_info(0), file_name(5, 1, "bad")]);
            fixup(&mut r, 512).unwrap();
            parse_record(&r, 30, &mut out);
        }
        let ix = crate::index::Index::build(assemble("C:", vec![out], 40, &AtomicU32::new(0)));
        assert_eq!(ix.alive, 1);
    }
    /// Damages valid records in many ways: the result may be wrong, but must never crash.
    #[test]
    fn damaged_records_never_crash() {
        let good = record(
            3,
            0,
            &[
                std_info(6),
                file_name(5, 1, "name.txt"),
                attr(0x80, b"12345"),
            ],
        );
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for _ in 0..3_000 {
            let mut r = good.clone();
            for _ in 0..1 + next() % 8 {
                // Mostly the part in use.
                let at = (next() % if next() % 4 == 0 { 1024 } else { 320 }) as usize;
                r[at] = next() as u8;
            }
            r.truncate(if next() % 8 == 0 {
                (next() % 1025) as usize
            } else {
                1024
            });
            let mut out = Parsed::default();
            let _ = fixup(&mut r, 512);
            parse_record(&r, 30, &mut out);
            let _ = runs(&r[..r.len().min(64)]);
            crate::index::Index::build(assemble("C:", vec![out], 40, &AtomicU32::new(0)));
        }
    }
}

//! Reads what changed on an NTFS or ReFS drive while the program wasn't running, from the drive's own change journal.
//! The unprivileged form of the request is used, so administrator rights aren't needed.
use crate::shell;
use crate::walk::{Handle, long_path, open_dir, wide};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::*;

/// A place in a drive's journal.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Cursor {
    pub root: String,
    serial: u32,
    journal: u64,
    usn: i64,
}

/// Folders by their number on the drive.
#[derive(Default, Debug)]
pub struct Changes {
    /// Something directly inside these changed.
    pub dirty: HashSet<u128>,
    /// These were created, renamed or moved, so everything inside them is in question.
    pub fresh: HashSet<u128>,
}

/// With more than this, reading the drive again is quicker.
const MOST: usize = 30_000;

/// `C:` for anything on drive C.
fn drive(root: &str) -> Option<&str> {
    let b = root.as_bytes();
    (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':').then(|| &root[..2])
}

fn volume(root: &str) -> Option<Handle> {
    let w = wide(&format!("\\\\.\\{}", drive(root)?));
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            FILE_TRAVERSE,
            share,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    (h != INVALID_HANDLE_VALUE).then_some(Handle(h))
}

fn query(h: &Handle) -> Option<USN_JOURNAL_DATA_V0> {
    let mut d = USN_JOURNAL_DATA_V0::default();
    let mut got = 0;
    let ok = unsafe {
        DeviceIoControl(
            h.0,
            FSCTL_QUERY_USN_JOURNAL,
            std::ptr::null(),
            0,
            (&raw mut d).cast(),
            size_of_val(&d) as u32,
            &mut got,
            std::ptr::null_mut(),
        )
    };
    (ok != 0 && got as usize >= size_of_val(&d)).then_some(d)
}

/// Where the journal stands; `None` when the drive has none that can be used.
pub fn now(root: &str) -> Option<Cursor> {
    let (fs, serial) = shell::volume(drive(root)?);
    if fs != "NTFS" && fs != "ReFS" {
        return None;
    }
    let q = query(&volume(root)?)?;
    Some(Cursor {
        root: root.to_string(),
        serial,
        journal: q.UsnJournalID,
        usn: q.NextUsn,
    })
}

/// What changed since; `None` when the journal no longer goes back that far.
pub fn since(c: &Cursor) -> Option<Changes> {
    if shell::volume(drive(&c.root)?).1 != c.serial {
        return None;
    }
    let h = volume(&c.root)?;
    let q = query(&h)?;
    if q.UsnJournalID != c.journal
        || c.usn < q.FirstUsn
        || c.usn < q.LowestValidUsn
        || c.usn > q.NextUsn
    {
        return None;
    }
    let mut out = Changes::default();
    let mut ask = READ_USN_JOURNAL_DATA_V1 {
        StartUsn: c.usn,
        ReasonMask: u32::MAX,
        UsnJournalID: c.journal,
        MinMajorVersion: 2,
        MaxMajorVersion: 3,
        ..Default::default()
    };
    let mut buf = vec![0u64; 32 * 1024];
    while ask.StartUsn < q.NextUsn {
        let mut got = 0;
        let ok = unsafe {
            DeviceIoControl(
                h.0,
                FSCTL_READ_UNPRIVILEGED_USN_JOURNAL,
                (&raw const ask).cast(),
                size_of_val(&ask) as u32,
                buf.as_mut_ptr().cast(),
                (buf.len() * 8) as u32,
                &mut got,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return None;
        }
        let next = records(&bytemuck::cast_slice(&buf)[..got as usize], &mut out)?;
        if next <= ask.StartUsn {
            break;
        }
        ask.StartUsn = next;
        if out.dirty.len() + out.fresh.len() > MOST {
            return None;
        }
    }
    Some(out)
}

/// Goes through one answer; gives where the next one starts.
fn records(b: &[u8], out: &mut Changes) -> Option<i64> {
    let u32_at = |o: usize| Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?));
    let u64_at = |o: usize| Some(u64::from_le_bytes(b.get(o..o + 8)?.try_into().ok()?));
    let u128_at = |o: usize| Some(u128::from_le_bytes(b.get(o..o + 16)?.try_into().ok()?));
    let next = u64_at(0)? as i64;
    let mut o = 8;
    while o + 60 <= b.len() {
        let len = u32_at(o)? as usize;
        if len < 60 || o + len > b.len() {
            return None;
        }
        // ReFS numbers are twice as long.
        let (file, parent, rest) = match u32_at(o + 4)? & 0xFFFF {
            2 => (u64_at(o + 8)? as u128, u64_at(o + 16)? as u128, o + 24),
            3 if len >= 76 => (u128_at(o + 8)?, u128_at(o + 24)?, o + 40),
            _ => return None,
        };
        let (reason, attr) = (u32_at(rest + 16)?, u32_at(rest + 28)?);
        out.dirty.insert(parent);
        let new =
            USN_REASON_FILE_CREATE | USN_REASON_RENAME_NEW_NAME | USN_REASON_REPARSE_POINT_CHANGE;
        if attr & FILE_ATTRIBUTE_DIRECTORY != 0 && reason & new != 0 {
            out.fresh.insert(file);
        }
        o += len;
    }
    Some(next)
}

/// The places of those folders below `root`, as paths relative to it ("" is the root itself).
/// Folders that are gone are left out: their own parents changed too. `None` when the root can't be told.
pub fn below(root: &str, ids: &HashSet<u128>) -> Option<Vec<String>> {
    let d = drive(root)?;
    let hint = open_dir(d, 0)?;
    // The root may have been given by a short name or through a link, but these paths have neither.
    let top = open_dir(root, 0)?;
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    let known = unsafe { GetFileInformationByHandle(top.0, &mut i) } != 0;
    if !known || i.dwVolumeSerialNumber != shell::volume(d).1 {
        return None;
    }
    let base: Vec<String> = final_path(&top)?
        .split('\\')
        .filter(|p| !p.is_empty())
        .map(str::to_lowercase)
        .collect();
    let found = ids
        .iter()
        .filter_map(|&id| {
            let p = path(&hint, id)?;
            let parts: Vec<&str> = p.split('\\').filter(|p| !p.is_empty()).collect();
            let inside = parts.len() >= base.len()
                && base.iter().zip(&parts).all(|(a, b)| *a == b.to_lowercase());
            inside.then(|| parts[base.len()..].join("\\"))
        })
        .collect();
    Some(found)
}

/// A folder's path on its drive, without the drive letter.
fn path(hint: &Handle, id: u128) -> Option<String> {
    let mut d = FILE_ID_DESCRIPTOR {
        dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
        Type: FileIdType,
        ..Default::default()
    };
    match i64::try_from(id) {
        Ok(n) => d.Anonymous.FileId = n,
        Err(_) => {
            d.Type = ExtendedFileIdType;
            d.Anonymous.ExtendedFileId = FILE_ID_128 {
                Identifier: id.to_le_bytes(),
            };
        }
    }
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let h = unsafe {
        OpenFileById(
            hint.0,
            &d,
            FILE_READ_ATTRIBUTES,
            share,
            std::ptr::null(),
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return None;
    }
    final_path(&Handle(h))
}

/// Where something really is on its drive, without the drive letter.
fn final_path(h: &Handle) -> Option<String> {
    let mut b = vec![0u16; 1024];
    loop {
        let n = unsafe {
            GetFinalPathNameByHandleW(h.0, b.as_mut_ptr(), b.len() as u32, VOLUME_NAME_NONE)
        } as usize;
        if n == 0 || n > 40_000 {
            return None;
        }
        if n < b.len() {
            return Some(String::from_utf16_lossy(&b[..n]));
        }
        b.resize(n + 1, 0);
    }
}

/// What tells a file from others (drive, number) and its attributes.
pub fn identity(path: &str) -> Option<((u32, u64), u32)> {
    let w = wide(&long_path(path));
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    unsafe {
        let h = CreateFileW(
            w.as_ptr(),
            FILE_READ_ATTRIBUTES,
            share,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let h = Handle(h);
        let mut i: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        (GetFileInformationByHandle(h.0, &mut i) != 0).then_some({
            (
                (
                    i.dwVolumeSerialNumber,
                    (i.nFileIndexHigh as u64) << 32 | i.nFileIndexLow as u64,
                ),
                i.dwFileAttributes,
            )
        })
    }
}

/// Online-only files: reading them would download them.
pub const AWAY: u32 =
    FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;

#[cfg(test)]
mod tests {
    use super::*;

    fn record(file: u64, parent: u64, reason: u32, attr: u32) -> Vec<u8> {
        let mut r = vec![0u8; 64];
        r[0] = 64;
        r[4] = 2;
        r[8..16].copy_from_slice(&file.to_le_bytes());
        r[16..24].copy_from_slice(&parent.to_le_bytes());
        r[40..44].copy_from_slice(&reason.to_le_bytes());
        r[52..56].copy_from_slice(&attr.to_le_bytes());
        r
    }

    #[test]
    fn reads_answers() {
        let b = [
            77u64.to_le_bytes().to_vec(),
            record(1, 2, USN_REASON_FILE_CREATE, FILE_ATTRIBUTE_DIRECTORY),
            record(3, 4, USN_REASON_FILE_CREATE, 0),
        ]
        .concat();
        let mut c = Changes::default();
        assert_eq!(records(&b, &mut c), Some(77));
        assert_eq!(
            (c.dirty, c.fresh),
            (HashSet::from([2u128, 4]), HashSet::from([1]))
        );
    }
    #[test]
    fn reads_long_numbers() {
        let mut r = vec![0u8; 80];
        r[0] = 80;
        r[4] = 3;
        r[8..24].copy_from_slice(&(9u128 << 64 | 1).to_le_bytes());
        r[24..40].copy_from_slice(&(9u128 << 64 | 2).to_le_bytes());
        r[56..60].copy_from_slice(&USN_REASON_RENAME_NEW_NAME.to_le_bytes());
        r[68..72].copy_from_slice(&FILE_ATTRIBUTE_DIRECTORY.to_le_bytes());
        let mut c = Changes::default();
        assert_eq!(
            records(&[77u64.to_le_bytes().to_vec(), r.clone()].concat(), &mut c),
            Some(77)
        );
        assert_eq!(
            (c.dirty, c.fresh),
            (HashSet::from([9 << 64 | 2]), HashSet::from([9 << 64 | 1]))
        );
        r[0] = 70;
        assert_eq!(
            records(
                &[77u64.to_le_bytes().to_vec(), r].concat(),
                &mut Changes::default()
            ),
            None
        );
    }
    #[test]
    fn damaged_answers_are_refused() {
        let good = [77u64.to_le_bytes().to_vec(), record(1, 2, 0, 0)].concat();
        for (at, v) in [(8, 0u8), (8, 1), (8, 200), (12, 3)] {
            let mut b = good.clone();
            b[at] = v;
            assert_eq!(records(&b, &mut Changes::default()), None, "{at} {v}");
        }
        assert_eq!(records(&[1, 2], &mut Changes::default()), None);
    }
    /// Only where the temporary folder is on a drive with a journal.
    #[test]
    fn sees_real_changes() {
        let dir = std::env::var_os("SWIFTFIND_TEST_DIR")
            .map_or_else(std::env::temp_dir, Into::into)
            .join(format!("swiftfind-journal-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("old")).unwrap();
        let root = std::fs::canonicalize(&dir)
            .unwrap()
            .to_string_lossy()
            .trim_start_matches("\\\\?\\")
            .to_string();
        let start = now(&root);
        println!("journal: {start:?}");
        if let Some(c) = start {
            std::fs::write(dir.join("old\\x.txt"), "x").unwrap();
            std::fs::create_dir(dir.join("new")).unwrap();
            let ch = since(&c).unwrap();
            let mut dirty = below(&root, &ch.dirty).unwrap();
            dirty.sort();
            assert_eq!(dirty, ["", "old"]);
            assert_eq!(below(&root, &ch.fresh).unwrap(), ["new"]);
            let stale = Cursor {
                journal: c.journal ^ 1,
                ..c
            };
            assert!(since(&stale).is_none());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

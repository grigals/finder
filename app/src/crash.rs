//! Crash reports: small text files kept on this PC only, cleared automatically.
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use windows_sys::Win32::System::Diagnostics::Debug::{
    EXCEPTION_POINTERS, SetUnhandledExceptionFilter,
};

const MAX_FILES: usize = 10;
const MAX_TOTAL: u64 = 512 * 1024;
const MAX_REPORT: usize = 64 * 1024;
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);

pub fn dir() -> Option<PathBuf> {
    Some(crate::settings::db_file()?.parent()?.join("logs"))
}

/// Call once, as early as possible.
pub fn install() {
    if let Some(d) = dir() {
        prune(&d, SystemTime::now());
    }
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let place = info.location().map_or_else(
            || "unknown".into(),
            |l| format!("{}:{}", l.file(), l.line()),
        );
        let what = format!(
            "Panic in thread '{}' at {place}\n{}\n\n{}",
            thread.name().unwrap_or("unnamed"),
            message(info.payload()),
            std::backtrace::Backtrace::force_capture()
        );
        report(&what);
        usual(info);
    }));
    unsafe { SetUnhandledExceptionFilter(Some(native)) };
}

fn message(p: &(dyn std::any::Any + Send)) -> &str {
    p.downcast_ref::<&str>()
        .copied()
        .or_else(|| p.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("no message")
}

/// Crashes below Rust: bad memory access in a driver, a shell extension and so on.
unsafe extern "system" fn native(p: *const EXCEPTION_POINTERS) -> i32 {
    unsafe {
        if !p.is_null() && !(*p).ExceptionRecord.is_null() {
            let r = &*(*p).ExceptionRecord;
            report(&format!(
                "Windows exception 0x{:08X} at {:p}",
                r.ExceptionCode as u32, r.ExceptionAddress
            ));
        }
    }
    0 // let Windows carry on as usual
}

fn report(what: &str) {
    let Some(d) = dir() else { return };
    let now = SystemTime::now();
    let _ = write(&d, what, now);
    prune(&d, now);
}

fn write(d: &Path, what: &str, now: SystemTime) -> std::io::Result<PathBuf> {
    use std::io::Write;
    std::fs::create_dir_all(d)?;
    let stamp = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let p = d.join(format!("crash-{stamp}-{}.txt", std::process::id()));
    let text = format!(
        "Swiftfind {}\nTime (unix ms): {stamp}\nAdministrator: {}\n\n{what}\n",
        env!("CARGO_PKG_VERSION"),
        crate::shell::elevated()
    );
    // Never follows or replaces something already there.
    std::fs::File::create_new(&p)?.write_all(cut(&text).as_bytes())?;
    Ok(p)
}

fn cut(s: &str) -> &str {
    let mut n = s.len().min(MAX_REPORT);
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    &s[..n]
}

/// Keeps the newest reports within the limits on number, size and age. Touches nothing but crash reports.
fn prune(d: &Path, now: SystemTime) {
    let Ok(list) = std::fs::read_dir(d) else {
        return;
    };
    let mut all: Vec<(SystemTime, u64, PathBuf)> = list
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let name = name.to_str()?;
            let m = e.metadata().ok()?; // does not follow links
            (name.starts_with("crash-") && name.ends_with(".txt") && m.is_file()).then_some((
                m.modified().ok()?,
                m.len(),
                e.path(),
            ))
        })
        .collect();
    all.sort_by(|a, b| b.cmp(a));
    let mut total = 0;
    for (k, (t, len, p)) in all.into_iter().enumerate() {
        total += len;
        let old = now.duration_since(t).is_ok_and(|age| age > MAX_AGE);
        if k >= MAX_FILES || total > MAX_TOTAL || old {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Temp {
        fn new(tag: &str) -> Temp {
            let d =
                std::env::temp_dir().join(format!("swiftfind-crash-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Temp(d)
        }
        fn file(&self, name: &str, len: usize) {
            std::fs::write(self.0.join(name), vec![b'x'; len]).unwrap();
        }
        fn count(&self) -> usize {
            std::fs::read_dir(&self.0).unwrap().count()
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn writes_a_bounded_report() {
        let t = Temp::new("write");
        let p = write(&t.0, &"é".repeat(MAX_REPORT), SystemTime::now()).unwrap();
        let text = std::fs::read_to_string(p).unwrap();
        assert!(text.starts_with("Swiftfind ") && text.len() <= MAX_REPORT);
    }
    #[test]
    fn keeps_only_the_newest() {
        let t = Temp::new("count");
        let old = SystemTime::now() - Duration::from_secs(60);
        for k in 0..15 {
            let name = format!("crash-{k}.txt");
            t.file(&name, 10);
            let f = std::fs::File::options()
                .write(true)
                .open(t.0.join(&name))
                .unwrap();
            f.set_modified(old + Duration::from_secs(k)).unwrap();
        }
        prune(&t.0, SystemTime::now());
        assert_eq!(t.count(), MAX_FILES);
        assert!(t.0.join("crash-14.txt").exists() && !t.0.join("crash-4.txt").exists());
    }
    #[test]
    fn keeps_within_the_size_limit() {
        let t = Temp::new("size");
        for k in 0..4 {
            t.file(&format!("crash-{k}.txt"), 200 * 1024);
        }
        prune(&t.0, SystemTime::now());
        assert_eq!(t.count(), 2);
    }
    #[test]
    fn drops_old_reports_and_nothing_else() {
        let t = Temp::new("age");
        t.file("crash-1.txt", 10);
        t.file("notes.txt", 10);
        t.file("crash-1.log", 10);
        std::fs::create_dir(t.0.join("crash-dir.txt")).unwrap();
        prune(&t.0, SystemTime::now() + MAX_AGE + Duration::from_secs(60));
        assert!(!t.0.join("crash-1.txt").exists());
        assert_eq!(t.count(), 3);
    }
    #[test]
    fn a_missing_folder_is_fine() {
        prune(Path::new("C:\\nowhere\\at\\all"), SystemTime::now());
    }

    /// Crashes on purpose, but only when started by `real_crashes_leave_reports`.
    #[test]
    fn child() {
        match std::env::var("SWIFTFIND_TEST_CRASH").as_deref() {
            Ok("panic") => {
                install();
                panic!("made to fail");
            }
            Ok("native") => {
                install();
                unsafe {
                    windows_sys::Win32::System::Diagnostics::Debug::RaiseException(
                        0xC000_0005,
                        1,
                        0,
                        std::ptr::null(),
                    )
                };
            }
            _ => {}
        }
    }
    #[test]
    fn real_crashes_leave_reports() {
        for (how, want) in [("panic", "made to fail"), ("native", "0xC0000005")] {
            let t = Temp::new(how);
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "crash::tests::child", "--nocapture"])
                .env("SWIFTFIND_TEST_CRASH", how)
                .env("LOCALAPPDATA", &t.0)
                .output()
                .unwrap();
            assert!(!out.status.success(), "{how}");
            let logs = t.0.join("Swiftfind").join("logs");
            let all: Vec<_> = std::fs::read_dir(&logs).unwrap().flatten().collect();
            assert_eq!(all.len(), 1, "{how}");
            let text = std::fs::read_to_string(all[0].path()).unwrap();
            assert!(text.contains(want), "{text}");
        }
    }
}

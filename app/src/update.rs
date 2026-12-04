//! Looks for a newer release. Nothing is downloaded or installed: the person is only told, and shown the page.
use crate::shell;
use crate::walk::wide;
use parking_lot::Mutex;
use std::ffi::c_void;
use windows_sys::Win32::Networking::WinHttp::*;

const HOST: &str = "api.github.com";
const DAY: u64 = 86_400;

#[derive(Clone, PartialEq, Debug)]
pub enum News {
    Newer(String),
    Latest,
    Unknown,
}

/// What the last look found, and where; taken by the window.
pub struct Found {
    pub news: News,
    pub asked: bool,
    pub from: String,
}
pub static FOUND: Mutex<Option<Found>> = Mutex::new(None);

/// `owner/name` of the project on GitHub.
pub fn project() -> &'static str {
    env!("CARGO_PKG_REPOSITORY")
        .trim_start_matches("https://github.com/")
        .trim_end_matches('/')
}

/// Takes `owner/name` and a pasted GitHub address; gives `owner/name`.
pub fn address(text: &str) -> Option<String> {
    let t = text.trim();
    let t = t.strip_prefix("https://").unwrap_or(t);
    let t = t.strip_prefix("github.com/").unwrap_or(t);
    let mut p = t.trim_end_matches('/').split('/');
    let (owner, name) = (p.next()?, p.next()?);
    let name = name.strip_suffix(".git").unwrap_or(name);
    let ok = |x: &str| {
        (1..=100).contains(&x.len())
            && !x.starts_with('.')
            && x.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    (ok(owner) && ok(name) && p.next().is_none()).then(|| format!("{owner}/{name}"))
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Once a day.
pub fn due(checked: u64) -> bool {
    now().saturating_sub(checked) >= DAY || checked > now()
}

/// `asked`: the person wants to hear about it even when there is nothing new. `early`: test versions count too.
pub fn check(from: &str, early: bool, asked: bool, wake: impl FnOnce() + Send + 'static) {
    let from = from.to_string();
    std::thread::spawn(move || {
        let found = if early {
            get(HOST, &format!("/repos/{from}/releases?per_page=30")).and_then(|b| newest(&b))
        } else {
            get(HOST, &format!("/repos/{from}/releases/latest")).and_then(|b| tag(&b))
        };
        let news = match found {
            Some(t) if newer(&t, env!("CARGO_PKG_VERSION")) => News::Newer(t),
            Some(_) => News::Latest,
            None => News::Unknown,
        };
        *FOUND.lock() = Some(Found { news, asked, from });
        wake();
    });
}

fn tag(b: &[u8]) -> Option<String> {
    version(&serde_json::from_slice(b).ok()?)
}

/// The highest version in a list of releases.
fn newest(b: &[u8]) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(b).ok()?;
    let mut best: Option<String> = None;
    for r in v.as_array()? {
        if r["draft"].as_bool() != Some(true)
            && let Some(t) = version(r)
            && best.as_ref().is_none_or(|b| newer(&t, b))
        {
            best = Some(t);
        }
    }
    best
}

fn version(release: &serde_json::Value) -> Option<String> {
    let t = release["tag_name"].as_str()?.trim_start_matches('v');
    parts(t).map(|_| t.to_string())
}

/// A part of a test version's name; numbers come before words.
#[derive(PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Piece {
    Number(u32),
    Word(String),
}

/// The numbers of a version, and what follows them: a test version such as 0.2.0-beta.1 comes before 0.2.0.
fn parts(v: &str) -> Option<(Vec<u32>, bool, Vec<Piece>)> {
    let (numbers, rest) = v.split_once('-').map_or((v, None), |x| (x.0, Some(x.1)));
    let mut n: Vec<u32> = numbers
        .split('.')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    if n.len() > 4 || v.len() > 40 {
        return None;
    }
    n.resize(4, 0);
    let mut pieces = vec![];
    for p in rest.iter().flat_map(|r| r.split('.')) {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return None;
        }
        pieces.push(match p.parse() {
            Ok(k) => Piece::Number(k),
            _ => Piece::Word(p.into()),
        });
    }
    Some((n, rest.is_none(), pieces))
}

fn newer(a: &str, b: &str) -> bool {
    match (parts(a), parts(b)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

struct Net(*mut c_void);
impl Drop for Net {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// One HTTPS request; the answer only when it is a success, and at most 1 MB of it.
fn get(host: &str, path: &str) -> Option<Vec<u8>> {
    let net = |h: *mut c_void| (!h.is_null()).then_some(Net(h));
    unsafe {
        let s = net(WinHttpOpen(
            wide("Swiftfind").as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        ))?;
        WinHttpSetTimeouts(s.0, 10_000, 10_000, 10_000, 10_000);
        let c = net(WinHttpConnect(s.0, wide(host).as_ptr(), 443, 0))?;
        let r = net(WinHttpOpenRequest(
            c.0,
            wide("GET").as_ptr(),
            wide(path).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        if WinHttpSendRequest(r.0, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(r.0, std::ptr::null_mut()) == 0
        {
            return None;
        }
        let (mut status, mut n) = (0u32, 4u32);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        if WinHttpQueryHeaders(
            r.0,
            what,
            std::ptr::null(),
            (&raw mut status).cast(),
            &mut n,
            std::ptr::null_mut(),
        ) == 0
            || status != 200
        {
            return None;
        }
        let mut out = vec![];
        let mut buf = [0u8; 8192];
        loop {
            let mut got = 0;
            if WinHttpReadData(r.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut got) == 0
                || out.len() > 1 << 20
            {
                return None;
            }
            if got == 0 {
                return Some(out);
            }
            out.extend_from_slice(&buf[..got as usize]);
        }
    }
}

/// Shows a release on GitHub; the version is one that `parts` could read.
pub fn open_page(from: &str, version: &str) {
    shell::open_web(&format!(
        "https://github.com/{from}/releases/tag/v{version}"
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("0.2.0", "0.1.9") && newer("1.0", "0.9.9") && newer("0.10.0", "0.9.0"));
        assert!(!newer("0.1.0", "0.1.0") && !newer("0.1", "0.1.0") && !newer("x", "0.1.0"));
        assert!(newer("0.2.0", "0.2.0-beta.1") && newer("0.3.0", "0.2.0-beta.1"));
        assert!(!newer("0.1.0", "0.2.0-beta.1"));
        assert_eq!(tag(br#"{"tag_name":"v1.2.3"}"#).as_deref(), Some("1.2.3"));
        for bad in [
            &br#"{"tag_name":"v1.2\nOpen me"}"#[..],
            b"{}",
            b"<html>",
            br#"{"tag_name":"1.2.3.4.5"}"#,
        ] {
            assert_eq!(tag(bad), None);
        }
        assert_eq!(address(project()).as_deref(), Some(project()));
    }
    #[test]
    fn test_versions() {
        assert!(newer("0.2.0-beta.10", "0.2.0-beta.9") && newer("0.2.0-rc.1", "0.2.0-beta.9"));
        assert!(newer("0.2.0-beta.1", "0.2.0-beta") && newer("0.3.0-beta.1", "0.2.0"));
        assert!(!newer("0.2.0-beta.1", "0.2.0") && !newer("0.2.0-beta.1", "0.2.0-beta.1"));
        for bad in ["1.0-", "1.0-a..b", "1.0-a/b", "1.0-é", "1.0-a b", "-beta"] {
            assert_eq!(parts(bad), None, "{bad}");
        }
        let list =
            br#"[{"tag_name":"v0.2.0"},{"tag_name":"v0.9.0","draft":true},{"tag_name":"odd"},
            {"tag_name":"v0.3.0-beta.2","prerelease":true},{"tag_name":"v0.3.0-beta.1"}]"#;
        assert_eq!(newest(list).as_deref(), Some("0.3.0-beta.2"));
        assert_eq!(newest(b"[]"), None);
        assert_eq!(newest(b"{}"), None);
    }
    #[test]
    fn addresses() {
        for good in [
            "a-b/c.d",
            " https://github.com/a-b/c.d/ ",
            "github.com/a-b/c.d.git",
        ] {
            assert_eq!(address(good).as_deref(), Some("a-b/c.d"), "{good}");
        }
        for bad in [
            "",
            "a",
            "a/",
            "/b",
            "a/b/c",
            "a/..",
            "a/b?c",
            "https://example.com/a/b",
            "a/b c",
        ] {
            assert_eq!(address(bad), None, "{bad}");
        }
    }
    #[test]
    fn once_a_day() {
        assert!(due(0) && due(now() - DAY) && due(now() + 1000) && !due(now() - 10));
    }
    /// Needs the internet: cargo test -- --ignored
    #[test]
    #[ignore]
    fn asks_github() {
        assert!(
            get(HOST, "/repos/rust-lang/rust/releases/latest")
                .and_then(|b| tag(&b))
                .is_some()
        );
        let list = get(HOST, "/repos/rust-lang/rust/releases?per_page=3");
        assert!(list.and_then(|b| newest(&b)).is_some());
        assert!(get(HOST, "/no/such/page").is_none());
    }
}

//! Looks for a newer release, and on request downloads its setup, checks it against GitHub's checksum and starts it.
//! Only Finder's own releases install; those from another address are only shown.
use crate::shell;
use crate::walk::wide;
use parking_lot::Mutex;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

const HOST: &str = "api.github.com";
const DAY: u64 = 86_400;

#[derive(Clone, PartialEq, Debug)]
pub enum News {
    Newer(Release),
    Latest,
    Unknown,
}

/// A release and its setup.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Release {
    pub version: String,
    /// Where the setup is; empty when the release has none.
    pub url: String,
    pub size: u64,
    /// GitHub's checksum of the setup, in lower-case hex.
    pub sha256: Option<String>,
}

impl Release {
    /// Only a setup from Finder's own releases, with a checksum to check it against, is started.
    pub fn installable(&self, from: &str) -> bool {
        let own = format!("https://github.com/{}/releases/download/", project()).to_lowercase();
        from.eq_ignore_ascii_case(project())
            && self.sha256.is_some()
            && self.url.to_lowercase().starts_with(&own)
    }
}

/// Where an update is in being downloaded and installed.
#[derive(Clone, PartialEq, Debug, Default)]
pub enum Stage {
    #[default]
    Idle,
    /// The share downloaded so far.
    Getting(f32),
    /// The setup is downloaded and checked; it starts when asked to, or when this program is closed.
    Ready(PathBuf),
    /// The setup has started; it closes this program, installs and starts the new version.
    Installing,
    Failed(String),
}
static STAGE: Mutex<Stage> = Mutex::new(Stage::Idle);

pub fn stage() -> Stage {
    STAGE.lock().clone()
}

/// Downloads the release's setup and checks it, out of the way of the window.
pub fn fetch_setup(r: Release, wake: impl Fn() + Send + 'static) {
    {
        let mut s = STAGE.lock();
        if matches!(*s, Stage::Getting(_) | Stage::Installing) {
            return;
        }
        *s = Stage::Getting(0.0);
    }
    wake();
    std::thread::spawn(move || {
        *STAGE.lock() = match fetch(&r, &wake) {
            Ok(file) => {
                *READY.lock() = Some((file.clone(), r.sha256.unwrap_or_default()));
                Stage::Ready(file)
            }
            Err(e) => Stage::Failed(e),
        };
        wake();
    });
}

/// The downloaded setup and its checksum, for when it is started.
static READY: Mutex<Option<(PathBuf, String)>> = Mutex::new(None);

/// Starts the setup that was downloaded; it closes this program, installs and starts the new version.
pub fn install(wake: impl Fn() + Send + 'static) {
    let Some((file, sum)) = READY.lock().take() else {
        return;
    };
    *STAGE.lock() = match start(&file, &sum) {
        Ok(()) => Stage::Installing,
        Err(e) => Stage::Failed(e),
    };
    wake();
}

/// When this program is closed with a setup waiting, the setup is started.
pub fn install_on_close() {
    if let Some((file, sum)) = READY.lock().take() {
        let _ = start(&file, &sum);
    }
}

fn fetch(r: &Release, wake: &impl Fn()) -> Result<PathBuf, String> {
    let sum = r
        .sha256
        .as_deref()
        .ok_or("This release has no checksum, so it can't be installed from here")?;
    let (host, path) = r
        .url
        .strip_prefix("https://")
        .and_then(|u| u.split_once('/'))
        .ok_or("The download address isn't a secure one")?;
    let dir = crate::settings::updates_dir().ok_or("There is no folder to download to")?;
    // Setups downloaded before are no longer needed.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|_| "The download folder can't be made")?;
    let mut shown = 0.0;
    let bytes = download(host, &format!("/{path}"), r.size, |p| {
        if p - shown >= 0.01 {
            shown = p;
            *STAGE.lock() = Stage::Getting(p.min(1.0));
            wake();
        }
    })
    .ok_or("The download didn't finish. Try again in a little while.")?;
    if sha256(&bytes) != sum {
        return Err("The download didn't match GitHub's checksum and was thrown away".into());
    }
    let file = dir.join(format!(
        "Finder-Setup-{}.exe",
        r.version.trim_start_matches('v')
    ));
    std::fs::write(&file, &bytes).map_err(|_| "The download couldn't be saved")?;
    Ok(file)
}

/// Starts the setup, once it is certain the file is still the one that was checked.
fn start(file: &Path, sum: &str) -> Result<(), String> {
    let now = std::fs::read(file).map_err(|_| "The downloaded setup is gone")?;
    if sha256(&now) != sum {
        return Err("The downloaded setup changed since it was checked".into());
    }
    std::process::Command::new(file)
        .args(["--install", "--silent", "--start"])
        .spawn()
        .map(|_| ())
        .map_err(|_| "The setup couldn't be started".into())
}

/// SHA-256 by Windows itself, in lower-case hex.
fn sha256(data: &[u8]) -> String {
    let mut out = [0u8; 32];
    let Ok(n) = u32::try_from(data.len()) else {
        return String::new();
    };
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            std::ptr::null(),
            0,
            data.as_ptr(),
            n,
            out.as_mut_ptr(),
            32,
        )
    };
    if status != 0 {
        return String::new();
    }
    out.iter().map(|b| format!("{b:02x}")).collect()
}

/// What the last look found, and where; taken by the window.
pub struct Found {
    pub news: News,
    pub asked: bool,
    pub from: String,
}
pub static FOUND: Mutex<Option<Found>> = Mutex::new(None);

/// `owner/name` of the project on GitHub: `APP_REPO`, which the shared CI sets from appkit.toml, or else the
/// repository named in Cargo.toml.
pub fn project() -> &'static str {
    match option_env!("APP_REPO") {
        Some(r) if !r.is_empty() => r,
        _ => env!("CARGO_PKG_REPOSITORY")
            .trim_start_matches("https://github.com/")
            .trim_end_matches('/'),
    }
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
            get(HOST, &format!("/repos/{from}/releases/latest")).and_then(|b| one(&b))
        };
        let news = match found {
            Some(r) if newer(&r.version, env!("CARGO_PKG_VERSION")) => News::Newer(r),
            Some(_) => News::Latest,
            None => News::Unknown,
        };
        *FOUND.lock() = Some(Found { news, asked, from });
        wake();
    });
}

fn one(b: &[u8]) -> Option<Release> {
    release(&serde_json::from_slice(b).ok()?)
}

/// The release with the highest version in a list of them.
fn newest(b: &[u8]) -> Option<Release> {
    let v: serde_json::Value = serde_json::from_slice(b).ok()?;
    let mut best: Option<Release> = None;
    for r in v.as_array()? {
        if r["draft"].as_bool() != Some(true)
            && let Some(t) = release(r)
            && best.as_ref().is_none_or(|b| newer(&t.version, &b.version))
        {
            best = Some(t);
        }
    }
    best
}

/// A release's version, and its setup where it has one.
fn release(r: &serde_json::Value) -> Option<Release> {
    let version = version(r)?;
    let empty = vec![];
    let assets = r["assets"].as_array().unwrap_or(&empty);
    let setup = assets.iter().find(|a| {
        let n = a["name"].as_str().unwrap_or("").to_lowercase();
        n.contains("setup") && n.ends_with(".exe")
    });
    let Some(a) = setup else {
        return Some(Release {
            version,
            ..Default::default()
        });
    };
    let sha256 = a["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"))
        .map(str::to_lowercase)
        .filter(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()));
    Some(Release {
        version,
        url: a["browser_download_url"].as_str().unwrap_or("").to_string(),
        size: a["size"].as_u64().unwrap_or(0),
        sha256,
    })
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

/// An answered request; closed in this order.
struct Answer {
    r: Net,
    _c: Net,
    _s: Net,
}

/// One HTTPS request; the answer only when it is a success, and at most 1 MB of it.
fn get(host: &str, path: &str) -> Option<Vec<u8>> {
    read(&ask(host, path)?, 1 << 20, |_| {})
}

/// A file of up to 300 MB; `share` hears how much of `size` has come.
fn download(host: &str, path: &str, size: u64, mut share: impl FnMut(f32)) -> Option<Vec<u8>> {
    let a = ask(host, path)?;
    read(&a, 300 << 20, |n| share(n as f32 / size.max(1) as f32))
}

/// Sends a request, following redirects to other secure addresses, and keeps it when the answer is a success.
fn ask(host: &str, path: &str) -> Option<Answer> {
    let net = |h: *mut c_void| (!h.is_null()).then_some(Net(h));
    unsafe {
        let s = net(WinHttpOpen(
            wide("Finder").as_ptr(),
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
        Some(Answer { r, _c: c, _s: s })
    }
}

/// The body of an answer, if it is no longer than `limit`; `each` hears how much has come.
fn read(a: &Answer, limit: usize, mut each: impl FnMut(usize)) -> Option<Vec<u8>> {
    let mut out = vec![];
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let mut got = 0;
        let ok =
            unsafe { WinHttpReadData(a.r.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut got) };
        if ok == 0 || out.len() > limit {
            return None;
        }
        if got == 0 {
            return Some(out);
        }
        out.extend_from_slice(&buf[..got as usize]);
        each(out.len());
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
        let v = |b: &[u8]| one(b).map(|r| r.version);
        assert_eq!(v(br#"{"tag_name":"v1.2.3"}"#).as_deref(), Some("1.2.3"));
        for bad in [
            &br#"{"tag_name":"v1.2\nOpen me"}"#[..],
            b"{}",
            b"<html>",
            br#"{"tag_name":"1.2.3.4.5"}"#,
        ] {
            assert_eq!(v(bad), None);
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
        let v = newest(list).map(|r| r.version);
        assert_eq!(v.as_deref(), Some("0.3.0-beta.2"));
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
    fn setups_and_checksums() {
        let own = format!(
            "https://github.com/{}/releases/download/v9.0.0/finder-v9.0.0-setup.exe",
            project()
        );
        let sum = "AB".repeat(32);
        let json = format!(
            r#"{{"tag_name":"v9.0.0","assets":[{{"name":"SHA256SUMS.txt"}},
            {{"name":"finder-v9.0.0-setup.exe","browser_download_url":"{own}","size":5,"digest":"sha256:{sum}"}}]}}"#
        );
        let r = one(json.as_bytes()).unwrap();
        assert_eq!(
            (r.size, r.sha256.as_deref()),
            (5, Some("ab".repeat(32).as_str()))
        );
        assert!(r.installable(project()) && r.installable(&project().to_uppercase()));
        // Shown, but never started: another address, another place for the file, or nothing to check it with.
        assert!(!r.installable("someone/else"));
        let elsewhere = Release {
            url: "https://example.com/setup.exe".into(),
            ..r.clone()
        };
        assert!(!elsewhere.installable(project()));
        let unchecked = Release {
            sha256: None,
            ..r.clone()
        };
        assert!(!unchecked.installable(project()));
        let bare = one(br#"{"tag_name":"v9.0.0"}"#).unwrap();
        assert!(bare.url.is_empty() && !bare.installable(project()));
        let bad = json.replace(&format!("sha256:{sum}"), "sha256:xyz");
        assert_eq!(one(bad.as_bytes()).unwrap().sha256, None);
    }
    #[test]
    fn hashes() {
        assert_eq!(
            sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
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
                .and_then(|b| one(&b))
                .is_some()
        );
        let list = get(HOST, "/repos/rust-lang/rust/releases?per_page=3");
        assert!(list.and_then(|b| newest(&b)).is_some());
        assert!(get(HOST, "/no/such/page").is_none());
    }
}

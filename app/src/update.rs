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

/// What the last look found; taken by the window.
pub static NEWS: Mutex<Option<(News, bool)>> = Mutex::new(None);

/// `owner/name` of the project on GitHub.
fn project() -> &'static str {
    env!("CARGO_PKG_REPOSITORY")
        .trim_start_matches("https://github.com/")
        .trim_end_matches('/')
}

pub fn page() -> String {
    format!("{}/releases/latest", env!("CARGO_PKG_REPOSITORY"))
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

/// `asked`: the person wants to hear about it even when there is nothing new.
pub fn check(asked: bool, wake: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        let found =
            get(HOST, &format!("/repos/{}/releases/latest", project())).and_then(|b| tag(&b));
        let news = match found {
            Some(t) if newer(&t, env!("CARGO_PKG_VERSION")) => News::Newer(t),
            Some(_) => News::Latest,
            None => News::Unknown,
        };
        *NEWS.lock() = Some((news, asked));
        wake();
    });
}

fn tag(b: &[u8]) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(b).ok()?;
    let t = v["tag_name"].as_str()?.trim_start_matches('v').to_string();
    parts(&t).map(|_| t)
}

fn parts(v: &str) -> Option<Vec<u32>> {
    let v: Vec<u32> = v
        .split('.')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    (1..=4).contains(&v.len()).then_some(v)
}

/// `b` may be a pre-release such as 0.2.0-beta.1, which comes before 0.2.0.
fn newer(a: &str, b: &str) -> bool {
    let (b, early) = b.split_once('-').map_or((b, false), |x| (x.0, true));
    match (parts(a), parts(b)) {
        (Some(mut a), Some(mut b)) => {
            a.resize(4, 0);
            b.resize(4, 0);
            a > b || early && a == b
        }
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

pub fn open_page() {
    shell::open_web(&page());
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
        assert_eq!(project().split('/').count(), 2);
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
        assert!(get(HOST, "/no/such/page").is_none());
    }
}

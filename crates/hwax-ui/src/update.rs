//! Release check against GitHub through WinHTTP (no TLS/HTTP crates). One background thread, asleep between checks.
use crate::shell::Waker;
use crate::tray::wide;
use core::ffi::c_void;
use core::ptr::{null, null_mut};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts, INTERNET_DEFAULT_HTTPS_PORT,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const API_PATH: &str = "/repos/nonsonoAxel/hwax/releases/latest";
const URL_PREFIX: &str = "https://github.com/nonsonoAxel/hwax/";
const EVERY: Duration = Duration::from_secs(24 * 3600);
const TIMEOUT_MS: i32 = 10_000;
const MAX_BODY: usize = 1 << 20;

pub struct Release {
    pub version: String,
    pub url: String,
}

pub struct Updater {
    kick: Sender<bool>,
    rx: Receiver<Release>,
    pub latest: Option<Release>,
}

impl Updater {
    /// Checks now if `on`, then every 24 h while enabled; sleeps in `recv_timeout`, so no polling. Ends when dropped.
    pub fn spawn(on: bool, wake: Waker) -> Updater {
        let (kick, kick_rx) = channel::<bool>();
        let (tx, rx) = channel();
        let _ = std::thread::Builder::new().name("update-check".into()).spawn(move || {
            let mut on = on;
            loop {
                if on {
                    if let Some(r) = check() {
                        if tx.send(r).is_err() {
                            return;
                        }
                        wake();
                    }
                }
                match kick_rx.recv_timeout(EVERY) {
                    Ok(v) => on = v,
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        Updater { kick, rx, latest: None }
    }

    /// Enabling triggers an immediate check; disabling stops the periodic ones.
    pub fn enable(&self, on: bool) {
        let _ = self.kick.send(on);
    }

    pub fn poll(&mut self) {
        while let Ok(r) = self.rx.try_recv() {
            self.latest = Some(r);
        }
    }
}

/// Opens a release page in the default browser; anything outside the project's GitHub URL is ignored.
pub fn open(url: &str) {
    if url.starts_with(URL_PREFIX) {
        // SAFETY: NUL-terminated wide strings that outlive the call.
        unsafe { ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(url).as_ptr(), null(), null(), SW_SHOWNORMAL) };
    }
}

fn parse_ver(s: &str) -> Option<[u64; 3]> {
    let mut v = [0; 3];
    for (slot, p) in v.iter_mut().zip(s.trim_start_matches('v').splitn(3, '.')) {
        *slot = p[..p.bytes().take_while(u8::is_ascii_digit).count()].parse().ok()?;
    }
    Some(v)
}

fn is_newer(latest: &str, current: &str) -> bool {
    matches!((parse_ver(latest), parse_ver(current)), (Some(a), Some(b)) if a > b)
}

fn release(tag: &str, url: &str) -> Option<Release> {
    let version = tag.trim_start_matches('v');
    (url.starts_with(URL_PREFIX) && is_newer(version, env!("CARGO_PKG_VERSION"))).then(|| Release { version: version.into(), url: url.into() })
}

fn check() -> Option<Release> {
    let v: serde_json::Value = serde_json::from_slice(&get("api.github.com", API_PATH)?).ok()?;
    release(v.get("tag_name")?.as_str()?, v.get("html_url")?.as_str()?)
}

struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: non-null WinHTTP handle owned by this guard.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn handle(h: *mut c_void) -> Option<Handle> {
    (!h.is_null()).then_some(Handle(h))
}

/// HTTPS GET, 200 only, body capped at `MAX_BODY`. Any failure → `None`.
fn get(host: &str, path: &str) -> Option<Vec<u8>> {
    // SAFETY: every pointer passed is valid for the call; handles are closed by `Handle`.
    unsafe {
        let ua = wide(concat!("HWAX/", env!("CARGO_PKG_VERSION")));
        let session = handle(WinHttpOpen(ua.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0))?;
        WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS);
        let conn = handle(WinHttpConnect(session.0, wide(host).as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let req = handle(WinHttpOpenRequest(conn.0, wide("GET").as_ptr(), wide(path).as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE))?;
        let accept = wide("Accept: application/vnd.github+json");
        if WinHttpSendRequest(req.0, accept.as_ptr(), u32::MAX, null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(req.0, null_mut()) == 0 {
            return None;
        }
        let (mut status, mut len) = (0u32, 4u32);
        let q = WinHttpQueryHeaders(req.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, null(), (&raw mut status).cast(), &mut len, null_mut());
        if q == 0 || status != 200 {
            return None;
        }
        let (mut out, mut buf) = (Vec::new(), [0u8; 8192]);
        loop {
            let mut n = 0;
            if WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n) == 0 {
                return None;
            }
            if n == 0 {
                return Some(out);
            }
            out.extend_from_slice(&buf[..n as usize]);
            if out.len() > MAX_BODY {
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_order_and_url_guard() {
        for (a, b, newer) in [("0.1.2", "0.1.1", true), ("0.10.0", "0.9.9", true), ("1.0", "0.9.9", true), ("v0.1.1", "0.1.1", false), ("0.1.0", "0.1.1", false), ("x", "0.1.1", false)] {
            assert_eq!(is_newer(a, b), newer, "{a} vs {b}");
        }
        assert!(release("v99.0.0", "https://evil.example/hwax/").is_none());
        assert_eq!(release("v99.0.0", "https://github.com/nonsonoAxel/hwax/releases/tag/v99.0.0").map(|r| r.version).as_deref(), Some("99.0.0"));
    }
}

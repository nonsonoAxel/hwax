//! Release check and one-click install through WinHTTP + BCrypt (no TLS/HTTP/hash crates). One background thread, asleep between checks.
use crate::shell::Waker;
use crate::tr::tr;
use crate::tray::wide;
use core::ffi::c_void;
use core::ptr::{null, null_mut};
use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts, INTERNET_DEFAULT_HTTPS_PORT,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE,
};
use windows_sys::Win32::Security::Cryptography::{
    BCryptCloseAlgorithmProvider, BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash, BCryptHashData,
    BCryptOpenAlgorithmProvider, BCRYPT_SHA256_ALGORITHM,
};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const API_PATH: &str = "/repos/nonsonoAxel/hwax/releases/latest";
const URL_PREFIX: &str = "https://github.com/nonsonoAxel/hwax/";
const ASSET_PREFIX: &str = "https://github.com/nonsonoAxel/hwax/releases/download/";
const EVERY: Duration = Duration::from_secs(24 * 3600);
/// Delays after failed checks (the network is often not up at logon); the last one repeats.
const RETRY: [Duration; 3] = [Duration::from_secs(300), Duration::from_secs(900), Duration::from_secs(3600)];
const TIMEOUT_MS: i32 = 10_000;
const MAX_BODY: usize = 1 << 20;
const MAX_DOWNLOAD: u64 = 256 << 20;
const INSTALL_ARGS: &str = "/SILENT /SUPPRESSMSGBOXES /NORESTART /LAUNCH";

#[derive(Clone)]
pub struct Asset {
    url: String,
    sha256: String,
}

pub struct Release {
    pub version: String,
    pub url: String,
    /// Present only when the release carries `HWAX-Setup-<version>.exe` with a SHA-256 digest.
    pub asset: Option<Asset>,
}

pub enum Install {
    Idle,
    /// Download percentage, once known.
    Busy(Option<u8>),
    Failed(String),
}

enum Msg {
    Release(Release),
    Progress(u8),
    Failed(String),
}

pub struct Updater {
    kick: Sender<bool>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    wake: Waker,
    quit: Waker,
    pub latest: Option<Release>,
    pub install: Install,
}

impl Updater {
    /// Checks now if `on`, then every 24 h while enabled (sooner after a failure, see `RETRY`); sleeps in `recv_timeout`, so no polling. Ends when dropped.
    pub fn spawn(on: bool, wake: Waker, quit: Waker) -> Updater {
        let (kick, kick_rx) = channel::<bool>();
        let (tx, rx) = channel();
        let (thread_tx, thread_wake) = (tx.clone(), wake.clone());
        let _ = std::thread::Builder::new().name("update-check".into()).spawn(move || {
            let (mut on, mut failures) = (on, 0usize);
            loop {
                if on {
                    match check() {
                        Ok(found) => {
                            failures = 0;
                            if let Some(r) = found {
                                if thread_tx.send(Msg::Release(r)).is_err() {
                                    return;
                                }
                                thread_wake();
                            }
                        }
                        Err(()) => failures = failures.saturating_add(1),
                    }
                }
                match kick_rx.recv_timeout(next_check(failures)) {
                    Ok(v) => (on, failures) = (v, 0),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        Updater { kick, tx, rx, wake, quit, latest: None, install: Install::Idle }
    }

    /// Enabling triggers an immediate check; disabling stops the periodic ones.
    pub fn enable(&self, on: bool) {
        let _ = self.kick.send(on);
    }

    pub fn poll(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Release(r) => self.latest = Some(r),
                Msg::Progress(p) => self.install = Install::Busy(Some(p)),
                Msg::Failed(e) => {
                    crate::diag::write("ERROR", &format!("update install: {e}"));
                    self.install = Install::Failed(e);
                }
            }
        }
    }

    /// Downloads, verifies and launches the installer in the background; the UI exits once the installer has started.
    pub fn install(&mut self) {
        let Some((asset, version)) = self.latest.as_ref().and_then(|r| Some((r.asset.clone()?, r.version.clone()))) else { return };
        if matches!(self.install, Install::Busy(_)) {
            return;
        }
        self.install = Install::Busy(None);
        let (tx, wake, quit) = (self.tx.clone(), self.wake.clone(), self.quit.clone());
        let spawned = std::thread::Builder::new().name("update-install".into()).spawn(move || {
            let progress = |p: u8| {
                let _ = tx.send(Msg::Progress(p));
                wake();
            };
            match download_and_launch(&asset, &version, progress) {
                Ok(()) => quit(),
                Err(e) => {
                    let _ = tx.send(Msg::Failed(e));
                    wake();
                }
            }
        });
        if spawned.is_err() {
            self.install = Install::Failed(tr().start_failed.into());
        }
    }
}

/// `ShellExecuteW` "open"; true once the shell accepted it (result > 32).
pub fn exec(file: &str, args: Option<&str>) -> bool {
    let args = args.map(wide);
    // SAFETY: NUL-terminated wide strings that outlive the call.
    let r = unsafe {
        ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(file).as_ptr(), args.as_ref().map_or(null(), |a| a.as_ptr()), null(), SW_SHOWNORMAL)
    };
    r as usize > 32
}

/// Opens a release page in the default browser; anything outside the project's GitHub URL is ignored.
pub fn open(url: &str) {
    if url.starts_with(URL_PREFIX) {
        exec(url, None);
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

/// The version goes into a file name, hence digits and dots only; URL, name and digest must all match the expected shape.
fn asset(release: &serde_json::Value, version: &str) -> Option<Asset> {
    if version.is_empty() || !version.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let name = format!("HWAX-Setup-{version}.exe");
    let a = release.get("assets")?.as_array()?.iter().find(|a| a.get("name").and_then(|n| n.as_str()) == Some(&name))?;
    let url = a.get("browser_download_url")?.as_str()?;
    let hex = a.get("digest")?.as_str()?.strip_prefix("sha256:")?;
    let ok = url.starts_with(ASSET_PREFIX) && url.ends_with(&format!("/{name}")) && hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit());
    ok.then(|| Asset { url: url.into(), sha256: hex.to_ascii_lowercase() })
}

fn release(tag: &str, url: &str, v: &serde_json::Value) -> Option<Release> {
    let version = tag.trim_start_matches('v');
    (url.starts_with(URL_PREFIX) && is_newer(version, env!("CARGO_PKG_VERSION"))).then(|| Release { version: version.into(), url: url.into(), asset: asset(v, version) })
}

fn next_check(failures: usize) -> Duration {
    failures.checked_sub(1).map_or(EVERY, |i| RETRY[i.min(RETRY.len() - 1)])
}

/// `Err` = no usable answer (retry soon); `Ok(None)` = answered, nothing newer.
fn latest(body: Option<Vec<u8>>) -> Result<Option<Release>, ()> {
    let v: serde_json::Value = serde_json::from_slice(&body.ok_or(())?).map_err(|_| ())?;
    let field = |k| v.get(k).and_then(serde_json::Value::as_str).ok_or(());
    Ok(release(field("tag_name")?, field("html_url")?, &v))
}

fn check() -> Result<Option<Release>, ()> {
    latest(get("api.github.com", API_PATH))
}

/// Hands `then` a file created here and removes it if `then` fails; a file that could not be created is not touched.
fn with_new_file(path: &Path, then: impl FnOnce(File) -> Result<(), String>) -> Result<(), String> {
    let f = File::options().write(true).create_new(true).open(path).map_err(|e| (tr().temp_file)(&e.to_string()))?;
    then(f).inspect_err(|_| {
        let _ = std::fs::remove_file(path);
    })
}

fn download_and_launch(asset: &Asset, version: &str, progress: impl Fn(u8)) -> Result<(), String> {
    let path = std::env::temp_dir().join(format!("HWAX-Setup-{version}.exe"));
    let _ = std::fs::remove_file(&path);
    with_new_file(&path, |mut f| {
        let (mut got, mut last) = (0u64, 255u8);
        let path_part = &asset.url["https://github.com".len()..];
        fetch("github.com", path_part, "Accept: application/octet-stream", |chunk, total| {
            got += chunk.len() as u64;
            if total > 0 && got * 100 / total != u64::from(last) {
                last = (got * 100 / total).min(100) as u8;
                progress(last);
            }
            got <= MAX_DOWNLOAD && f.write_all(chunk).is_ok()
        })
        .map_err(|e| (tr().download_failed)(e))?;
        drop(f);
        // Reopened with writers denied, hashed through this very handle and kept open until the installer has started: the verified bytes are the executed bytes.
        let mut f = File::options().read(true).share_mode(FILE_SHARE_READ).open(&path).map_err(|e| (tr().temp_file)(&e.to_string()))?;
        if sha256_hex(&mut f).as_deref() != Some(asset.sha256.as_str()) {
            return Err(tr().hash_failed.into());
        }
        if exec(&path.to_string_lossy(), Some(INSTALL_ARGS)) {
            Ok(())
        } else {
            Err(tr().not_launched.into())
        }
    })
}

pub(crate) fn sha256_hex(r: &mut impl Read) -> Option<String> {
    // SAFETY: handles are owned here and released on every path; buffers are valid for the lengths passed.
    unsafe {
        let (mut alg, mut hash) = (null_mut::<c_void>(), null_mut::<c_void>());
        if BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_SHA256_ALGORITHM, null(), 0) < 0 {
            return None;
        }
        let mut out = [0u8; 32];
        let done = (|| {
            if BCryptCreateHash(alg, &mut hash, null_mut(), 0, null(), 0, 0) < 0 {
                return None;
            }
            let mut buf = vec![0u8; 1 << 16];
            loop {
                let n = r.read(&mut buf).ok()?;
                if n == 0 {
                    break;
                }
                if BCryptHashData(hash, buf.as_ptr(), n as u32, 0) < 0 {
                    return None;
                }
            }
            (BCryptFinishHash(hash, out.as_mut_ptr(), 32, 0) >= 0).then_some(())
        })();
        if !hash.is_null() {
            BCryptDestroyHash(hash);
        }
        BCryptCloseAlgorithmProvider(alg, 0);
        done.map(|()| out.iter().map(|b| format!("{b:02x}")).collect())
    }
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

/// Small JSON GET: 200 only, body capped at `MAX_BODY`. Any failure → `None`.
pub(crate) fn get(host: &str, path: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    fetch(host, path, "Accept: application/vnd.github+json", |c, _| {
        out.extend_from_slice(c);
        out.len() <= MAX_BODY
    })
    .ok()?;
    Some(out)
}

/// HTTPS GET (WinHTTP follows https redirects itself), 200 only. `on(chunk, content_length_or_0)` returns false to abort.
pub(crate) fn fetch(host: &str, path: &str, accept: &str, mut on: impl FnMut(&[u8], u64) -> bool) -> Result<(), &'static str> {
    // SAFETY: every pointer passed is valid for the call; handles are closed by `Handle`.
    unsafe {
        let ua = wide(concat!("HWAX/", env!("CARGO_PKG_VERSION")));
        let session = handle(WinHttpOpen(ua.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0)).ok_or(tr().e_session)?;
        WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS);
        let conn = handle(WinHttpConnect(session.0, wide(host).as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0)).ok_or(tr().e_connect)?;
        let req = handle(WinHttpOpenRequest(conn.0, wide("GET").as_ptr(), wide(path).as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE)).ok_or(tr().e_request)?;
        let accept = wide(accept);
        if WinHttpSendRequest(req.0, accept.as_ptr(), u32::MAX, null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(req.0, null_mut()) == 0 {
            return Err(tr().e_unreachable);
        }
        let (mut status, mut len) = (0u32, 4u32);
        let q = WinHttpQueryHeaders(req.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, null(), (&raw mut status).cast(), &mut len, null_mut());
        if q == 0 || status != 200 {
            return Err(tr().e_http);
        }
        let (mut total, mut len) = (0u32, 4u32);
        let q = WinHttpQueryHeaders(req.0, WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER, null(), (&raw mut total).cast(), &mut len, null_mut());
        let total = if q == 0 { 0 } else { u64::from(total) };
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let mut n = 0;
            if WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n) == 0 {
                return Err(tr().e_read);
            }
            if n == 0 {
                return Ok(());
            }
            if !on(&buf[..n as usize], total) {
                return Err(tr().e_rejected);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_order_url_guard_and_asset_digest() {
        for (a, b, newer) in [("0.1.2", "0.1.1", true), ("0.10.0", "0.9.9", true), ("1.0", "0.9.9", true), ("v0.1.1", "0.1.1", false), ("0.1.0", "0.1.1", false), ("x", "0.1.1", false)] {
            assert_eq!(is_newer(a, b), newer, "{a} vs {b}");
        }
        let none = serde_json::Value::Null;
        assert!(release("v99.0.0", "https://evil.example/hwax/", &none).is_none());
        let page = "https://github.com/nonsonoAxel/hwax/releases/tag/v99.0.0";
        assert_eq!(release("v99.0.0", page, &none).map(|r| r.version).as_deref(), Some("99.0.0"));

        let hex = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
        let rel = |name: &str, url: &str, digest: &str| serde_json::json!({"assets": [{"name": name, "browser_download_url": url, "digest": digest}]});
        let ok = "https://github.com/nonsonoAxel/hwax/releases/download/v99.0.0/HWAX-Setup-99.0.0.exe";
        let a = asset(&rel("HWAX-Setup-99.0.0.exe", ok, &format!("sha256:{hex}")), "99.0.0").unwrap();
        assert_eq!((a.url.as_str(), a.sha256.as_str()), (ok, hex.to_lowercase().as_str()));
        for (name, url, digest) in [
            ("HWAX-Setup-99.0.0.exe", ok, "".to_string()),
            ("HWAX-Setup-99.0.0.exe", ok, "sha256:abcd".to_string()),
            ("HWAX-Setup-99.0.0.exe", ok, format!("md5:{hex}")),
            ("HWAX-Setup-99.0.0.exe", "https://evil.example/HWAX-Setup-99.0.0.exe", format!("sha256:{hex}")),
            ("other.exe", ok, format!("sha256:{hex}")),
        ] {
            assert!(asset(&rel(name, url, &digest), "99.0.0").is_none(), "{name} {url} {digest}");
        }
        assert!(asset(&rel("HWAX-Setup-..\\x.exe", ok, &format!("sha256:{hex}")), "..\\x").is_none());
    }

    #[test]
    fn failed_checks_retry_sooner_with_growing_delay() {
        let secs: Vec<u64> = (0..6).map(|n| next_check(n).as_secs()).collect();
        assert_eq!(secs, [86400, 300, 900, 3600, 3600, 3600]);
        assert!(latest(None).is_err());
        assert!(latest(Some(b"<html>".to_vec())).is_err());
        assert!(latest(Some(br#"{"message":"rate limit"}"#.to_vec())).is_err());
        let current = br#"{"tag_name":"v0.0.1","html_url":"https://github.com/nonsonoAxel/hwax/releases/tag/v0.0.1"}"#;
        assert!(matches!(latest(Some(current.to_vec())), Ok(None)));
    }

    #[test]
    fn failed_download_leaves_no_file_and_touches_no_other() {
        let path = std::env::temp_dir().join(format!("hwax-test-dl-{}.bin", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let partial = |mut f: File| {
            f.write_all(b"half").unwrap();
            Err("cut".to_string())
        };
        assert!(with_new_file(&path, partial).is_err());
        assert!(!path.exists());
        std::fs::write(&path, b"mine").unwrap();
        assert!(with_new_file(&path, |_| Ok(())).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"mine");
        std::fs::remove_file(&path).unwrap();
        assert!(with_new_file(&path, |_| Ok(())).is_ok() && path.exists());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn bcrypt_sha256_known_vector() {
        assert_eq!(sha256_hex(&mut &b"abc"[..]).as_deref(), Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
        assert_eq!(sha256_hex(&mut &b""[..]).as_deref(), Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"));
    }
}

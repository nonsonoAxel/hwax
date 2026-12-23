//! Install and uninstall PawnIO directly from HWAX Settings with explicit UAC elevation,
//! SHA-256 verification, and Authenticode signature validation via WinTrust.
use crate::shell::Waker;
use crate::tr::tr;
use crate::tray::wide;
use crate::update;
use core::mem::{size_of, zeroed};
use core::ptr::null_mut;
use std::fs::File;
use std::io::Write;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_CANCELLED, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE};
use windows_sys::Win32::Security::WinTrust::{
    WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
    WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY,
    WTD_UI_NONE,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, FILE_SHARE_READ};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows_sys::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

const UNINSTALL_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO";
const API_HOST: &str = "api.github.com";
const API_PATH: &str = "/repos/namazso/PawnIO.Setup/releases/latest";
const ASSET_NAME: &str = "PawnIO_setup.exe";
const ASSET_PREFIX: &str = "https://github.com/namazso/PawnIO.Setup/releases/download/";
const ASSET_SUFFIX: &str = "/PawnIO_setup.exe";
/// Common name on the certificate of every PawnIO.Setup release (2.0.0 to 2.2.0).
const PUBLISHER: &str = "namazso.eu";
const MAX_DOWNLOAD: u64 = 64 << 20;
const ERROR_SUCCESS_REBOOT_REQUIRED: u32 = 3010;
const MAX_REG_BYTES: u32 = 32 * 1024;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Asset {
    url: String,
    sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Install,
    Uninstall,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PawnIoOp {
    Idle,
    Busy(Action, Option<u8>),
    Done { action: Action, reboot: bool },
    Failed(String),
}

enum Msg {
    Progress(Action, u8),
    Done { action: Action, reboot: bool },
    Failed(String),
}

pub struct PawnIoMgr {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    wake: Waker,
    op: PawnIoOp,
}

impl PawnIoMgr {
    pub fn new(wake: Waker) -> Self {
        let (tx, rx) = channel();
        Self { tx, rx, wake, op: PawnIoOp::Idle }
    }

    pub fn op(&self) -> &PawnIoOp {
        &self.op
    }

    pub fn is_busy(&self) -> bool {
        matches!(self.op, PawnIoOp::Busy(..))
    }

    /// Drains worker messages. Returns `Some((action, reboot))` once on transition into `Done`.
    pub fn poll(&mut self) -> Option<(Action, bool)> {
        let mut completed = None;
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Progress(action, pct) => self.op = PawnIoOp::Busy(action, Some(pct)),
                Msg::Done { action, reboot } => {
                    self.op = PawnIoOp::Done { action, reboot };
                    completed = Some((action, reboot));
                }
                Msg::Failed(e) => {
                    crate::diag::write("ERROR", &format!("pawnio_mgr: {e}"));
                    self.op = PawnIoOp::Failed(e);
                }
            }
        }
        completed
    }

    pub fn start_install(&mut self) {
        if self.is_busy() {
            return;
        }
        self.op = PawnIoOp::Busy(Action::Install, None);
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        let spawned = std::thread::Builder::new().name("pawnio-install".into()).spawn(move || {
            let progress = |p: u8| {
                let _ = tx.send(Msg::Progress(Action::Install, p));
                wake();
            };
            let msg = match install_flow(progress) {
                Ok(reboot) => Msg::Done { action: Action::Install, reboot },
                Err(e) => Msg::Failed(e),
            };
            let _ = tx.send(msg);
            wake();
        });
        if spawned.is_err() {
            self.op = PawnIoOp::Failed(tr().start_failed.into());
        }
    }

    pub fn start_uninstall(&mut self) {
        if self.is_busy() {
            return;
        }
        self.op = PawnIoOp::Busy(Action::Uninstall, None);
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        let spawned = std::thread::Builder::new().name("pawnio-uninstall".into()).spawn(move || {
            let msg = match uninstall_flow() {
                Ok(reboot) => Msg::Done { action: Action::Uninstall, reboot },
                Err(e) => Msg::Failed(e),
            };
            let _ = tx.send(msg);
            wake();
        });
        if spawned.is_err() {
            self.op = PawnIoOp::Failed(tr().start_failed.into());
        }
    }
}

/// Reads `InstallLocation` from `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO`.
pub fn install_location() -> Option<PathBuf> {
    let key = wide(UNINSTALL_KEY);
    let val = wide("InstallLocation");
    let mut size = 0u32;
    // SAFETY: querying required buffer length with null output buffer.
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            null_mut(),
            &mut size,
        )
    };
    if rc != 0 || size == 0 || size > MAX_REG_BYTES {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    let mut actual = (buf.len() * 2) as u32;
    // SAFETY: `buf` is valid for `actual` bytes and NUL-terminated on success by `RRF_RT_REG_SZ`.
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut actual,
        )
    };
    if rc != 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = String::from_utf16(&buf[..len]).ok()?;
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed);
    path.is_absolute().then_some(path)
}

/// Returns true if PawnIO's registered `InstallLocation` contains `uninstall.exe` or `PawnIOLib.dll` as a normal file.
pub fn is_installed() -> bool {
    let Some(dir) = install_location() else { return false };
    let dir_ok = std::fs::symlink_metadata(&dir)
        .is_ok_and(|m| m.is_dir() && (m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) == 0);
    if !dir_ok {
        return false;
    }
    ["uninstall.exe", "PawnIOLib.dll"].iter().any(|name| {
        let p = dir.join(name);
        std::fs::symlink_metadata(&p)
            .is_ok_and(|m| m.is_file() && (m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) == 0)
    })
}

/// Common name of the signer, from the state left by a successful `WTD_STATEACTION_VERIFY`.
///
/// # Safety
/// `trust_data` must hold that state, not closed yet.
unsafe fn signer_name(trust_data: &WINTRUST_DATA) -> Option<String> {
    let prov = WTHelperProvDataFromStateData(trust_data.hWVTStateData);
    if prov.is_null() {
        return None;
    }
    let signer = WTHelperGetProvSignerFromChain(prov, 0, 0, 0);
    if signer.is_null() || (*signer).csCertChain == 0 || (*signer).pasCertChain.is_null() {
        return None;
    }
    let cert = (*(*signer).pasCertChain).pCert;
    let mut buf = [0u16; 256];
    let n = CertGetNameStringW(cert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, core::ptr::null(), buf.as_mut_ptr(), buf.len() as u32);
    // Length includes the NUL; 1 = no name.
    (n > 1).then(|| String::from_utf16_lossy(&buf[..n as usize - 1]))
}

/// Validates a PE file's Authenticode signature via `WinVerifyTrust` using cached chain data only; returns the signer.
pub fn verify_authenticode(path: &Path) -> Result<String, String> {
    let wpath = wide(&path.to_string_lossy());
    let mut file_info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: wpath.as_ptr(),
        hFile: null_mut(),
        pgKnownSubject: null_mut(),
    };
    let mut action_guid = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: zero-initialized WinTrust POD struct with valid pointers that outlive both calls.
    let mut trust_data: WINTRUST_DATA = unsafe { zeroed() };
    trust_data.cbStruct = size_of::<WINTRUST_DATA>() as u32;
    trust_data.dwUIChoice = WTD_UI_NONE;
    trust_data.fdwRevocationChecks = WTD_REVOKE_NONE;
    trust_data.dwUnionChoice = WTD_CHOICE_FILE;
    trust_data.Anonymous = WINTRUST_DATA_0 { pFile: &mut file_info };
    trust_data.dwStateAction = WTD_STATEACTION_VERIFY;
    trust_data.dwProvFlags = WTD_CACHE_ONLY_URL_RETRIEVAL;

    // SAFETY: `action_guid`, `trust_data`, `file_info`, and `wpath` remain valid through verify and close.
    let status = unsafe { WinVerifyTrust(INVALID_HANDLE_VALUE, &mut action_guid, (&raw mut trust_data).cast()) };
    // SAFETY: the state of a successful verify is still open.
    let signer = if status == 0 { unsafe { signer_name(&trust_data) } } else { None };
    trust_data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: always close the state handle created by WTD_STATEACTION_VERIFY.
    unsafe { WinVerifyTrust(INVALID_HANDLE_VALUE, &mut action_guid, (&raw mut trust_data).cast()) };

    signer.ok_or_else(|| tr().pawnio_unsigned.into())
}

/// The digest comes from the same place as the file: only the publisher ties the download to the PawnIO project.
fn check_publisher(signer: &str) -> Result<(), String> {
    if signer == PUBLISHER { Ok(()) } else { Err((tr().pawnio_publisher)(signer)) }
}

fn parse_asset(v: &serde_json::Value) -> Option<Asset> {
    let a = v
        .get("assets")?
        .as_array()?
        .iter()
        .find(|a| a.get("name").and_then(|n| n.as_str()) == Some(ASSET_NAME))?;
    let url = a.get("browser_download_url")?.as_str()?;
    let tag = url.strip_prefix(ASSET_PREFIX)?.strip_suffix(ASSET_SUFFIX)?;
    let safe_tag = !tag.is_empty()
        && tag != "."
        && !tag.contains("..")
        && tag.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'/' | b'\\' | b'?' | b'#' | b':'));
    if !safe_tag {
        return None;
    }
    let hex = a.get("digest")?.as_str()?.strip_prefix("sha256:")?;
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(Asset { url: url.into(), sha256: hex.to_ascii_lowercase() })
}

struct TempGuard(PathBuf);

impl Drop for TempGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn install_flow(progress: impl Fn(u8)) -> Result<bool, String> {
    let body = update::get(API_HOST, API_PATH).ok_or_else(|| tr().pawnio_release_unavailable.to_owned())?;
    let json: serde_json::Value =
        serde_json::from_slice(&body).map_err(|_| tr().pawnio_release_unavailable.to_owned())?;
    let asset = parse_asset(&json).ok_or_else(|| tr().pawnio_release_unavailable.to_owned())?;

    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("PawnIO_setup-{}-{counter}.exe", std::process::id()));
    let _guard = TempGuard(path.clone());
    let io = |e: std::io::Error| (tr().temp_file)(&e.to_string());
    {
        let mut f = File::options().write(true).create_new(true).open(&path).map_err(io)?;
        let (mut got, mut last) = (0u64, 255u8);
        let path_part = &asset.url["https://github.com".len()..];
        update::fetch("github.com", path_part, "Accept: application/octet-stream", |chunk, total| {
            got += chunk.len() as u64;
            if total > 0 && got * 100 / total != u64::from(last) {
                last = (got * 100 / total).min(100) as u8;
                progress(last);
            }
            got <= MAX_DOWNLOAD && f.write_all(chunk).is_ok()
        })
        .map_err(|e| (tr().download_failed)(e))?;
    }

    // Reopen with write sharing denied so verified bytes cannot be modified before launch.
    let mut f = File::options().read(true).share_mode(FILE_SHARE_READ).open(&path).map_err(io)?;
    if update::sha256_hex(&mut f).as_deref() != Some(asset.sha256.as_str()) {
        drop(f);
        return Err(tr().pawnio_hash_failed.into());
    }
    if let Err(e) = verify_authenticode(&path).and_then(|s| check_publisher(&s)) {
        drop(f);
        return Err(e);
    }
    let code = run_elevated_and_wait(&path, "-install -silent", f)?;
    map_exit_code(code)
}

fn uninstall_flow() -> Result<bool, String> {
    let dir = install_location().ok_or_else(|| tr().pawnio_not_found.to_owned())?;
    let dir_ok = std::fs::symlink_metadata(&dir)
        .is_ok_and(|m| m.is_dir() && (m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) == 0);
    if !dir_ok {
        return Err(tr().pawnio_not_found.into());
    }
    let path = dir.join("uninstall.exe");
    let meta = std::fs::symlink_metadata(&path).map_err(|_| tr().pawnio_not_found.to_owned())?;
    if !meta.is_file() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        return Err(tr().pawnio_not_found.into());
    }
    let f = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&path)
        .map_err(|e| (tr().temp_file)(&e.to_string()))?;
    if let Err(e) = verify_authenticode(&path) {
        drop(f);
        return Err(e);
    }
    let code = run_elevated_and_wait(&path, "-uninstall -silent", f)?;
    map_exit_code(code)
}

fn map_exit_code(code: u32) -> Result<bool, String> {
    match code {
        0 => Ok(false),
        ERROR_SUCCESS_REBOOT_REQUIRED => Ok(true),
        other => Err((tr().pawnio_exit_code)(other)),
    }
}

pub(crate) fn run_elevated_and_wait(path: &Path, args: &str, held_file: File) -> Result<u32, String> {
    let verb = wide("runas");
    let file = wide(&path.to_string_lossy());
    let params = wide(args);
    // SAFETY: zero-initialized POD struct; string buffers outlive `ShellExecuteExW`.
    let mut sei: SHELLEXECUTEINFOW = unsafe { zeroed() };
    sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
    sei.lpVerb = verb.as_ptr();
    sei.lpFile = file.as_ptr();
    sei.lpParameters = params.as_ptr();
    sei.nShow = SW_HIDE;

    // SAFETY: `sei` and all referenced wide strings are valid for the duration of the call.
    let ok = unsafe { ShellExecuteExW(&mut sei) };
    if ok == 0 {
        // SAFETY: immediate error query on the same thread after `ShellExecuteExW` returned 0.
        let err = unsafe { GetLastError() };
        drop(held_file);
        return if err == ERROR_CANCELLED {
            Err(tr().pawnio_uac_cancelled.into())
        } else {
            Err(format!("{} (OS {err})", std::io::Error::from_raw_os_error(err as i32)))
        };
    }
    // Release the share lock right after launch so installers/uninstallers can touch or remove the file.
    drop(held_file);
    let h_proc = sei.hProcess;
    if h_proc.is_null() {
        return Err(tr().not_launched.into());
    }
    // SAFETY: `h_proc` is a valid owned process handle returned by `ShellExecuteExW`.
    let mut exit_code = 0u32;
    let code_res = unsafe {
        WaitForSingleObject(h_proc, INFINITE);
        let rc = GetExitCodeProcess(h_proc, &mut exit_code);
        let err = if rc == 0 { Some(GetLastError()) } else { None };
        CloseHandle(h_proc);
        err
    };
    if let Some(err) = code_res {
        return Err(format!("{} (OS {err})", std::io::Error::from_raw_os_error(err as i32)));
    }
    Ok(exit_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_asset_validates_name_url_and_sha256() {
        let hex = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
        let rel = |name: &str, url: &str, digest: &str| {
            serde_json::json!({
                "assets": [{
                    "name": name,
                    "browser_download_url": url,
                    "digest": digest
                }]
            })
        };
        let ok_url = "https://github.com/namazso/PawnIO.Setup/releases/download/2.1.0/PawnIO_setup.exe";
        let asset = parse_asset(&rel("PawnIO_setup.exe", ok_url, &format!("sha256:{hex}"))).unwrap();
        assert_eq!(asset.url, ok_url);
        assert_eq!(asset.sha256, hex.to_ascii_lowercase());

        for (name, url, digest) in [
            ("other.exe", ok_url, format!("sha256:{hex}")),
            ("PawnIO_setup.exe", "https://evil.example/PawnIO_setup.exe", format!("sha256:{hex}")),
            (
                "PawnIO_setup.exe",
                "https://github.com/namazso/PawnIO.Setup/releases/download/../evil/PawnIO_setup.exe",
                format!("sha256:{hex}"),
            ),
            (
                "PawnIO_setup.exe",
                "https://github.com/namazso/PawnIO.Setup/releases/download/a/b/PawnIO_setup.exe",
                format!("sha256:{hex}"),
            ),
            (
                "PawnIO_setup.exe",
                "https://github.com/namazso/PawnIO.Setup/releases/download/2.1.0\\x/PawnIO_setup.exe",
                format!("sha256:{hex}"),
            ),
            (
                "PawnIO_setup.exe",
                "https://github.com/namazso/PawnIO.Setup/releases/download/2.1.0?x=1/PawnIO_setup.exe",
                format!("sha256:{hex}"),
            ),
            ("PawnIO_setup.exe", ok_url, String::new()),
            ("PawnIO_setup.exe", ok_url, "sha256:abcd".into()),
            ("PawnIO_setup.exe", ok_url, format!("md5:{hex}")),
            (
                "PawnIO_setup.exe",
                ok_url,
                "sha256:zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz".into(),
            ),
        ] {
            assert!(parse_asset(&rel(name, url, &digest)).is_none(), "{name} | {url} | {digest}");
        }
    }

    #[test]
    fn verify_authenticode_rejects_unsigned_temp_file() {
        let path = std::env::temp_dir().join(format!(
            "hwax-unsigned-test-{}-{}.exe",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _guard = TempGuard(path.clone());
        std::fs::write(&path, b"not a signed PE binary").unwrap();
        assert!(verify_authenticode(&path).is_err());
    }

    #[test]
    fn valid_signature_of_another_publisher_is_refused() {
        assert!(check_publisher(PUBLISHER).is_ok());
        for other in ["", "namazso.eu ", "NAMAZSO.EU", "namazso.eu.example"] {
            assert!(check_publisher(other).is_err(), "{other}");
        }
        // Embedded-signed by the OpenJS Foundation; preinstalled on CI runners and needed for the Stream Deck plugin.
        let node = Path::new(r"C:\Program Files\nodejs\node.exe");
        if !node.is_file() {
            eprintln!("skipping: {} not present on this machine", node.display());
            return;
        }
        let signer = verify_authenticode(node).unwrap();
        let err = check_publisher(&signer).unwrap_err();
        assert!(signer.contains("OpenJS") && err.contains(&signer), "{signer} | {err}");
    }

    #[test]
    fn verify_authenticode_accepts_signed_binary_while_read_locked() {
        // `WTD_CHOICE_FILE` validates embedded Authenticode signatures only:
        // - `C:\Program Files\PawnIO\uninstall.exe` is embedded-signed (`SignatureType = Authenticode`,
        //   namazso.eu) and returns `S_OK` (0x00000000) both alone and while locked with `FILE_SHARE_READ`.
        // - `C:\Windows\System32\notepad.exe` is catalog-signed (`SignatureType = Catalog`, Microsoft Windows),
        //   so `WinVerifyTrust` with `WTD_CHOICE_FILE` returns `TRUST_E_NOSIGNATURE` (0x800B0100) with or
        //   without `WTD_CACHE_ONLY_URL_RETRIEVAL`. PawnIO setup/uninstaller binaries are embedded-signed.
        let path = Path::new(r"C:\Program Files\PawnIO\uninstall.exe");
        if !path.is_file() {
            eprintln!("skipping: {} not present on this machine", path.display());
            return;
        }
        assert_eq!(verify_authenticode(path).as_deref(), Ok(PUBLISHER), "alone failed for {}", path.display());
        let _held = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(path)
            .unwrap_or_else(|e| panic!("failed to open {} with FILE_SHARE_READ: {e}", path.display()));
        assert!(verify_authenticode(path).is_ok(), "locked failed for {}", path.display());
    }
}

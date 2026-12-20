//! "Start / repair HWAX service": reads the service state without elevation, then, only on an explicit click,
//! starts it (`sc.exe start HWAX` from System32) or registers it (`hwax-daemon.exe --install-service` from the
//! HWAX folder in Program Files) through a UAC prompt. Fixed arguments only: nothing user-supplied reaches a
//! command line.
use crate::pawnio_mgr::run_elevated_and_wait;
use crate::shell::Waker;
use crate::tr::tr;
use crate::tray::wide;
use core::ffi::c_void;
use core::mem::zeroed;
use core::ptr::{null, null_mut};
use std::fs::File;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_SERVICE_DOES_NOT_EXIST};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatus, SC_MANAGER_CONNECT, SERVICE_QUERY_STATUS,
    SERVICE_RUNNING, SERVICE_STATUS, SERVICE_STOPPED,
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath};

/// Must match `hwax_daemon::service::NAME` (also used by the installer).
const SERVICE_NAME: &str = "HWAX";
const DAEMON_EXE: &str = "hwax-daemon.exe";
const ERROR_SERVICE_ALREADY_RUNNING: u32 = 1056;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SvcState {
    Missing,
    Stopped,
    Running,
    /// Start/stop/pause transitions and paused: nothing to fix from here.
    Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fix {
    Install,
    Start,
    /// Already running (or transitioning): only reconnect.
    None,
}

fn map_state(current: u32) -> SvcState {
    match current {
        SERVICE_STOPPED => SvcState::Stopped,
        SERVICE_RUNNING => SvcState::Running,
        _ => SvcState::Pending,
    }
}

fn fix_for(state: SvcState) -> Fix {
    match state {
        SvcState::Missing => Fix::Install,
        SvcState::Stopped => Fix::Start,
        SvcState::Running | SvcState::Pending => Fix::None,
    }
}

fn os_err(code: u32) -> String {
    format!("{} (OS {code})", std::io::Error::from_raw_os_error(code as i32))
}

/// Unelevated: `SC_MANAGER_CONNECT` + `SERVICE_QUERY_STATUS` are granted to interactive users.
fn query() -> Result<SvcState, u32> {
    let name = wide(SERVICE_NAME);
    // SAFETY: handles are checked for null and closed exactly once; `st` is a POD out-param.
    unsafe {
        let scm = OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT);
        if scm.is_null() {
            return Err(GetLastError());
        }
        let svc = OpenServiceW(scm, name.as_ptr(), SERVICE_QUERY_STATUS);
        let res = if svc.is_null() {
            match GetLastError() {
                ERROR_SERVICE_DOES_NOT_EXIST => Ok(SvcState::Missing),
                e => Err(e),
            }
        } else {
            let mut st: SERVICE_STATUS = zeroed();
            let r =
                if QueryServiceStatus(svc, &mut st) != 0 { Ok(map_state(st.dwCurrentState)) } else { Err(GetLastError()) };
            CloseServiceHandle(svc);
            r
        };
        CloseServiceHandle(scm);
        res
    }
}

fn system_dir() -> Option<PathBuf> {
    let mut buf = [0u16; 260];
    // SAFETY: `buf` is valid for `buf.len()` UTF-16 units.
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    (n > 0 && n < buf.len()).then(|| PathBuf::from(std::ffi::OsString::from_wide(&buf[..n])))
}

/// From the shell's known-folder database (HKLM), not the user-controlled `%ProgramFiles%` variable.
fn program_files() -> Option<PathBuf> {
    let mut p: *mut u16 = null_mut();
    // SAFETY: on success `p` is a NUL-terminated wide string owned by us until `CoTaskMemFree`.
    unsafe {
        if SHGetKnownFolderPath(&FOLDERID_ProgramFiles, 0, null_mut(), &mut p) < 0 {
            CoTaskMemFree(p as *const c_void);
            return None;
        }
        let len = (0..).take_while(|&i| *p.add(i) != 0).count();
        let dir = PathBuf::from(std::ffi::OsString::from_wide(core::slice::from_raw_parts(p, len)));
        CoTaskMemFree(p as *const c_void);
        Some(dir)
    }
}

/// `dir` is strictly below `root`, compared component-wise and case-insensitively, with no `.`/`..` tricks.
fn is_below(dir: &Path, root: &Path) -> bool {
    let norm = |p: &Path| -> Option<Vec<String>> {
        p.components()
            .map(|c| match c {
                Component::CurDir | Component::ParentDir => None,
                c => Some(c.as_os_str().to_string_lossy().to_lowercase()),
            })
            .collect()
    };
    match (norm(dir), norm(root)) {
        (Some(d), Some(r)) => root.is_absolute() && r.len() > 2 && d.len() > r.len() && d.starts_with(&r),
        _ => false,
    }
}

/// Opens `path` without following reparse points and denies writers/deleters while the handle lives,
/// so the checked file is the one that gets launched.
fn open_checked(path: &Path, missing: &str) -> Result<File, String> {
    let f = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|_| missing.to_owned())?;
    let meta = f.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(missing.to_owned());
    }
    Ok(f)
}

fn start_service() -> Result<(), String> {
    let sc = system_dir().ok_or("System32")?.join("sc.exe");
    let f = open_checked(&sc, "sc.exe")?;
    match run_elevated_and_wait(&sc, &format!("start {SERVICE_NAME}"), f)? {
        0 | ERROR_SERVICE_ALREADY_RUNNING => Ok(()),
        c => Err((tr().svc_exit_code)(c)),
    }
}

/// The daemon registers its own path as a LocalSystem service binary, so it must live in an admin-only folder:
/// only an HWAX folder under Program Files (where the installer puts it) is accepted.
fn install_service() -> Result<(), String> {
    let t = tr();
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or(t.svc_bad_location)?;
    let pf = program_files().ok_or(t.svc_bad_location)?;
    let dir_ok = std::fs::symlink_metadata(dir)
        .is_ok_and(|m| m.is_dir() && (m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) == 0);
    if !is_below(dir, &pf) || !dir_ok {
        return Err(t.svc_bad_location.into());
    }
    let daemon = dir.join(DAEMON_EXE);
    let f = open_checked(&daemon, t.svc_daemon_missing)?;
    match run_elevated_and_wait(&daemon, "--install-service", f)? {
        0 => Ok(()),
        c => Err((t.svc_exit_code)(c)),
    }
}

fn repair() -> Result<Fix, String> {
    let fix = fix_for(query().map_err(os_err)?);
    match fix {
        Fix::Start => start_service()?,
        Fix::Install => install_service()?,
        Fix::None => {}
    }
    Ok(fix)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepairOp {
    Idle,
    Busy,
    Done(Fix),
    Failed(String),
}

pub struct SvcRepair {
    tx: Sender<Result<Fix, String>>,
    rx: Receiver<Result<Fix, String>>,
    wake: Waker,
    op: RepairOp,
}

impl SvcRepair {
    pub fn new(wake: Waker) -> Self {
        let (tx, rx) = channel();
        Self { tx, rx, wake, op: RepairOp::Idle }
    }

    pub fn op(&self) -> &RepairOp {
        &self.op
    }

    /// Forgets a finished result (e.g. once connected again).
    pub fn reset(&mut self) {
        if self.op != RepairOp::Busy {
            self.op = RepairOp::Idle;
        }
    }

    /// True once when the worker finishes, successfully or not.
    pub fn poll(&mut self) -> bool {
        let Ok(r) = self.rx.try_recv() else { return false };
        self.op = match r {
            Ok(fix) => RepairOp::Done(fix),
            Err(e) => {
                crate::diag::write("ERROR", &format!("service repair: {e}"));
                RepairOp::Failed(e)
            }
        };
        true
    }

    /// Runs on a worker thread: the UAC prompt and the elevated process wait never block the UI.
    pub fn start(&mut self) {
        if self.op == RepairOp::Busy {
            return;
        }
        self.op = RepairOp::Busy;
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        let spawned = std::thread::Builder::new().name("svc-repair".into()).spawn(move || {
            let _ = tx.send(repair());
            wake();
        });
        if spawned.is_err() {
            self.op = RepairOp::Failed(tr().start_failed.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Services::{
        SERVICE_CONTINUE_PENDING, SERVICE_PAUSED, SERVICE_PAUSE_PENDING, SERVICE_START_PENDING, SERVICE_STOP_PENDING,
    };

    #[test]
    fn service_state_maps_to_fix() {
        assert_eq!(map_state(SERVICE_STOPPED), SvcState::Stopped);
        assert_eq!(map_state(SERVICE_RUNNING), SvcState::Running);
        let others =
            [SERVICE_START_PENDING, SERVICE_STOP_PENDING, SERVICE_CONTINUE_PENDING, SERVICE_PAUSE_PENDING, SERVICE_PAUSED, 99];
        for s in others {
            assert_eq!(map_state(s), SvcState::Pending, "{s}");
        }
        assert_eq!(fix_for(SvcState::Missing), Fix::Install);
        assert_eq!(fix_for(SvcState::Stopped), Fix::Start);
        assert_eq!(fix_for(SvcState::Running), Fix::None);
        assert_eq!(fix_for(SvcState::Pending), Fix::None);
    }

    #[test]
    fn install_only_below_program_files() {
        let pf = Path::new(r"C:\Program Files");
        assert!(is_below(Path::new(r"C:\Program Files\HWAX"), pf));
        assert!(is_below(Path::new(r"c:\program files\hwax"), pf));
        for bad in [
            r"C:\Program Files",
            r"C:\Program Files (x86)\HWAX",
            r"C:\Users\me\Downloads\HWAX",
            r"D:\Program Files\HWAX",
            r"C:\Program Files\..\Users\me",
            r"Program Files\HWAX",
        ] {
            assert!(!is_below(Path::new(bad), pf), "{bad}");
        }
        assert!(!is_below(Path::new(r"C:\HWAX"), Path::new(r"C:\")));
    }

    #[test]
    fn query_does_not_need_elevation() {
        // Works for any interactive user whether or not HWAX is installed on this machine.
        assert!(query().is_ok());
    }

    #[test]
    fn system_paths_resolve() {
        assert!(system_dir().is_some_and(|d| d.join("sc.exe").is_file()));
        assert!(program_files().is_some_and(|d| d.is_absolute()));
    }
}

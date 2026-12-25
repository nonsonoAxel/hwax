use hwax_protocol::DaemonSettings;
use std::fs;
use std::io::Write;
use crate::providers::wide;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, SetNamedSecurityInfoW, SDDL_REVISION_1,
    SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, IsWellKnownSid, WinBuiltinAdministratorsSid, WinLocalSystemSid,
    DACL_SECURITY_INFORMATION, OBJECT_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, UNPROTECTED_DACL_SECURITY_INFORMATION,
};
use windows_sys::Win32::Storage::FileSystem::{CreateDirectoryW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT};
use tracing::warn;

/// `%ProgramData%\HWAX`: logs and settings (written by the LocalSystem service).
pub fn data_dir() -> PathBuf {
    std::env::var_os("ProgramData").map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from).join("HWAX")
}

fn path() -> PathBuf {
    data_dir().join("settings.json")
}

pub fn load() -> DaemonSettings {
    let p = path();
    let Ok(text) = fs::read_to_string(&p) else { return DaemonSettings::default() };
    parse(&text).unwrap_or_else(|e| {
        warn!(error = %e, path = %p.display(), "settings file not readable: using defaults (external access and PawnIO on)");
        DaemonSettings::default()
    })
}

/// Notepad and PowerShell may save the file with a byte-order mark.
fn parse(text: &str) -> serde_json::Result<DaemonSettings> {
    serde_json::from_str(text.trim_start_matches('\u{feff}'))
}

/// On disk before the rename: after a power cut the settings are the old ones or the new ones, never an empty file.
fn write_synced(p: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut f = fs::File::create(p)?;
    f.write_all(data)?;
    f.sync_all()
}

static SAVE_DISABLED: AtomicBool = AtomicBool::new(false);

/// The service calls this when the data dir could not be locked down: LocalSystem must not write through a directory
/// that a standard user may control, so settings then only live in memory.
pub fn disable_save() {
    SAVE_DISABLED.store(true, Ordering::Relaxed);
}

pub fn save(s: &DaemonSettings) {
    if SAVE_DISABLED.load(Ordering::Relaxed) {
        warn!("settings kept in memory only (data directory not protected)");
        return;
    }
    let p = path();
    let tmp = p.with_extension("json.tmp");
    let res = fs::create_dir_all(data_dir())
        .and_then(|()| write_synced(&tmp, &serde_json::to_vec_pretty(s).unwrap_or_default()))
        .and_then(|()| fs::rename(&tmp, &p));
    if let Err(e) = res {
        warn!(error = %e, path = %p.display(), "settings not saved (kept in memory)");
    }
}

/// `O:BA` + protected DACL: SYSTEM/Administrators full, Users read. Inheriting from ProgramData would give Users
/// CreateFiles here, letting a standard user plant files or links that this LocalSystem service then writes through.
const DIR_SDDL: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FR;;;BU)";

/// Locks down the data dir, see `harden`.
pub fn harden_data_dir() -> std::io::Result<()> {
    harden_dir(&data_dir())
}

pub fn harden_dir(dir: &Path) -> std::io::Result<()> {
    harden(dir, DIR_SDDL, &admin_owned)
}

/// Owned by SYSTEM or Administrators. Any other owner can rewrite the ACL at will, whatever we set.
fn admin_owned(p: &Path) -> bool {
    let (path, mut owner, mut sd) = (wide(&p.to_string_lossy()), null_mut(), null_mut());
    // SAFETY: `owner` points into `sd`, which is freed only after the checks.
    unsafe {
        let rc = GetNamedSecurityInfoW(
            path.as_ptr(), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, &mut owner, null_mut(), null_mut(), null_mut(), &mut sd,
        );
        let ok = rc == 0
            && [WinLocalSystemSid, WinBuiltinAdministratorsSid].iter().any(|&k| IsWellKnownSid(owner, k) != 0);
        LocalFree(sd);
        ok
    }
}

fn is_link(m: &fs::Metadata) -> bool {
    m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

fn remove_any(p: &Path, m: &fs::Metadata) -> std::io::Result<()> {
    // `m.is_dir()` is false for junctions and directory symlinks, which still need remove_dir.
    match (is_link(m), m.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0) {
        (true, true) => fs::remove_dir(p),
        (false, true) => fs::remove_dir_all(p),
        _ => fs::remove_file(p),
    }
}

/// Creates `dir` with the ACL of `sddl` or applies it to the existing one. A link, a file or a dir that is not `trusted`
/// is replaced; inside an existing dir only trusted plain files survive, with the inherited DACL only.
/// The parent must not be writable by standard users beyond adding entries (ProgramData, Program Files).
fn harden(dir: &Path, sddl: &str, trusted: &dyn Fn(&Path) -> bool) -> std::io::Result<()> {
    let ours = |p: &Path, m: &fs::Metadata| !is_link(m) && m.is_dir() && trusted(p);
    if let Ok(m) = fs::symlink_metadata(dir) {
        if !ours(dir, &m) {
            remove_any(dir, &m)?;
        }
    }
    let sd = Sd::parse(sddl)?;
    // Born with its ACL: no moment in which a standard user could plant something or turn the empty dir into a junction.
    match sd.create_dir(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        r => return r,
    }
    if !ours(dir, &fs::symlink_metadata(dir)?) {
        return Err(std::io::Error::other("directory replaced by another user"));
    }
    sd.apply(dir, PROTECTED_DACL_SECURITY_INFORMATION)?;
    let inherit = Sd::parse("D:")?;
    for e in fs::read_dir(dir)? {
        let p = e?.path();
        let m = fs::symlink_metadata(&p)?;
        if is_link(&m) || m.is_dir() || !trusted(&p) {
            remove_any(&p, &m)?;
        } else {
            inherit.apply(&p, UNPROTECTED_DACL_SECURITY_INFORMATION)?;
        }
    }
    Ok(())
}

/// Security descriptor parsed from SDDL.
struct Sd(PSECURITY_DESCRIPTOR);

impl Drop for Sd {
    fn drop(&mut self) {
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe { LocalFree(self.0) };
    }
}

impl Sd {
    fn parse(sddl: &str) -> std::io::Result<Sd> {
        let mut sd = null_mut();
        // SAFETY: NUL-terminated input; `sd` is owned by the returned value.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(sddl).as_ptr(), SDDL_REVISION_1, &mut sd, null_mut())
        };
        if ok == 0 { Err(std::io::Error::last_os_error()) } else { Ok(Sd(sd)) }
    }

    fn create_dir(&self, dir: &Path) -> std::io::Result<()> {
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0,
            bInheritHandle: 0,
        };
        // SAFETY: `sa` and the path outlive the call.
        let ok = unsafe { CreateDirectoryW(wide(&dir.to_string_lossy()).as_ptr(), &sa) };
        if ok == 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
    }

    /// Applies the owner (if the SDDL names one) and DACL to `p`; SetNamedSecurityInfoW propagates inheritance to children.
    fn apply(&self, p: &Path, extra: OBJECT_SECURITY_INFORMATION) -> std::io::Result<()> {
        // SAFETY: owner/dacl point into the descriptor, alive for the whole call.
        let rc = unsafe {
            let (mut owner, mut dacl, mut present, mut dflt) = (null_mut(), null_mut(), 0, 0);
            GetSecurityDescriptorOwner(self.0, &mut owner, &mut dflt);
            GetSecurityDescriptorDacl(self.0, &mut present, &mut dacl, &mut dflt);
            let info = DACL_SECURITY_INFORMATION | extra | if owner.is_null() { 0 } else { OWNER_SECURITY_INFORMATION };
            SetNamedSecurityInfoW(wide(&p.to_string_lossy()).as_ptr(), SE_FILE_OBJECT, info, owner, null_mut(), dacl, null())
        };
        if rc == 0 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(rc as i32)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    /// DIR_SDDL without the owner change and with access for the test user: tests run unelevated.
    const SDDL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;OW)(A;OICI;FA;;;CO)(A;OICI;FA;;;BU)";

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hwax-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn names(dir: &Path) -> Vec<std::ffi::OsString> {
        fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name()).collect()
    }

    fn junction(link: &Path, target: &Path) {
        let out = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(link).arg(target).output().unwrap();
        assert!(out.status.success(), "{out:?}");
    }

    #[test]
    fn byte_order_mark_does_not_reset_settings() {
        let s = DaemonSettings { external_access: false, pawnio_enabled: false };
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(parse(&format!("\u{feff}{json}")).unwrap(), s);
        assert!(parse("").is_err());
    }

    #[test]
    fn harden_removes_planted_entries() {
        let dir = tmp("planted");
        let victim = tmp("planted-victim");
        fs::write(victim.join("keep"), b"x").unwrap();
        fs::create_dir_all(dir.join("planted")).unwrap();
        junction(&dir.join("link"), &victim);
        fs::write(dir.join("settings.json"), b"{}").unwrap();
        fs::write(dir.join("not-ours.json"), b"{}").unwrap();
        harden(&dir, SDDL, &|p| !p.ends_with("not-ours.json")).unwrap();
        assert_eq!(names(&dir), ["settings.json"]);
        assert_eq!(names(&victim), ["keep"]);
        fs::remove_dir_all(&dir).unwrap();
        fs::remove_dir_all(&victim).unwrap();
    }

    #[test]
    fn harden_replaces_untrusted_dir_and_junction() {
        let root = tmp("replaced");
        let (dir, victim) = (root.join("HWAX"), root.join("victim"));
        fs::create_dir_all(victim.join("sub")).unwrap();

        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("settings.json"), b"{}").unwrap();
        harden(&dir, SDDL, &|_| false).unwrap();
        assert!(names(&dir).is_empty(), "untrusted dir must be recreated empty");

        fs::remove_dir(&dir).unwrap();
        junction(&dir, &victim);
        harden(&dir, SDDL, &|_| true).unwrap();
        assert!(!is_link(&fs::symlink_metadata(&dir).unwrap()));
        assert!(victim.join("sub").is_dir(), "junction target must stay untouched");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn harden_fails_when_dir_cannot_be_replaced() {
        let dir = tmp("held");
        fs::write(dir.join("held"), b"x").unwrap();
        // Opened without FILE_SHARE_DELETE: the untrusted dir cannot be removed.
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(dir.join("held")).unwrap();
        assert!(harden(&dir, SDDL, &|_| false).is_err());
        drop(held);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn owner_check_accepts_only_admin_owned_paths() {
        let win = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        assert!(admin_owned(win.parent().unwrap().join("ProgramData").as_path()));
        // Owned by TrustedInstaller, i.e. neither SYSTEM nor Administrators.
        assert!(!admin_owned(&win.join("System32").join("ntdll.dll")));
        assert!(!admin_owned(&win.join("does-not-exist")));
    }

    #[test]
    fn nothing_is_written_once_saving_is_disabled() {
        disable_save();
        let before = fs::metadata(path()).and_then(|m| m.modified()).ok();
        save(&DaemonSettings { external_access: false, pawnio_enabled: false });
        assert_eq!(fs::metadata(path()).and_then(|m| m.modified()).ok(), before);
    }
}

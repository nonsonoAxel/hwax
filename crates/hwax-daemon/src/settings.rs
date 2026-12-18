use hwax_protocol::DaemonSettings;
use std::fs;
use crate::providers::wide;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, DACL_SECURITY_INFORMATION, OBJECT_SECURITY_INFORMATION,
    OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, UNPROTECTED_DACL_SECURITY_INFORMATION,
};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
use tracing::warn;

/// `%ProgramData%\HWAX`: logs and settings (written by the LocalSystem service).
pub fn data_dir() -> PathBuf {
    std::env::var_os("ProgramData").map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from).join("HWAX")
}

fn path() -> PathBuf {
    data_dir().join("settings.json")
}

pub fn load() -> DaemonSettings {
    fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save(s: &DaemonSettings) {
    let p = path();
    let tmp = p.with_extension("json.tmp");
    let res = fs::create_dir_all(data_dir())
        .and_then(|()| fs::write(&tmp, serde_json::to_vec_pretty(s).unwrap_or_default()))
        .and_then(|()| fs::rename(&tmp, &p));
    if let Err(e) = res {
        warn!(error = %e, path = %p.display(), "settings not saved (kept in memory)");
    }
}

/// `O:BA` + protected DACL: SYSTEM/Administrators full, Users read. Inheriting from ProgramData would give Users
/// CreateFiles here, letting a standard user plant files or links that this LocalSystem service then writes through.
const DIR_SDDL: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FR;;;BU)";

/// Locks down the data dir; anything already inside that is not a plain file is deleted, files get the inherited DACL only.
pub fn harden_data_dir() -> std::io::Result<()> {
    harden(&data_dir(), DIR_SDDL)
}

pub fn harden_dir(dir: &Path) -> std::io::Result<()> {
    harden(dir, DIR_SDDL)
}

fn is_link(m: &fs::Metadata) -> bool {
    m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

fn remove_any(p: &Path, m: &fs::Metadata) -> std::io::Result<()> {
    match (is_link(m), m.is_dir()) {
        (true, true) => fs::remove_dir(p),
        (false, true) => fs::remove_dir_all(p),
        _ => fs::remove_file(p),
    }
}

fn harden(dir: &Path, sddl: &str) -> std::io::Result<()> {
    if let Ok(m) = fs::symlink_metadata(dir) {
        if is_link(&m) || !m.is_dir() {
            remove_any(dir, &m)?;
        }
    }
    fs::create_dir_all(dir)?;
    if is_link(&fs::symlink_metadata(dir)?) {
        return Err(std::io::Error::other("data dir is a reparse point"));
    }
    set_sd(dir, sddl, PROTECTED_DACL_SECURITY_INFORMATION)?;
    for e in fs::read_dir(dir)? {
        let p = e?.path();
        let m = fs::symlink_metadata(&p)?;
        if is_link(&m) || m.is_dir() {
            remove_any(&p, &m)?;
        } else {
            set_sd(&p, "D:", UNPROTECTED_DACL_SECURITY_INFORMATION)?;
        }
    }
    Ok(())
}

/// Applies the owner (if the SDDL names one) and DACL of `sddl` to `p`; SetNamedSecurityInfoW propagates inheritance to children.
fn set_sd(p: &Path, sddl: &str, extra: OBJECT_SECURITY_INFORMATION) -> std::io::Result<()> {
    let mut sd = null_mut();
    let s = wide(sddl);
    // SAFETY: `sd` is allocated by the conversion and freed below; owner/dacl point into it while it lives.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(s.as_ptr(), SDDL_REVISION_1, &mut sd, null_mut()) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let (mut owner, mut dacl, mut present, mut dflt) = (null_mut(), null_mut(), 0, 0);
        GetSecurityDescriptorOwner(sd, &mut owner, &mut dflt);
        GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut dflt);
        let info = DACL_SECURITY_INFORMATION | extra | if owner.is_null() { 0 } else { OWNER_SECURITY_INFORMATION };
        let path = wide(&p.to_string_lossy());
        let rc = SetNamedSecurityInfoW(path.as_ptr(), SE_FILE_OBJECT, info, owner, null_mut(), dacl, null());
        LocalFree(sd);
        if rc == 0 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(rc as i32)) }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn harden_removes_planted_entries() {
        let dir = std::env::temp_dir().join(format!("hwax-harden-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("planted")).unwrap();
        std::fs::write(dir.join("settings.json"), b"{}").unwrap();
        // No owner change: tests run unelevated.
        super::harden(&dir, "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;OW)(A;OICI;FA;;;CO)(A;OICI;FA;;;BU)").unwrap();
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["settings.json"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

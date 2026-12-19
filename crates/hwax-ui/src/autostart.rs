//! "Start with Windows": value `HWAX` under `HKCU\…\Run` launching `"<exe>" --tray`. The Startup-folder shortcut that
//! installers before 0.3.2 created also counts as on, and is removed when the user turns the option off.
use std::path::PathBuf;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "HWAX";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn legacy_lnk() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Start Menu\Programs\Startup\HWAX.lnk"))
}

fn os_err(rc: u32) -> String {
    std::io::Error::from_raw_os_error(rc as i32).to_string()
}

pub fn enabled() -> bool {
    let (key, name) = (wide(RUN), wide(NAME));
    let rc = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, null_mut(), null_mut(), null_mut())
    };
    rc == 0 || legacy_lnk().is_some_and(|p| p.exists())
}

pub fn set(on: bool) -> Result<(), String> {
    let (key, name) = (wide(RUN), wide(NAME));
    if on {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let cmd = wide(&format!("\"{}\" --tray", exe.display()));
        let rc = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                cmd.as_ptr().cast(),
                (cmd.len() * 2) as u32,
            )
        };
        if rc != 0 {
            return Err(os_err(rc));
        }
        let _ = legacy_lnk().map(std::fs::remove_file);
        return Ok(());
    }
    let rc = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
    if rc != 0 && rc != ERROR_FILE_NOT_FOUND {
        return Err(os_err(rc));
    }
    match legacy_lnk().map(std::fs::remove_file) {
        Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "writes HKCU\\…\\Run; restores the previous state"]
    fn roundtrip() {
        let before = super::enabled();
        super::set(true).unwrap();
        assert!(super::enabled());
        super::set(false).unwrap();
        assert!(!super::enabled());
        super::set(before).unwrap();
    }
}

//! Start rtwm at sign-in through the per-user Run key.

use windows::core::{w, PCWSTR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};

const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const VALUE: PCWSTR = w!("rtwm");
/// The value used while the project was called winmgr. Removed on install,
/// on uninstall and when rtwm first runs, so the old exe is not started next
/// to the new one.
const LEGACY_VALUE: PCWSTR = w!("winmgr");

fn open() -> Result<HKEY, String> {
    let mut key = HKEY::default();
    unsafe {
        RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_SET_VALUE, &mut key)
            .ok()
            .map_err(|e| e.to_string())?;
    }
    Ok(key)
}

/// Register the current exe to run at sign-in. Returns the command stored.
pub fn install() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let command = format!("\"{}\" run", exe.display());
    let wide: Vec<u16> = command.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2) };
    let key = open()?;
    let result = unsafe {
        RegSetValueExW(key, VALUE, None, REG_SZ, Some(bytes))
            .ok()
            .map_err(|e| e.to_string())
    };
    unsafe {
        if result.is_ok() {
            let _ = RegDeleteValueW(key, LEGACY_VALUE);
        }
        let _ = RegCloseKey(key);
    }
    result.map(|_| command)
}

/// First start after the rename from winmgr: if winmgr was registered to run
/// at sign-in, register rtwm in its place, unless rtwm already is. Returns
/// the command stored, or `None` if there was no winmgr entry.
pub fn migrate_legacy() -> Result<Option<String>, String> {
    let mut key = HKEY::default();
    let (had_legacy, has_current) = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            None,
            KEY_QUERY_VALUE,
            &mut key,
        )
        .ok()
        .map_err(|e| e.to_string())?;
        let exists =
            |name: PCWSTR| RegQueryValueExW(key, name, None, None, None, None).is_ok();
        let found = (exists(LEGACY_VALUE), exists(VALUE));
        let _ = RegCloseKey(key);
        found
    };
    if !had_legacy {
        return Ok(None);
    }
    if has_current {
        // rtwm is registered already: only the old entry has to go.
        let key = open()?;
        let result = unsafe { RegDeleteValueW(key, LEGACY_VALUE) };
        unsafe {
            let _ = RegCloseKey(key);
        }
        result.ok().map_err(|e| e.to_string())?;
        return Ok(Some("already registered".into()));
    }
    install().map(Some)
}

pub fn uninstall() -> Result<(), String> {
    let key = open()?;
    let result = unsafe { RegDeleteValueW(key, VALUE) };
    unsafe {
        let _ = RegDeleteValueW(key, LEGACY_VALUE);
        let _ = RegCloseKey(key);
    }
    // Not being registered is fine.
    if result.is_ok() || result.0 == 2 {
        Ok(())
    } else {
        Err(result.ok().unwrap_err().to_string())
    }
}

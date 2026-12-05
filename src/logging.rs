//! Minimal logging: one line per event to stderr and to
//! `%LOCALAPPDATA%\winmgr\winmgr.log`.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

static FILE: Mutex<Option<File>> = Mutex::new(None);
const MAX_SIZE: u64 = 1024 * 1024;

pub fn path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("winmgr").join("winmgr.log")
}

/// Open the log file, starting over once it grows past 1 MB.
pub fn init() {
    let path = path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let too_big = std::fs::metadata(&path)
        .map(|m| m.len() > MAX_SIZE)
        .unwrap_or(false);
    let file = OpenOptions::new()
        .create(true)
        .append(!too_big)
        .write(true)
        .truncate(too_big)
        .open(&path)
        .ok();
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = file;
}

pub fn write(line: &str) {
    let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let text = format!("{stamp} {line}\n");
    let _ = std::io::stderr().write_all(text.as_bytes());
    if let Some(f) = FILE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        let _ = f.write_all(text.as_bytes());
    }
}

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => {
        $crate::logging::write(&format!($($arg)*))
    };
}

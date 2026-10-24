//! Log sink shared by the renderer, audio and player code.
//!
//! The host application decides where logs go via `RuffleSetLogPath`; until
//! then (or when the path is NULL) logging is silently disabled.

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

static LOG_PATH: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<PathBuf>> {
    LOG_PATH.get_or_init(|| Mutex::new(None))
}

pub fn set_log_path(path: Option<PathBuf>) {
    if let Ok(mut guard) = slot().lock() {
        *guard = path;
    }
}

pub fn log_paths() -> Vec<PathBuf> {
    match slot().lock() {
        Ok(guard) => guard.clone().into_iter().collect(),
        Err(_) => Vec::new(),
    }
}

pub fn log_line(line: &str) {
    for path in log_paths() {
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            let _ = writeln!(file, "{line}");
        }
    }
}

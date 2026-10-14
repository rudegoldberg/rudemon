//! Small helpers for reading /sys and /proc.

use std::fs;
use std::path::{Path, PathBuf};

/// Trimmed file contents, or None if unreadable or empty.
pub fn read_str(p: impl AsRef<Path>) -> Option<String> {
    let s = fs::read_to_string(p).ok()?;
    let t = s.trim();
    if t.is_empty() { None } else { Some(t.to_string()) }
}

pub fn read_i64(p: impl AsRef<Path>) -> Option<i64> {
    read_str(p)?.parse().ok()
}

pub fn read_u64(p: impl AsRef<Path>) -> Option<u64> {
    read_str(p)?.parse().ok()
}

/// Directory entries, sorted by path. Empty if the directory can't be read.
pub fn list_dir(p: impl AsRef<Path>) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = match fs::read_dir(p) {
        Ok(rd) => rd.flatten().map(|e| e.path()).collect(),
        Err(_) => Vec::new(),
    };
    v.sort();
    v
}

pub fn file_name(p: &Path) -> String {
    p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
}

/// True if the device's runtime PM says it is suspended (reading it would wake it).
pub fn is_suspended(dev: &Path) -> bool {
    read_str(dev.join("power/runtime_status")).as_deref() == Some("suspended")
}

/// DRM card device directories (`/sys/class/drm/cardN/device`), connectors excluded.
pub fn drm_cards() -> Vec<PathBuf> {
    list_dir("/sys/class/drm")
        .into_iter()
        .filter(|p| {
            let n = file_name(p);
            n.strip_prefix("card").is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit()))
        })
        .filter_map(|p| fs::canonicalize(p.join("device")).ok())
        .collect()
}

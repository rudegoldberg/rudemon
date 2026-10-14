//! ~/.config/rudetop/config.toml

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use toml_edit::{DocumentMut, value};

pub const REFRESH_MIN: u64 = 250;
pub const REFRESH_MAX: u64 = 5000;
pub const REFRESH_STEP: u64 = 250;

#[derive(Clone)]
pub struct SensorCfg {
    pub id: String,
    pub label: Option<String>,
    pub hidden: bool,
}

#[derive(Clone)]
pub struct DiskCfg {
    pub mount: String,
    pub label: String,
}

pub struct Config {
    pub refresh_ms: u64,
    pub theme: String,
    pub sensors: Vec<SensorCfg>,
    pub disks: Vec<DiskCfg>,
}

impl Default for Config {
    fn default() -> Self {
        Config { refresh_ms: 1000, theme: "btop".into(), sensors: Vec::new(), disks: Vec::new() }
    }
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

pub fn path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"));
    base.join("rudetop").join("config.toml")
}

pub fn clamp_refresh(ms: u64) -> u64 {
    ((ms + REFRESH_STEP / 2) / REFRESH_STEP * REFRESH_STEP).clamp(REFRESH_MIN, REFRESH_MAX)
}

fn read_doc() -> Result<Option<DocumentMut>, String> {
    let p = path();
    match fs::read_to_string(&p) {
        Ok(t) => t.parse::<DocumentMut>().map(Some).map_err(|e| format!("{}: {e}", p.display())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

pub fn load() -> Result<Config, String> {
    let mut cfg = Config::default();
    let Some(doc) = read_doc()? else { return Ok(cfg) };
    if let Some(v) = doc.get("refresh_ms").and_then(|i| i.as_integer()) {
        cfg.refresh_ms = clamp_refresh(v.max(0) as u64);
    }
    if let Some(v) = doc.get("theme").and_then(|i| i.as_str()) {
        cfg.theme = v.to_string();
    }
    if let Some(arr) = doc.get("sensor").and_then(|i| i.as_array_of_tables()) {
        for t in arr.iter() {
            let Some(id) = t.get("id").and_then(|i| i.as_str()) else { continue };
            cfg.sensors.push(SensorCfg {
                id: id.to_string(),
                label: t.get("label").and_then(|i| i.as_str()).map(String::from),
                hidden: t.get("hidden").and_then(|i| i.as_bool()).unwrap_or(false),
            });
        }
    }
    if let Some(arr) = doc.get("disk").and_then(|i| i.as_array_of_tables()) {
        for t in arr.iter() {
            let mount = t.get("mount").and_then(|i| i.as_str());
            let label = t.get("label").and_then(|i| i.as_str());
            if let (Some(mount), Some(label)) = (mount, label) {
                cfg.disks.push(DiskCfg { mount: mount.to_string(), label: label.to_string() });
            }
        }
    }
    Ok(cfg)
}

/// Write refresh_ms and theme, keeping everything else (comments included) as is.
pub fn save_settings(refresh_ms: u64, theme: &str) -> Result<(), String> {
    let p = path();
    let mut doc = read_doc()?.unwrap_or_default();
    doc["refresh_ms"] = value(refresh_ms as i64);
    doc["theme"] = value(theme);
    let err = |e: std::io::Error| format!("{}: {e}", p.display());
    if let Some(dir) = p.parent() {
        fs::create_dir_all(dir).map_err(err)?;
    }
    let tmp = p.with_extension("toml.tmp");
    fs::write(&tmp, doc.to_string()).map_err(err)?;
    fs::rename(&tmp, &p).map_err(err)
}

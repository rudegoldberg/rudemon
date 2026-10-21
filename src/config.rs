//! ~/.config/rudemon/config.toml

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};

pub const REFRESH_MIN: u64 = 250;
pub const REFRESH_MAX: u64 = 5000;
pub const REFRESH_STEP: u64 = 250;

#[derive(Clone)]
pub struct SensorCfg {
    pub id: String,
    pub label: Option<String>,
    pub hidden: bool,
}

/// A [[disk]] (id = mount) or [[net]] (id = iface) entry.
#[derive(Clone)]
pub struct RowCfg {
    pub id: String,
    pub label: Option<String>,
    pub hidden: bool,
}

/// `[header]`: facts the hardware doesn't report without root.
#[derive(Default)]
pub struct HeaderCfg {
    /// Replaces the detected DDR generation, e.g. "DDR3L".
    pub ram_type: Option<String>,
    /// `[header.gpu]`: PCI `vendor:device` (hex, e.g. "1002:6600") → display name.
    pub gpu: Vec<(String, String)>,
}

pub struct Config {
    pub refresh_ms: u64,
    pub theme: String,
    pub sensors: Vec<SensorCfg>,
    pub disks: Vec<RowCfg>,
    pub nets: Vec<RowCfg>,
    /// Box ids turned off in setup (see `ui::BOXES`).
    pub hidden_boxes: Vec<String>,
    pub header: HeaderCfg,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            refresh_ms: 1000,
            theme: "btop".into(),
            sensors: Vec::new(),
            disks: Vec::new(),
            nets: Vec::new(),
            hidden_boxes: Vec::new(),
            header: HeaderCfg::default(),
        }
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
    base.join("rudemon").join("config.toml")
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
    if let Some(arr) = doc.get("hidden_boxes").and_then(|i| i.as_array()) {
        cfg.hidden_boxes = arr.iter().filter_map(|v| v.as_str()).map(String::from).collect();
    }
    if let Some(h) = doc.get("header").and_then(|i| i.as_table_like()) {
        cfg.header.ram_type = h.get("ram_type").and_then(|i| i.as_str()).map(String::from);
        if let Some(g) = h.get("gpu").and_then(|i| i.as_table_like()) {
            cfg.header.gpu = g
                .iter()
                .filter_map(|(k, v)| Some((k.to_ascii_lowercase(), v.as_str()?.to_string())))
                .collect();
        }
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
    cfg.disks = rows(&doc, "disk", "mount");
    cfg.nets = rows(&doc, "net", "iface");
    Ok(cfg)
}

/// [[key]] entries identified by `field`.
fn rows(doc: &DocumentMut, key: &str, field: &str) -> Vec<RowCfg> {
    let Some(arr) = doc.get(key).and_then(|i| i.as_array_of_tables()) else { return Vec::new() };
    arr.iter()
        .filter_map(|t| {
            Some(RowCfg {
                id: t.get(field)?.as_str()?.to_string(),
                label: t.get("label").and_then(|i| i.as_str()).map(String::from),
                hidden: t.get("hidden").and_then(|i| i.as_bool()).unwrap_or(false),
            })
        })
        .collect()
}

/// Write refresh_ms and theme, keeping everything else (comments included) as is.
pub fn save_settings(refresh_ms: u64, theme: &str) -> Result<(), String> {
    let mut doc = read_doc()?.unwrap_or_default();
    doc["refresh_ms"] = value(refresh_ms as i64);
    doc["theme"] = value(theme);
    write_doc(&doc)
}

/// Write hidden_boxes (removed when empty), keeping everything else as is.
pub fn save_boxes(hidden: &[String]) -> Result<(), String> {
    let mut doc = read_doc()?.unwrap_or_default();
    if hidden.is_empty() {
        doc.remove("hidden_boxes");
    } else {
        doc["hidden_boxes"] = value(hidden.iter().map(String::as_str).collect::<toml_edit::Array>());
    }
    write_doc(&doc)
}

/// One [[sensor]], [[disk]] or [[net]] entry as the setup overlay wants it written.
pub struct SaveEntry {
    /// Sensor id, disk mount or interface.
    pub id: String,
    /// Values an existing entry may use for this item (a sensor's long and short form).
    pub aliases: Vec<String>,
    pub label: Option<String>,
    pub hidden: bool,
}

pub fn save_sensors(entries: &[SaveEntry]) -> Result<(), String> {
    save_list("sensor", "id", entries)
}

pub fn save_disks(entries: &[SaveEntry]) -> Result<(), String> {
    save_list("disk", "mount", entries)
}

pub fn save_nets(entries: &[SaveEntry]) -> Result<(), String> {
    save_list("net", "iface", entries)
}

/// Replace the [[key]] list, matching entries on `field`. Existing entries are reused (comments
/// above them move with them), and the block stays where it was relative to other tables.
fn save_list(key: &str, field: &str, entries: &[SaveEntry]) -> Result<(), String> {
    let mut doc = read_doc()?.unwrap_or_default();
    let old: Vec<Table> = doc
        .get(key)
        .and_then(|i| i.as_array_of_tables())
        .map(|a| a.iter().cloned().collect())
        .unwrap_or_default();
    let mut used = vec![false; old.len()];
    let mut tables = Vec::new();
    for e in entries {
        let found = (0..old.len()).find(|&j| {
            !used[j] && old[j].get(field).and_then(|v| v.as_str()).is_some_and(|id| e.aliases.iter().any(|a| a == id))
        });
        let mut t = match found {
            Some(j) => {
                used[j] = true;
                old[j].clone()
            }
            None => Table::new(),
        };
        if t.get(field).and_then(|v| v.as_str()) != Some(e.id.as_str()) {
            t[field] = value(e.id.as_str());
        }
        match &e.label {
            Some(l) if t.get("label").and_then(|v| v.as_str()) != Some(l.as_str()) => t["label"] = value(l.as_str()),
            Some(_) => {}
            None => {
                t.remove("label");
            }
        }
        if e.hidden {
            t["hidden"] = value(true);
        } else {
            t.remove("hidden");
        }
        tables.push(t);
    }

    // toml_edit writes tables in stored-position order, so renumber everything.
    enum Slot {
        Table(String),
        Aot(String, usize),
        List,
    }
    let mut order: Vec<(isize, Slot)> = Vec::new();
    for (k, item) in doc.as_table().iter() {
        match item {
            _ if k == key => {}
            Item::Table(t) => order.push((t.position().unwrap_or(isize::MAX), Slot::Table(k.to_string()))),
            Item::ArrayOfTables(a) => {
                for (i, t) in a.iter().enumerate() {
                    order.push((t.position().unwrap_or(isize::MAX), Slot::Aot(k.to_string(), i)));
                }
            }
            _ => {}
        }
    }
    let anchor = old.iter().filter_map(|t| t.position()).min().unwrap_or(isize::MAX);
    order.push((anchor, Slot::List));
    order.sort_by_key(|o| o.0);
    let mut pos = 1;
    for (_, slot) in &order {
        match slot {
            Slot::Table(k) => {
                if let Some(t) = doc.get_mut(k).and_then(|i| i.as_table_mut()) {
                    t.set_position(Some(pos));
                }
                pos += 1;
            }
            Slot::Aot(k, i) => {
                if let Some(t) = doc.get_mut(k).and_then(|i| i.as_array_of_tables_mut()).and_then(|a| a.get_mut(*i)) {
                    t.set_position(Some(pos));
                }
                pos += 1;
            }
            Slot::List => {
                for t in tables.iter_mut() {
                    t.set_position(Some(pos));
                    pos += 1;
                }
            }
        }
    }
    if tables.is_empty() {
        doc.remove(key);
    } else {
        let mut aot = ArrayOfTables::new();
        for t in tables {
            aot.push(t);
        }
        doc[key] = Item::ArrayOfTables(aot);
    }
    write_doc(&doc)
}

fn write_doc(doc: &DocumentMut) -> Result<(), String> {
    let p = path();
    let err = |e: std::io::Error| format!("{}: {e}", p.display());
    if let Some(dir) = p.parent() {
        fs::create_dir_all(dir).map_err(err)?;
    }
    let tmp = p.with_extension("toml.tmp");
    fs::write(&tmp, doc.to_string()).map_err(err)?;
    fs::rename(&tmp, &p).map_err(err)
}

//! hwmon and power_supply scanning with stable sensor IDs.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::sysfs::{file_name, is_suspended, list_dir, read_i64, read_str};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Temp,
    Fan,
    Power,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Temp => "temp",
            Kind::Fan => "fan",
            Kind::Power => "power",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Reading {
    Value(f64),
    /// Exists but can't be read right now.
    Unavailable,
    /// Runtime-suspended device, deliberately not read.
    Off,
}

enum Source {
    Hwmon { input: PathBuf, scale: f64, pm_dev: Option<PathBuf> },
    Battery { dir: PathBuf },
}

pub struct Sensor {
    /// Canonical (long) ID, e.g. `nvme@ABC123456789/temp1`.
    pub id: String,
    /// Short ID, `chip/sensor`, also accepted in config.
    pub short: String,
    pub kind: Kind,
    pub raw_label: Option<String>,
    /// Derived default label.
    pub label: String,
    /// Shown when there's no sensor config; lower sorts first.
    pub default_rank: Option<u8>,
    /// Temps only, °C.
    pub warn: f64,
    pub crit: f64,
    source: Source,
}

impl Sensor {
    pub fn matches(&self, id: &str) -> bool {
        id == self.id || id == self.short
    }

    pub fn read(&self) -> Reading {
        match &self.source {
            Source::Hwmon { input, scale, pm_dev } => {
                if pm_dev.as_deref().is_some_and(is_suspended) {
                    return Reading::Off;
                }
                match read_i64(input) {
                    Some(v) => Reading::Value(v as f64 * scale),
                    None => Reading::Unavailable,
                }
            }
            Source::Battery { dir } => battery_watts(dir).map_or(Reading::Unavailable, Reading::Value),
        }
    }
}

fn battery_watts(dir: &Path) -> Option<f64> {
    if let Some(p) = read_i64(dir.join("power_now")) {
        return Some((p as f64 / 1e6).abs());
    }
    let i = read_i64(dir.join("current_now"))? as f64;
    let v = read_i64(dir.join("voltage_now"))? as f64;
    Some((i * v / 1e12).abs())
}

struct Chip {
    name: String,
    dir: PathBuf,
    dev: Option<PathBuf>,
    /// Stable key for chips that always use the long form (serial, i2c address).
    stable: Option<String>,
    model: Option<String>,
}

/// Every temp, fan and power sensor on the machine, in hwmon order.
pub fn scan() -> Vec<Sensor> {
    let mut dirs: Vec<(u32, PathBuf)> = list_dir("/sys/class/hwmon")
        .into_iter()
        .filter_map(|p| Some((file_name(&p).strip_prefix("hwmon")?.parse().ok()?, p)))
        .collect();
    dirs.sort();

    let chips: Vec<Chip> = dirs
        .into_iter()
        .filter_map(|(_, dir)| {
            let name = read_str(dir.join("name"))?;
            let dev = fs::canonicalize(dir.join("device")).ok();
            let (stable, model) = identify(&name, dev.as_deref());
            Some(Chip { name, dir, dev, stable, model })
        })
        .collect();

    let mut counts: HashMap<&str, usize> = HashMap::new();
    for c in &chips {
        *counts.entry(c.name.as_str()).or_default() += 1;
    }
    let mut dimms: Vec<&str> = chips
        .iter()
        .filter(|c| c.name == "spd5118" || c.name == "jc42")
        .filter_map(|c| c.stable.as_deref())
        .collect();
    dimms.sort();

    let mut out = Vec::new();
    for c in &chips {
        let chip_id = if let Some(s) = &c.stable {
            format!("{}@{}", c.name, s)
        } else if counts[c.name.as_str()] > 1 {
            let dev_base = c.dev.as_deref().map(file_name).unwrap_or_else(|| file_name(&c.dir));
            format!("{}@{}", c.name, dev_base)
        } else {
            c.name.clone()
        };
        // Only PCI devices (dGPUs) get the runtime-suspend check.
        let pm_dev = c.dev.clone().filter(|d| is_pci(d));
        let files: Vec<String> = list_dir(&c.dir).iter().map(|p| file_name(p)).collect();
        let model = c.model.as_deref().map(model_short).unwrap_or_else(|| c.name.clone());
        let dimm = c.stable.as_deref().and_then(|s| dimms.iter().position(|d| *d == s)).map_or(0, |i| i + 1);

        for n in indices(&files, "temp", "_input") {
            let raw = read_str(c.dir.join(format!("temp{n}_label")));
            let rawd = raw.as_deref();
            let other = || rawd.map(String::from).unwrap_or_else(|| format!("temp{n}"));
            let (label, rank) = match c.name.as_str() {
                "k10temp" if rawd == Some("Tctl") => ("CPU".to_string(), Some(0)),
                "coretemp" if rawd.is_some_and(|r| r.starts_with("Package")) => ("CPU".to_string(), Some(0)),
                "amdgpu" | "radeon" | "nouveau" if rawd == Some("edge") || (rawd.is_none() && n == 1) => {
                    ("GPU".to_string(), Some(1))
                }
                "amdgpu" | "radeon" | "nouveau" => (format!("GPU {}", other()), None),
                "nvme" if rawd == Some("Composite") => (model.clone(), Some(2)),
                "nvme" => (format!("{model} {}", other()), None),
                "drivetemp" => (model.clone(), None),
                "spd5118" | "jc42" => (format!("DIMM {dimm}"), None),
                s if s.starts_with("it8") || s.starts_with("nct") || s.starts_with("f71") => {
                    (rawd.map(String::from).unwrap_or_else(|| format!("Board {n}")), None)
                }
                _ => (rawd.map(String::from).unwrap_or_else(|| format!("{} temp{n}", c.name)), None),
            };
            // NVMe reports an unset threshold as 65535 K (65261.85°C); treat that kind of value as absent.
            let milli = |f: &str| {
                read_i64(c.dir.join(format!("temp{n}_{f}"))).map(|v| v as f64 / 1000.0).filter(|v| *v < 200.0)
            };
            out.push(Sensor {
                id: format!("{chip_id}/temp{n}"),
                short: format!("{}/temp{n}", c.name),
                kind: Kind::Temp,
                raw_label: raw.clone(),
                label,
                default_rank: rank,
                warn: milli("max").unwrap_or(70.0),
                crit: milli("crit").unwrap_or(85.0),
                source: Source::Hwmon {
                    input: c.dir.join(format!("temp{n}_input")),
                    scale: 0.001,
                    pm_dev: pm_dev.clone(),
                },
            });
        }

        for n in indices(&files, "fan", "_input") {
            let raw = read_str(c.dir.join(format!("fan{n}_label")));
            out.push(Sensor {
                id: format!("{chip_id}/fan{n}"),
                short: format!("{}/fan{n}", c.name),
                kind: Kind::Fan,
                label: raw.clone().unwrap_or_else(|| format!("Fan {n}")),
                raw_label: raw,
                default_rank: Some(3),
                warn: 0.0,
                crit: 0.0,
                source: Source::Hwmon {
                    input: c.dir.join(format!("fan{n}_input")),
                    scale: 1.0,
                    pm_dev: pm_dev.clone(),
                },
            });
        }

        let mut power = indices(&files, "power", "_average");
        power.extend(indices(&files, "power", "_input"));
        power.sort();
        power.dedup();
        for n in power {
            let avg = c.dir.join(format!("power{n}_average"));
            let input = if avg.exists() { avg } else { c.dir.join(format!("power{n}_input")) };
            let raw = read_str(c.dir.join(format!("power{n}_label")));
            out.push(Sensor {
                id: format!("{chip_id}/power{n}"),
                short: format!("{}/power{n}", c.name),
                kind: Kind::Power,
                label: raw.clone().unwrap_or_else(|| "Power".to_string()),
                raw_label: raw,
                default_rank: Some(4),
                warn: 0.0,
                crit: 0.0,
                source: Source::Hwmon { input, scale: 1e-6, pm_dev: pm_dev.clone() },
            });
        }
    }

    for dir in list_dir("/sys/class/power_supply") {
        if read_str(dir.join("type")).as_deref() != Some("Battery") {
            continue;
        }
        let has_power = dir.join("power_now").exists()
            || (dir.join("current_now").exists() && dir.join("voltage_now").exists());
        if !has_power {
            continue;
        }
        let name = file_name(&dir);
        out.push(Sensor {
            id: format!("power_supply/{name}"),
            short: format!("power_supply/{name}"),
            kind: Kind::Power,
            raw_label: Some(name),
            label: "Battery".to_string(),
            default_rank: Some(4),
            warn: 0.0,
            crit: 0.0,
            source: Source::Battery { dir },
        });
    }
    out
}

/// Config IDs that refer to power readings (which are shown unless hidden).
pub fn is_power_id(id: &str) -> bool {
    id.starts_with("power_supply/") || id.rsplit('/').next().is_some_and(|s| s.starts_with("power"))
}

fn is_pci(dev: &Path) -> bool {
    let n = file_name(dev);
    n.len() == 12 && n.as_bytes()[4] == b':' && n.as_bytes()[7] == b':' && n.as_bytes()[10] == b'.'
}

fn indices(files: &[String], prefix: &str, suffix: &str) -> Vec<u32> {
    let mut v: Vec<u32> = files
        .iter()
        .filter_map(|f| f.strip_prefix(prefix)?.strip_suffix(suffix)?.parse().ok())
        .collect();
    v.sort();
    v
}

/// (stable key, model) for chips keyed by something other than probe order.
fn identify(name: &str, dev: Option<&Path>) -> (Option<String>, Option<String>) {
    let Some(dev) = dev else { return (None, None) };
    match name {
        "nvme" => (read_str(dev.join("serial")), read_str(dev.join("model"))),
        "drivetemp" => {
            let wwid = || read_str(dev.join("wwid")).map(|w| w.split_whitespace().collect::<Vec<_>>().join("_"));
            (ata_serial(dev).or_else(wwid), read_str(dev.join("model")))
        }
        "spd5118" | "jc42" => (file_name(dev).split_once('-').map(|(_, a)| a.to_string()), None),
        _ => (None, None),
    }
}

/// Serial of a SATA disk from its `/dev/disk/by-id/ata-<model>_<serial>` link.
fn ata_serial(scsi_dev: &Path) -> Option<String> {
    let blk = list_dir(scsi_dev.join("block")).into_iter().next().map(|p| file_name(&p))?;
    for link in list_dir("/dev/disk/by-id") {
        let name = file_name(&link);
        if !name.starts_with("ata-") || name.contains("-part") {
            continue;
        }
        if let Ok(target) = fs::read_link(&link)
            && file_name(&target) == blk
        {
            return name.rsplit('_').next().map(String::from);
        }
    }
    None
}

/// Disk model without vendor words and size: "WD_BLACK SN850X 1000GB" → "SN850X".
pub fn model_short(model: &str) -> String {
    const VENDOR: &[&str] = &[
        "WD_BLACK", "WD", "WDC", "Blue", "Black", "Green", "Red", "Samsung", "SAMSUNG", "SSD", "TOSHIBA",
        "KIOXIA", "Crucial", "Kingston", "INTEL", "Intel", "SK", "hynix", "Micron", "SanDisk", "Seagate", "ADATA",
        "Lexar", "Sabrent", "PNY", "HP", "Lenovo",
    ];
    let words: Vec<&str> = model
        .split_whitespace()
        .filter(|w| !is_size(w) && !VENDOR.contains(w))
        .collect();
    if words.is_empty() { model.trim().to_string() } else { words.join(" ") }
}

fn is_size(w: &str) -> bool {
    let u = w.to_ascii_uppercase();
    let num = u.trim_end_matches(['B', 'G', 'T']);
    num.len() < u.len() && !num.is_empty() && num.chars().all(|c| c.is_ascii_digit() || c == '.')
}

pub fn fmt_value(kind: Kind, r: Reading, precise: bool) -> String {
    match r {
        Reading::Off => "off".to_string(),
        Reading::Unavailable => "—".to_string(),
        Reading::Value(v) => match kind {
            Kind::Temp if precise => format!("{v:.1}°C"),
            Kind::Temp => format!("{v:.0}°C"),
            Kind::Fan => format!("{v:.0} rpm"),
            Kind::Power => format!("{v:.1} W"),
        },
    }
}

/// `rudemon --list`
pub fn print_list() {
    let sensors = scan();
    let mut rows: Vec<[String; 6]> = vec![[
        "ID".into(),
        "KIND".into(),
        "RAW LABEL".into(),
        "VALUE".into(),
        "DEFAULT LABEL".into(),
        "WARN/CRIT".into(),
    ]];
    for s in &sensors {
        let label = if s.default_rank.is_some() { format!("{} *", s.label) } else { s.label.clone() };
        let thr = if s.kind == Kind::Temp { format!("{:.0}/{:.0}", s.warn, s.crit) } else { String::new() };
        rows.push([
            s.id.clone(),
            s.kind.name().into(),
            s.raw_label.clone().unwrap_or_else(|| "-".into()),
            fmt_value(s.kind, s.read(), true),
            label,
            thr,
        ]);
    }
    let mut w = [0usize; 6];
    for r in &rows {
        for (i, c) in r.iter().enumerate() {
            w[i] = w[i].max(c.chars().count());
        }
    }
    for r in &rows {
        let mut line = String::new();
        for (i, c) in r.iter().enumerate() {
            let pad = w[i] - c.chars().count();
            line.push_str(c);
            line.push_str(&" ".repeat(pad + 2));
        }
        println!("{}", line.trim_end());
    }
    println!("\n* shown when the config has no [[sensor]] entries (power readings are always shown unless hidden)");
}

//! Static system info for the header box, read once at startup.

use std::collections::HashSet;
use std::fs;

use crate::sensors::model_short;
use crate::sysfs::{drm_cards, file_name, is_suspended, list_dir, read_str, read_u64};

const GIB: f64 = 1073741824.0;

pub struct Header {
    pub host: String,
    pub machine: Option<String>,
    pub bios: Option<String>,
    pub distro: String,
    pub kernel: String,
    /// CPU, GPU, RAM, disks.
    pub hw: Vec<String>,
}

pub fn read() -> Header {
    let host = read_str("/proc/sys/kernel/hostname").unwrap_or_else(|| "localhost".into());

    let dmi = |f: &str| read_str(format!("/sys/class/dmi/id/{f}")).filter(|v| !is_junk(v));
    let vendor = dmi("sys_vendor");
    let product_name = dmi("product_name");
    let lenovo = vendor.as_deref().is_some_and(|v| v.eq_ignore_ascii_case("lenovo"));
    let product = if lenovo { dmi("product_version") } else { product_name.clone() };
    let machine = match (&vendor, &product) {
        (Some(v), Some(p)) => Some(format!("{v} {p}")),
        (v, p) => v.clone().or(p.clone()),
    };
    let bios = dmi("bios_version").map(|b| strip_bios(&b, &[product_name, product]));

    let distro = fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string()))
        })
        .unwrap_or_else(|| "Linux".into());
    // "6.12.0-211.65.1.el10_2.x86_64" → "6.12.0-211.65.1.el10_2"
    let kernel = read_str("/proc/sys/kernel/osrelease").unwrap_or_default();
    let kernel = kernel.strip_suffix(&format!(".{}", std::env::consts::ARCH)).unwrap_or(&kernel).to_string();

    let (cpu, igpu) = cpu();
    let mut hw = vec![cpu];
    let (gpu, carveout) = gpu(igpu);
    hw.extend(gpu);
    hw.push(ram(carveout));
    hw.extend(disks());

    Header { host, machine, bios, distro, kernel, hw }
}

pub fn uptime() -> String {
    let s = read_str("/proc/uptime")
        .and_then(|u| u.split_whitespace().next()?.parse::<f64>().ok())
        .unwrap_or(0.0) as u64;
    let (d, h, m) = (s / 86400, s % 86400 / 3600, s % 3600 / 60);
    if d > 0 {
        format!("up {d}d {h}h")
    } else if h > 0 {
        format!("up {h}h {m}m")
    } else {
        format!("up {m}m")
    }
}

fn is_junk(v: &str) -> bool {
    const JUNK: &[&str] = &[
        "Default string",
        "To be filled by O.E.M.",
        "System Product Name",
        "System manufacturer",
        "System Version",
        "Not Applicable",
        "None",
    ];
    JUNK.contains(&v)
}

/// "Acme Mini PC 1.04" → "1.04"
fn strip_bios(b: &str, names: &[Option<String>]) -> String {
    for n in names.iter().flatten() {
        if let Some(r) = b.strip_prefix(n.as_str()) {
            let r = r.trim_start_matches([' ', '-', '_']).trim();
            if !r.is_empty() {
                return r.to_string();
            }
        }
    }
    b.to_string()
}

/// ("Ryzen 7 8845HS 8C/16T", Some("Radeon 780M")) — the second is the APU's GPU, if named.
fn cpu() -> (String, Option<String>) {
    let info = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let mut model = None;
    let mut threads = 0;
    let mut cores = HashSet::new();
    let mut phys = String::new();
    for line in info.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "processor" => threads += 1,
            "model name" if model.is_none() => model = Some(v.to_string()),
            "physical id" => phys = v.to_string(),
            "core id" => {
                cores.insert((phys.clone(), v.to_string()));
            }
            _ => {}
        }
    }
    let mut name = model.unwrap_or_else(|| "CPU".into());
    let mut igpu = None;
    for sep in [" w/ ", " with "] {
        if let Some(i) = name.find(sep) {
            let g = name[i + sep.len()..].trim();
            igpu = Some(clean_gpu(g));
            name.truncate(i);
            break;
        }
    }
    let name = name.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    let name = name.split(" CPU").next().unwrap_or("").split(" @ ").next().unwrap_or("");
    let name: Vec<&str> = name
        .split_whitespace()
        .filter(|w| !matches!(*w, "AMD" | "Intel" | "Core" | "Processor") && !w.ends_with("-Core"))
        .collect();
    let cores = if cores.is_empty() { threads } else { cores.len() };
    (format!("{} {cores}C/{threads}T", name.join(" ")), igpu)
}

/// "AMD Radeon 780M Graphics" → "Radeon 780M", but keep "Radeon Graphics" as is.
fn clean_gpu(g: &str) -> String {
    let g = g.trim();
    let g = g.strip_prefix("AMD ").unwrap_or(g);
    match g.strip_suffix(" Graphics") {
        Some(s) if s.split_whitespace().count() >= 2 => s.to_string(),
        _ => g.to_string(),
    }
}

/// (header GPU text, VRAM carve-out bytes to add to RAM). Every GPU, boot GPU first, joined
/// with " + ". `igpu` is the APU's GPU as named in the CPU string; its VRAM is the carve-out.
fn gpu(igpu: Option<String>) -> (Option<String>, u64) {
    let mut cards = drm_cards();
    cards.sort_by_key(|d| read_str(d.join("boot_vga")).as_deref() != Some("1"));
    let mut names = Vec::new();
    let mut vrams = Vec::new();
    for card in &cards {
        let id = |f: &str| read_str(card.join(f)).and_then(|v| u16::from_str_radix(v.trim_start_matches("0x"), 16).ok());
        let (Some(v), Some(d)) = (id("vendor"), id("device")) else { continue };
        let Some(name) = amdgpu_name(v, d, id("revision")).or_else(|| pci_name(v, d)) else { continue };
        // Reading memory info from a suspended dGPU would wake it.
        let vram = if is_suspended(card) { None } else { read_u64(card.join("mem_info_vram_total")) };
        names.push(match vram {
            Some(b) => format!("{name} {}", gib(b)),
            None => name.clone(),
        });
        vrams.push((name, vram));
    }
    let carveout = match &igpu {
        Some(g) => vrams
            .iter()
            .find(|(n, v)| n == g && v.is_some())
            .or_else(|| vrams.iter().find(|(_, v)| v.is_some()))
            .and_then(|(_, v)| *v)
            .unwrap_or(0),
        None => 0,
    };
    if names.is_empty() {
        names.extend(igpu);
    }
    ((!names.is_empty()).then(|| names.join(" + ")), carveout)
}

/// Marketing name from libdrm's amdgpu.ids, keyed by device and revision (AMD only).
fn amdgpu_name(vendor: u16, device: u16, revision: Option<u16>) -> Option<String> {
    if vendor != 0x1002 {
        return None;
    }
    let text = fs::read_to_string("/usr/share/libdrm/amdgpu.ids").ok()?;
    let key = (format!("{device:04X}"), format!("{:02X}", revision?));
    text.lines().filter(|l| !l.starts_with('#')).find_map(|l| {
        let mut f = l.splitn(3, ',').map(str::trim);
        let (d, r, name) = (f.next()?, f.next()?, f.next()?);
        (d.eq_ignore_ascii_case(&key.0) && r.eq_ignore_ascii_case(&key.1)).then(|| clean_gpu(name))
    })
}

/// Device name from pci.ids (no lspci, and nothing that could wake a suspended device).
fn pci_name(vendor: u16, device: u16) -> Option<String> {
    let text = fs::read_to_string("/usr/share/hwdata/pci.ids")
        .or_else(|_| fs::read_to_string("/usr/share/misc/pci.ids"))
        .ok()?;
    let v = format!("{vendor:04x}");
    let d = format!("{device:04x}");
    let mut in_vendor = false;
    for line in text.lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if !line.starts_with('\t') {
            if in_vendor {
                return None;
            }
            in_vendor = line.starts_with(&v) && line[4..].starts_with(' ');
            continue;
        }
        if in_vendor && !line.starts_with("\t\t") && line[1..].starts_with(&d) {
            let n = line[5..].trim();
            // "Mars [Radeon HD 8670A/8670M/8750M]" → the bracketed marketing name.
            if let (Some(a), Some(b)) = (n.rfind('['), n.rfind(']'))
                && a < b
            {
                return Some(n[a + 1..b].to_string());
            }
            // "Haswell-ULT Integrated Graphics Controller" → "Haswell-ULT iGPU"
            if let Some(s) = n.strip_suffix(" Integrated Graphics Controller") {
                return Some(format!("{s} iGPU"));
            }
            return Some(n.to_string());
        }
    }
    None
}

/// Installed RAM from online memory blocks plus the GPU carve-out, and DDR generation.
fn ram(carveout: u64) -> String {
    let block = read_str("/sys/devices/system/memory/block_size_bytes")
        .and_then(|b| u64::from_str_radix(&b, 16).ok())
        .unwrap_or(0);
    let online = list_dir("/sys/devices/system/memory")
        .iter()
        .filter(|p| file_name(p).starts_with("memory"))
        .filter(|p| read_str(p.join("online")).as_deref() == Some("1"))
        .count() as u64;
    let mut installed = block * online;
    if installed == 0 {
        installed = crate::usage::meminfo().0;
    }
    let names: Vec<String> = list_dir("/sys/class/hwmon").iter().filter_map(|p| read_str(p.join("name"))).collect();
    let ddr = if names.iter().any(|n| n == "spd5118") {
        " DDR5"
    } else if names.iter().any(|n| n == "jc42") {
        " DDR4"
    } else {
        ""
    };
    format!("{}{ddr}", gib(installed + carveout))
}

fn disks() -> Vec<String> {
    const SKIP: &[&str] = &["loop", "zram", "dm-", "md", "sr", "ram", "nbd", "fd"];
    let mut out = Vec::new();
    for p in list_dir("/sys/block") {
        let name = file_name(&p);
        if SKIP.iter().any(|s| name.starts_with(s)) || read_str(p.join("removable")).as_deref() == Some("1") {
            continue;
        }
        let bytes = read_u64(p.join("size")).unwrap_or(0) * 512;
        if bytes == 0 {
            continue;
        }
        let model = read_str(p.join("device/model")).unwrap_or(name);
        let size = if bytes as f64 >= 1e12 {
            format!("{:.0}T", bytes as f64 / 1e12)
        } else {
            format!("{:.0}G", bytes as f64 / 1e9)
        };
        out.push(format!("{} {size}", model_short(&model)));
    }
    out
}

fn gib(bytes: u64) -> String {
    format!("{:.0}G", bytes as f64 / GIB)
}

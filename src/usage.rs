//! CPU, GPU, memory and disk usage, sampled once per tick.

use std::collections::HashMap;
use std::ffi::CString;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use crate::config::DiskCfg;
use crate::sysfs::{drm_cards, file_name, is_suspended, list_dir, read_i64, read_str, read_u64};

pub enum Gpu {
    Off,
    On { busy: f64, vram_used: u64, vram_total: u64, sclk_mhz: Option<f64> },
}

/// A filesystem the row rule found. `label` is the default; config may rename, hide or reorder it.
pub struct Disk {
    pub mount: String,
    pub label: String,
    /// Block device name in /proc/diskstats (nvme0n1p6, dm-0, sdb).
    pub dev: String,
    pub fstype: String,
    pub used: u64,
    pub total: u64,
    pub pct: f64,
    /// Time the device was busy with I/O since the last sample, as % (iostat's %util).
    /// None until there are two samples.
    pub io_pct: Option<f64>,
    /// Read + write bytes per second since the last sample.
    pub io_bps: Option<f64>,
}

pub struct Usage {
    prev_cpu: Option<(u64, u64)>,
    freq_paths: Vec<PathBuf>,
    gpu_dev: Option<PathBuf>,
    sclk_path: Option<PathBuf>,
    /// Per device: (io_ticks ms, sectors read + written, when) at the last sample.
    prev_io: HashMap<String, (u64, u64, Instant)>,
    /// Config [[disk]] entries currently applied.
    pub disk_cfg: Vec<DiskCfg>,

    pub cpu_pct: f64,
    pub cpu_mhz: Option<f64>,
    pub load: [f64; 3],
    pub gpu: Option<Gpu>,
    pub mem_used: u64,
    pub mem_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    /// Every filesystem the row rule finds, shown or not.
    pub disks: Vec<Disk>,
}

impl Usage {
    pub fn new(disk_cfg: &[DiskCfg]) -> Usage {
        let freq_paths = list_dir("/sys/devices/system/cpu")
            .into_iter()
            .map(|p| p.join("cpufreq/scaling_cur_freq"))
            .filter(|p| p.exists())
            .collect();
        let gpu_dev = drm_cards().into_iter().find(|d| d.join("gpu_busy_percent").exists());
        let sclk_path = gpu_dev.as_ref().and_then(|d| {
            list_dir(d.join("hwmon")).into_iter().map(|h| h.join("freq1_input")).find(|p| p.exists())
        });
        Usage {
            prev_cpu: None,
            freq_paths,
            gpu_dev,
            sclk_path,
            prev_io: HashMap::new(),
            disk_cfg: disk_cfg.to_vec(),
            cpu_pct: 0.0,
            cpu_mhz: None,
            load: [0.0; 3],
            gpu: None,
            mem_used: 0,
            mem_total: installed_ram(),
            swap_used: 0,
            swap_total: 0,
            disks: Vec::new(),
        }
    }

    pub fn sample(&mut self) {
        if let Some((total, idle)) = cpu_stat() {
            if let Some((pt, pi)) = self.prev_cpu {
                let dt = total.saturating_sub(pt);
                let di = idle.saturating_sub(pi);
                if dt > 0 {
                    self.cpu_pct = 100.0 * dt.saturating_sub(di) as f64 / dt as f64;
                }
            }
            self.prev_cpu = Some((total, idle));
        }
        let khz: Vec<u64> = self.freq_paths.iter().filter_map(read_u64).collect();
        self.cpu_mhz = (!khz.is_empty()).then(|| khz.iter().sum::<u64>() as f64 / khz.len() as f64 / 1000.0);
        if let Some(l) = read_str("/proc/loadavg") {
            for (i, v) in l.split_whitespace().take(3).enumerate() {
                self.load[i] = v.parse().unwrap_or(0.0);
            }
        }

        self.gpu = self.gpu_dev.as_ref().map(|d| {
            if is_suspended(d) {
                return Gpu::Off;
            }
            match read_i64(d.join("gpu_busy_percent")) {
                Some(busy) => Gpu::On {
                    busy: busy as f64,
                    vram_used: read_u64(d.join("mem_info_vram_used")).unwrap_or(0),
                    vram_total: read_u64(d.join("mem_info_vram_total")).unwrap_or(0),
                    sclk_mhz: self.sclk_path.as_ref().and_then(read_u64).map(|hz| hz as f64 / 1e6),
                },
                None => Gpu::Off,
            }
        });

        // Total is installed RAM, so memory the kernel reserves counts as used.
        let (_, avail) = meminfo();
        self.mem_used = self.mem_total.saturating_sub(avail);
        let (st, su) = swaps();
        self.swap_total = st;
        self.swap_used = su;

        self.disks = disks();
        let now = Instant::now();
        let stats = diskstats();
        for d in &mut self.disks {
            let Some(&(ticks, sectors)) = stats.get(&d.dev) else { continue };
            if let Some(&(pt, ps, at)) = self.prev_io.get(&d.dev) {
                let secs = now.duration_since(at).as_secs_f64();
                if secs > 0.0 {
                    d.io_pct = Some((ticks.saturating_sub(pt) as f64 / 10.0 / secs).min(100.0));
                    d.io_bps = Some(sectors.saturating_sub(ps) as f64 * 512.0 / secs);
                }
            }
        }
        self.prev_io = stats.into_iter().map(|(dev, (t, s))| (dev, (t, s, now))).collect();
    }

    /// Disk rows with their labels: config order first (hidden ones dropped), then the rest.
    pub fn shown_disks(&self) -> Vec<(&Disk, String)> {
        let mut used = vec![false; self.disks.len()];
        let mut out = Vec::new();
        for c in &self.disk_cfg {
            let Some(i) = (0..self.disks.len()).find(|&i| !used[i] && self.disks[i].mount == c.mount) else { continue };
            used[i] = true;
            if !c.hidden {
                out.push((&self.disks[i], c.label.clone().unwrap_or_else(|| self.disks[i].label.clone())));
            }
        }
        for (i, d) in self.disks.iter().enumerate() {
            if !used[i] {
                out.push((d, d.label.clone()));
            }
        }
        out
    }
}

/// (total, idle) jiffies from the aggregate line of /proc/stat.
fn cpu_stat() -> Option<(u64, u64)> {
    let s = fs::read_to_string("/proc/stat").ok()?;
    let line = s.lines().next()?;
    let f: Vec<u64> = line.split_whitespace().skip(1).take(8).filter_map(|v| v.parse().ok()).collect();
    if f.len() < 5 {
        return None;
    }
    Some((f.iter().sum(), f[3] + f[4]))
}

/// (MemTotal, MemAvailable) in bytes.
/// Installed RAM from online memory blocks, which unlike MemTotal includes what the kernel
/// reserves. Falls back to MemTotal when the kernel has no memory block sysfs.
pub fn installed_ram() -> u64 {
    let block = read_str("/sys/devices/system/memory/block_size_bytes")
        .and_then(|b| u64::from_str_radix(&b, 16).ok())
        .unwrap_or(0);
    let online = list_dir("/sys/devices/system/memory")
        .iter()
        .filter(|p| file_name(p).starts_with("memory"))
        .filter(|p| read_str(p.join("online")).as_deref() == Some("1"))
        .count() as u64;
    match block * online {
        0 => meminfo().0,
        b => b,
    }
}

pub fn meminfo() -> (u64, u64) {
    let s = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let get = |key: &str| {
        s.lines()
            .find_map(|l| l.strip_prefix(key)?.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
            .unwrap_or(0)
            * 1024
    };
    (get("MemTotal:"), get("MemAvailable:"))
}

/// (total, used) swap in bytes.
fn swaps() -> (u64, u64) {
    let s = fs::read_to_string("/proc/swaps").unwrap_or_default();
    let mut total = 0;
    let mut used = 0;
    for l in s.lines().skip(1) {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() >= 4 {
            total += f[2].parse::<u64>().unwrap_or(0) * 1024;
            used += f[3].parse::<u64>().unwrap_or(0) * 1024;
        }
    }
    (total, used)
}

/// Per device: (io_ticks ms, sectors read + written) from /proc/diskstats.
fn diskstats() -> HashMap<String, (u64, u64)> {
    let s = fs::read_to_string("/proc/diskstats").unwrap_or_default();
    s.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let n = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok());
            Some((f.get(2)?.to_string(), (n(12)?, n(5)? + n(9)?)))
        })
        .collect()
}

const REAL_FS: &[&str] = &[
    "btrfs", "ext2", "ext3", "ext4", "xfs", "vfat", "exfat", "f2fs", "ntfs", "ntfs3", "fuseblk", "zfs", "bcachefs",
    "jfs",
];

/// One row per real filesystem (grouped by source device, shortest mountpoint wins).
fn disks() -> Vec<Disk> {
    let s = fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let mut found: Vec<(String, String, String)> = Vec::new(); // (source, mountpoint, fstype)
    for line in s.lines() {
        let Some((left, right)) = line.split_once(" - ") else { continue };
        let Some(mount) = left.split(' ').nth(4).map(unescape) else { continue };
        let mut r = right.split(' ');
        let (Some(fstype), Some(source)) = (r.next(), r.next()) else { continue };
        if !REAL_FS.contains(&fstype) || mount.starts_with("/boot") {
            continue;
        }
        match found.iter_mut().find(|(src, _, _)| src == source) {
            Some(entry) => {
                if mount.len() < entry.1.len() {
                    entry.1 = mount;
                }
            }
            None => found.push((source.to_string(), mount, fstype.to_string())),
        }
    }
    found
        .into_iter()
        .filter_map(|(source, mount, fstype)| {
            let (used, total, pct) = statvfs(&mount)?;
            let label = default_disk_label(&mount);
            // "/dev/mapper/vg-root" → "dm-0"
            let dev = fs::canonicalize(&source).map(|p| crate::sysfs::file_name(&p)).unwrap_or_default();
            Some(Disk { mount, label, dev, fstype, used, total, pct, io_pct: None, io_bps: None })
        })
        .collect()
}

fn default_disk_label(mount: &str) -> String {
    if mount == "/" { "/".into() } else { mount.rsplit('/').next().unwrap_or(mount).to_string() }
}

/// (used, size, df-style percent) for a mountpoint.
fn statvfs(path: &str) -> Option<(u64, u64, f64)> {
    let c = CString::new(path).ok()?;
    // SAFETY: zeroed statvfs is a valid out-parameter; c is a valid NUL-terminated string.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let f = st.f_frsize as u64;
    let total = st.f_blocks as u64 * f;
    let used = (st.f_blocks as u64).saturating_sub(st.f_bfree as u64) * f;
    let avail = st.f_bavail as u64 * f;
    let pct = if used + avail > 0 { 100.0 * used as f64 / (used + avail) as f64 } else { 0.0 };
    Some((used, total, pct))
}

/// mountinfo escapes spaces etc. as \040.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
            out.push((b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0'));
            i += 4;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

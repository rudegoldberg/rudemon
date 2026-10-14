//! btop theme files (`theme[key]="#hex"`), with btop's Default theme embedded.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use ratatui::style::Color;

use crate::config::home;
use crate::sysfs::file_name;

/// Theme setting that follows btop's current `color_theme`.
pub const FOLLOW_BTOP: &str = "btop";

/// btop's built-in Default theme (it isn't shipped as a file).
const DEFAULT_THEME: &str = r##"
theme[main_bg]="#00"
theme[main_fg]="#cc"
theme[title]="#ee"
theme[hi_fg]="#b54040"
theme[selected_bg]="#6a2f2f"
theme[selected_fg]="#ee"
theme[inactive_fg]="#40"
theme[meter_bg]="#40"
theme[cpu_box]="#556d59"
theme[mem_box]="#6c6c4b"
theme[net_box]="#5c588d"
theme[proc_box]="#805252"
theme[temp_start]="#4897d4"
theme[temp_mid]="#5474e8"
theme[temp_end]="#ff40b6"
theme[cpu_start]="#77ca9b"
theme[cpu_mid]="#cbc06c"
theme[cpu_end]="#dc4c4c"
theme[used_start]="#592b26"
theme[used_mid]="#d9626d"
theme[used_end]="#ff4769"
"##;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rgb(u8, u8, u8);

impl Rgb {
    fn color(self) -> Color {
        Color::Rgb(self.0, self.1, self.2)
    }
}

#[derive(Clone)]
pub struct Gradient {
    start: Rgb,
    mid: Option<Rgb>,
    end: Rgb,
}

impl Gradient {
    /// Color at position t in 0..=1.
    pub fn at(&self, t: f64) -> Color {
        let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
        let (a, b, u) = match self.mid {
            Some(m) if t < 0.5 => (self.start, m, t * 2.0),
            Some(m) => (m, self.end, (t - 0.5) * 2.0),
            None => (self.start, self.end, t),
        };
        let l = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * u).round() as u8;
        Color::Rgb(l(a.0, b.0), l(a.1, b.1), l(a.2, b.2))
    }
}

#[derive(Clone)]
pub struct Theme {
    /// What the config says ("btop", a name, or a path).
    pub setting: String,
    /// The theme actually loaded.
    pub name: String,
    pub bg: Option<Color>,
    pub fg: Color,
    pub title: Color,
    pub hi_fg: Color,
    pub selected_bg: Color,
    pub selected_fg: Color,
    pub inactive_fg: Color,
    pub meter_bg: Color,
    pub cpu_box: Color,
    pub mem_box: Color,
    pub net_box: Color,
    pub proc_box: Color,
    pub temp: Gradient,
    pub cpu: Gradient,
    pub used: Gradient,
}

type Map = HashMap<String, Option<Rgb>>;

fn parse(text: &str) -> Map {
    let mut m = HashMap::new();
    for line in text.lines() {
        let Some(rest) = line.trim().strip_prefix("theme[") else { continue };
        let Some((key, val)) = rest.split_once(']') else { continue };
        let Some(val) = val.trim_start().strip_prefix('=') else { continue };
        m.insert(key.trim().to_string(), parse_color(val.trim().trim_matches('"')));
    }
    m
}

/// "#rrggbb", "#gg" (grayscale) or "r g b" decimal. Empty means unset.
fn parse_color(v: &str) -> Option<Rgb> {
    let v = v.trim();
    if let Some(h) = v.strip_prefix('#') {
        let x = |r: std::ops::Range<usize>| h.get(r).and_then(|s| u8::from_str_radix(s, 16).ok());
        return match h.len() {
            2 => x(0..2).map(|g| Rgb(g, g, g)),
            6 => Some(Rgb(x(0..2)?, x(2..4)?, x(4..6)?)),
            _ => None,
        };
    }
    let p: Vec<u8> = v.split_whitespace().filter_map(|n| n.parse().ok()).collect();
    match p[..] {
        [r, g, b] => Some(Rgb(r, g, b)),
        [g] => Some(Rgb(g, g, g)),
        _ => None,
    }
}

fn build(setting: &str, name: &str, user: &Map) -> Theme {
    let def = parse(DEFAULT_THEME);
    // A key present but empty in the theme is "unset"; a missing key falls back to Default.
    let get = |k: &str| match user.get(k) {
        Some(v) => *v,
        None => def.get(k).copied().flatten(),
    };
    let must = |k: &str| get(k).or_else(|| def.get(k).copied().flatten()).unwrap_or(Rgb(204, 204, 204)).color();
    let grad = |p: &str| Gradient {
        start: get(&format!("{p}_start")).or_else(|| def[&format!("{p}_start")]).unwrap_or(Rgb(0, 0, 0)),
        mid: get(&format!("{p}_mid")),
        end: get(&format!("{p}_end")).or_else(|| def[&format!("{p}_end")]).unwrap_or(Rgb(255, 255, 255)),
    };
    Theme {
        setting: setting.to_string(),
        name: name.to_string(),
        bg: get("main_bg").map(Rgb::color),
        fg: must("main_fg"),
        title: must("title"),
        hi_fg: must("hi_fg"),
        selected_bg: must("selected_bg"),
        selected_fg: must("selected_fg"),
        inactive_fg: must("inactive_fg"),
        meter_bg: must("meter_bg"),
        cpu_box: must("cpu_box"),
        mem_box: must("mem_box"),
        net_box: must("net_box"),
        proc_box: must("proc_box"),
        temp: grad("temp"),
        cpu: grad("cpu"),
        used: grad("used"),
    }
}

fn dirs() -> [PathBuf; 2] {
    [home().join(".config/btop/themes"), PathBuf::from("/usr/share/btop/themes")]
}

/// (color_theme, theme_background) from btop.conf.
fn btop_conf() -> (Option<String>, bool) {
    let text = fs::read_to_string(home().join(".config/btop/btop.conf")).unwrap_or_default();
    let get = |k: &str| {
        text.lines().find_map(|l| {
            let (key, v) = l.split_once('=')?;
            (key.trim() == k).then(|| v.trim().trim_matches('"').to_string())
        })
    };
    (get("color_theme").filter(|v| !v.is_empty()), get("theme_background").as_deref() != Some("false"))
}

pub fn load(setting: &str) -> Theme {
    let (btop_theme, background) = btop_conf();
    let name = if setting == FOLLOW_BTOP { btop_theme.unwrap_or_else(|| "Default".into()) } else { setting.into() };
    let path = if name.contains('/') {
        Some(PathBuf::from(&name))
    } else {
        let stem = name.strip_suffix(".theme").unwrap_or(&name);
        dirs().into_iter().map(|d| d.join(format!("{stem}.theme"))).find(|p| p.exists())
    };
    let mut t = match path.and_then(|p| Some((fs::read_to_string(&p).ok()?, p))) {
        Some((text, p)) => {
            let n = file_name(&p);
            build(setting, n.strip_suffix(".theme").unwrap_or(&n), &parse(&text))
        }
        None => build(setting, "Default", &HashMap::new()),
    };
    if !background {
        t.bg = None;
    }
    t
}

/// Cycle order for `t`: follow btop, Default, then every theme file in the search path.
pub fn names() -> Vec<String> {
    let mut found: Vec<String> = dirs()
        .iter()
        .flat_map(|d| crate::sysfs::list_dir(d))
        .filter_map(|p| file_name(&p).strip_suffix(".theme").map(String::from))
        .collect();
    found.sort_by_key(|n| n.to_lowercase());
    found.dedup();
    let mut out = vec![FOLLOW_BTOP.to_string(), "Default".to_string()];
    out.extend(found.into_iter().filter(|n| n != "Default"));
    out
}

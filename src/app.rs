//! App state: what's shown, its history, and the settings keys change.

use std::collections::VecDeque;

use crate::config::{self, Config, SensorCfg};
use crate::header::{self, Header};
use crate::sensors::{self, Kind, Reading, Sensor, is_power_id};
use crate::theme::{self, Theme};
use crate::usage::Usage;

const HISTORY: usize = 512;

pub struct Row {
    pub sensor: usize,
    pub label: String,
    pub value: Reading,
    /// NaN where there was no reading.
    pub hist: VecDeque<f64>,
}

pub struct App {
    pub header: Header,
    pub uptime: String,
    pub sensors: Vec<Sensor>,
    pub temps: Vec<Row>,
    pub fans: Vec<Row>,
    pub power: Vec<Row>,
    pub usage: Usage,
    pub theme: Theme,
    pub refresh_ms: u64,
    /// Sparklines on (live) or off (--once).
    pub sparks: bool,
    /// Help overlay open.
    pub help: bool,
    /// Last save error, shown in the footer.
    pub status: Option<String>,
}

impl App {
    /// Scans everything and takes a first usage sample (CPU % needs a second one).
    pub fn new(cfg: &Config, sparks: bool) -> App {
        let sensors = sensors::scan();
        let (temps, fans, power) = select(&sensors, &cfg.sensors);
        let mut usage = Usage::new(&cfg.disks);
        usage.sample();
        App {
            header: header::read(),
            uptime: header::uptime(),
            sensors,
            temps,
            fans,
            power,
            usage,
            theme: theme::load(&cfg.theme),
            refresh_ms: cfg.refresh_ms,
            sparks,
            help: false,
            status: None,
        }
    }

    pub fn tick(&mut self) {
        self.usage.sample();
        self.uptime = header::uptime();
        for r in self.temps.iter_mut().chain(self.fans.iter_mut()).chain(self.power.iter_mut()) {
            r.value = self.sensors[r.sensor].read();
            if r.hist.len() == HISTORY {
                r.hist.pop_front();
            }
            r.hist.push_back(match r.value {
                Reading::Value(v) => v,
                _ => f64::NAN,
            });
        }
    }

    pub fn change_refresh(&mut self, delta: i64) {
        let v = (self.refresh_ms as i64 + delta).clamp(config::REFRESH_MIN as i64, config::REFRESH_MAX as i64) as u64;
        if v != self.refresh_ms {
            self.refresh_ms = v;
            self.save();
        }
    }

    pub fn next_theme(&mut self) {
        let names = theme::names();
        let i = names.iter().position(|n| *n == self.theme.setting).map_or(0, |i| (i + 1) % names.len());
        self.theme = theme::load(&names[i]);
        self.save();
    }

    fn save(&mut self) {
        self.status = config::save_settings(self.refresh_ms, &self.theme.setting).err();
    }
}

/// Config order first; defaults only when the config selects no temps/fans; power unless hidden.
fn select(sensors: &[Sensor], cfg: &[SensorCfg]) -> (Vec<Row>, Vec<Row>, Vec<Row>) {
    let mut used = vec![false; sensors.len()];
    let (mut temps, mut fans, mut power) = (Vec::new(), Vec::new(), Vec::new());
    let mut push = |i: usize, label: String| {
        let row = Row { sensor: i, label, value: Reading::Unavailable, hist: VecDeque::new() };
        match sensors[i].kind {
            Kind::Temp => temps.push(row),
            Kind::Fan => fans.push(row),
            Kind::Power => power.push(row),
        }
    };

    for c in cfg {
        let Some(i) = (0..sensors.len()).find(|&i| !used[i] && sensors[i].matches(&c.id)) else { continue };
        used[i] = true;
        if !c.hidden {
            push(i, c.label.clone().unwrap_or_else(|| sensors[i].label.clone()));
        }
    }

    if !cfg.iter().any(|c| !is_power_id(&c.id)) {
        let mut defaults: Vec<usize> = (0..sensors.len())
            .filter(|&i| !used[i] && sensors[i].kind != Kind::Power && sensors[i].default_rank.is_some())
            .collect();
        defaults.sort_by_key(|&i| sensors[i].default_rank);
        for i in defaults {
            used[i] = true;
            push(i, sensors[i].label.clone());
        }
    }

    for i in 0..sensors.len() {
        if !used[i] && sensors[i].kind == Kind::Power {
            push(i, sensors[i].label.clone());
        }
    }
    (temps, fans, power)
}

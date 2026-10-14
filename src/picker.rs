//! Sensor picker overlay: toggle, rename and reorder every sensor, saved to config.

use ratatui::crossterm::event::{KeyCode, KeyEvent};

use crate::app::Row;
use crate::config::{SaveEntry, SensorCfg};
use crate::sensors::{Kind, Reading, Sensor, is_power_id};

const MAX_LABEL: usize = 24;

pub struct Item {
    /// None for a configured sensor that isn't present (kept on save unless turned off).
    pub sensor: Option<usize>,
    pub id: String,
    pub on: bool,
    /// User label; None means the default.
    pub label: Option<String>,
    pub default: String,
    /// Has a [[sensor]] entry already.
    pub in_cfg: bool,
}

impl Item {
    pub fn shown_label(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.default)
    }
}

pub struct Picker {
    pub items: Vec<Item>,
    pub cursor: usize,
    /// Rename buffer while `r` is active.
    pub rename: Option<String>,
    /// Live value per sensor index, refreshed every tick while open.
    pub values: Vec<Reading>,
}

pub enum Action {
    None,
    Save,
    Cancel,
}

impl Picker {
    /// Shown sensors first (in display order), then missing configured ones, then the rest.
    pub fn new(sensors: &[Sensor], shown: &[&Row], cfg: &[SensorCfg]) -> Picker {
        let mut items = Vec::new();
        let mut seen = vec![false; sensors.len()];
        // A label written in config is kept even when it matches the default.
        let cfg_label = |s: &Sensor| cfg.iter().find(|c| s.matches(&c.id)).and_then(|c| c.label.clone());
        let in_cfg = |s: &Sensor| cfg.iter().any(|c| s.matches(&c.id));
        for r in shown {
            seen[r.sensor] = true;
            let s = &sensors[r.sensor];
            items.push(Item {
                sensor: Some(r.sensor),
                id: s.id.clone(),
                on: true,
                label: cfg_label(s).or_else(|| (r.label != s.label).then(|| r.label.clone())),
                default: s.label.clone(),
                in_cfg: in_cfg(s),
            });
        }
        for c in cfg {
            if !c.hidden && !sensors.iter().any(|s| s.matches(&c.id)) {
                items.push(Item {
                    sensor: None,
                    id: c.id.clone(),
                    on: true,
                    label: c.label.clone(),
                    default: c.id.clone(),
                    in_cfg: true,
                });
            }
        }
        for (i, s) in sensors.iter().enumerate() {
            if !seen[i] {
                items.push(Item {
                    sensor: Some(i),
                    id: s.id.clone(),
                    on: false,
                    label: cfg_label(s),
                    default: s.label.clone(),
                    in_cfg: in_cfg(s),
                });
            }
        }
        Picker { items, cursor: 0, rename: None, values: sensors.iter().map(Sensor::read).collect() }
    }

    pub fn key(&mut self, k: KeyEvent) -> Action {
        if let Some(buf) = &mut self.rename {
            match k.code {
                KeyCode::Enter => {
                    let l = buf.trim().to_string();
                    let it = &mut self.items[self.cursor];
                    it.label = (!l.is_empty()).then_some(l);
                    self.rename = None;
                }
                KeyCode::Esc => self.rename = None,
                KeyCode::Backspace => {
                    buf.pop();
                }
                KeyCode::Char(c) if buf.chars().count() < MAX_LABEL => buf.push(c),
                _ => {}
            }
            return Action::None;
        }
        let n = self.items.len();
        if n == 0 {
            return if k.code == KeyCode::Esc { Action::Cancel } else { Action::None };
        }
        let c = self.cursor;
        match k.code {
            KeyCode::Esc => return Action::Cancel,
            KeyCode::Enter => return Action::Save,
            KeyCode::Up | KeyCode::Char('k') => self.cursor = c.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.cursor = (c + 1).min(n - 1),
            KeyCode::PageUp => self.cursor = c.saturating_sub(10),
            KeyCode::PageDown => self.cursor = (c + 10).min(n - 1),
            KeyCode::Home | KeyCode::Char('g') => self.cursor = 0,
            KeyCode::End | KeyCode::Char('G') => self.cursor = n - 1,
            KeyCode::Char(' ') => self.items[c].on = !self.items[c].on,
            KeyCode::Char('K') if c > 0 => {
                self.items.swap(c, c - 1);
                self.cursor -= 1;
            }
            KeyCode::Char('J') if c + 1 < n => {
                self.items.swap(c, c + 1);
                self.cursor += 1;
            }
            KeyCode::Char('r') => self.rename = Some(self.items[c].shown_label().to_string()),
            _ => {}
        }
        Action::None
    }

    /// The [[sensor]] list to write, in order.
    pub fn entries(&self, sensors: &[Sensor]) -> Vec<SaveEntry> {
        let entry = |it: &Item, hidden: bool| {
            let aliases = match it.sensor {
                Some(i) => vec![sensors[i].id.clone(), sensors[i].short.clone()],
                None => vec![it.id.clone()],
            };
            SaveEntry { id: it.id.clone(), aliases, label: it.label.clone(), hidden }
        };
        let mut out = Vec::new();
        for it in &self.items {
            let power = match it.sensor {
                Some(i) => sensors[i].kind == Kind::Power,
                None => is_power_id(&it.id),
            };
            if it.on && power && it.label.is_none() && !it.in_cfg {
                // Power shows anyway; no entry needed.
            } else if it.on {
                out.push(entry(it, false));
            } else if it.sensor.is_some() && (power || it.label.is_some()) {
                // Power shows unless hidden; a renamed sensor keeps its label while off.
                out.push(entry(it, true));
            }
        }
        // With no temp/fan entries the defaults would come back; one hidden entry prevents that.
        if !out.iter().any(|e| !is_power_id(&e.id))
            && let Some(it) = self.items.iter().find(|it| it.sensor.is_some_and(|i| sensors[i].kind != Kind::Power))
        {
            out.push(SaveEntry { label: None, ..entry(it, true) });
        }
        out
    }
}

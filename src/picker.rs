//! Setup overlay: sensors, disks and net tabs, each a list to toggle, rename and reorder, plus
//! a boxes tab to toggle; saved to config together.

use ratatui::crossterm::event::{KeyCode, KeyEvent};

use crate::app::Row;
use crate::config::{RowCfg, SaveEntry, SensorCfg};
use crate::sensors::{Kind, Reading, Sensor, is_power_id};
use crate::usage::{Disk, Net};

const MAX_LABEL: usize = 24;

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Sensors,
    Disks,
    Net,
    Boxes,
}

pub struct Setup {
    pub tab: Tab,
    pub sensors: Picker,
    pub disks: Picker,
    pub nets: Picker,
    /// One item per box in `ui::BOXES` order; only toggled, never renamed or moved.
    pub boxes: Picker,
    /// Live value per sensor index, refreshed every tick while open.
    pub values: Vec<Reading>,
}

impl Setup {
    pub fn new(
        sensors: &[Sensor],
        shown: &[&Row],
        cfg: &[SensorCfg],
        disks: &[Disk],
        disk_cfg: &[RowCfg],
        nets: &[Net],
        net_cfg: &[RowCfg],
        hidden_boxes: &[String],
    ) -> Setup {
        let boxes = crate::ui::BOXES
            .iter()
            .enumerate()
            .map(|(i, (id, name))| Item {
                src: Some(i),
                id: id.to_string(),
                on: !hidden_boxes.iter().any(|h| h == id),
                label: None,
                default: name.to_string(),
                in_cfg: false,
            })
            .collect();
        Setup {
            tab: Tab::Sensors,
            sensors: Picker::new(sensors, shown, cfg),
            disks: Picker::for_rows(disks.iter().map(|d| (&d.mount, &d.label)), disk_cfg),
            nets: Picker::for_rows(nets.iter().map(|n| (&n.iface, &n.iface)), net_cfg),
            boxes: Picker { items: boxes, cursor: 0, rename: None },
            values: sensors.iter().map(Sensor::read).collect(),
        }
    }

    pub fn list(&self) -> &Picker {
        match self.tab {
            Tab::Sensors => &self.sensors,
            Tab::Disks => &self.disks,
            Tab::Net => &self.nets,
            Tab::Boxes => &self.boxes,
        }
    }

    /// Box ids turned off, for config.
    pub fn hidden_boxes(&self) -> Vec<String> {
        self.boxes.items.iter().filter(|it| !it.on).map(|it| it.id.clone()).collect()
    }

    pub fn renaming(&self) -> bool {
        self.list().rename.is_some()
    }

    pub fn key(&mut self, k: KeyEvent) -> Action {
        if !self.renaming() {
            const ORDER: [Tab; 4] = [Tab::Sensors, Tab::Disks, Tab::Net, Tab::Boxes];
            let i = ORDER.iter().position(|&t| t == self.tab).unwrap_or(0);
            let next = match k.code {
                KeyCode::Tab => Some(ORDER[(i + 1) % ORDER.len()]),
                KeyCode::BackTab => Some(ORDER[(i + ORDER.len() - 1) % ORDER.len()]),
                _ => None,
            };
            if let Some(t) = next {
                self.tab = t;
                return Action::None;
            }
        }
        match self.tab {
            Tab::Sensors => self.sensors.key(k),
            Tab::Disks => self.disks.key(k),
            Tab::Net => self.nets.key(k),
            // Boxes keep their fixed names and order.
            Tab::Boxes if matches!(k.code, KeyCode::Char('r' | 'J' | 'K')) => Action::None,
            Tab::Boxes => self.boxes.key(k),
        }
    }
}

pub struct Item {
    /// Index into the sensor or disk list; None for a configured one that isn't present
    /// (kept on save unless turned off).
    pub src: Option<usize>,
    pub id: String,
    pub on: bool,
    /// User label; None means the default.
    pub label: Option<String>,
    pub default: String,
    /// Has a config entry already.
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
                src: Some(r.sensor),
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
                    src: None,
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
                    src: Some(i),
                    id: s.id.clone(),
                    on: false,
                    label: cfg_label(s),
                    default: s.label.clone(),
                    in_cfg: in_cfg(s),
                });
            }
        }
        Picker { items, cursor: 0, rename: None }
    }

    /// Disk or net rows as (id, default label). Config order first (hidden ones off, missing
    /// ones marked), then rows with no entry.
    pub fn for_rows<'a>(rows: impl Iterator<Item = (&'a String, &'a String)>, cfg: &[RowCfg]) -> Picker {
        let rows: Vec<_> = rows.collect();
        let mut items = Vec::new();
        let mut seen = vec![false; rows.len()];
        for c in cfg {
            match (0..rows.len()).find(|&i| !seen[i] && *rows[i].0 == c.id) {
                Some(i) => {
                    seen[i] = true;
                    items.push(Item {
                        src: Some(i),
                        id: c.id.clone(),
                        on: !c.hidden,
                        label: c.label.clone(),
                        default: rows[i].1.clone(),
                        in_cfg: true,
                    });
                }
                None if !c.hidden => items.push(Item {
                    src: None,
                    id: c.id.clone(),
                    on: true,
                    label: c.label.clone(),
                    default: c.id.clone(),
                    in_cfg: true,
                }),
                None => {}
            }
        }
        for (i, (id, default)) in rows.iter().enumerate() {
            if !seen[i] {
                items.push(Item {
                    src: Some(i),
                    id: id.to_string(),
                    on: true,
                    label: None,
                    default: default.to_string(),
                    in_cfg: false,
                });
            }
        }
        Picker { items, cursor: 0, rename: None }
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
            let aliases = match it.src {
                Some(i) => vec![sensors[i].id.clone(), sensors[i].short.clone()],
                None => vec![it.id.clone()],
            };
            SaveEntry { id: it.id.clone(), aliases, label: it.label.clone(), hidden }
        };
        let mut out = Vec::new();
        for it in &self.items {
            let power = match it.src {
                Some(i) => sensors[i].kind == Kind::Power,
                None => is_power_id(&it.id),
            };
            if it.on && power && it.label.is_none() && !it.in_cfg {
                // Power shows anyway; no entry needed.
            } else if it.on {
                out.push(entry(it, false));
            } else if it.src.is_some() && (power || it.label.is_some()) {
                // Power shows unless hidden; a renamed sensor keeps its label while off.
                out.push(entry(it, true));
            }
        }
        // With no temp/fan entries the defaults would come back; one hidden entry prevents that.
        if !out.iter().any(|e| !is_power_id(&e.id))
            && let Some(it) = self.items.iter().find(|it| it.src.is_some_and(|i| sensors[i].kind != Kind::Power))
        {
            out.push(SaveEntry { label: None, ..entry(it, true) });
        }
        out
    }

    /// The [[disk]] or [[net]] list to write: every present row in order (so the order
    /// sticks), plus missing ones still on.
    pub fn row_entries(&self) -> Vec<SaveEntry> {
        self.items
            .iter()
            .filter(|it| it.src.is_some() || it.on)
            .map(|it| SaveEntry { id: it.id.clone(), aliases: vec![it.id.clone()], label: it.label.clone(), hidden: !it.on })
            .collect()
    }
}

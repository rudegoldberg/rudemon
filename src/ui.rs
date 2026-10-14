//! Rendering into a ratatui Buffer (shared by the live TUI and --once).

use std::collections::VecDeque;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Widget};

use crate::app::{App, Row};
use crate::sensors::{Kind, Reading, fmt_value};
use crate::theme::{FOLLOW_BTOP, Gradient, Theme};
use crate::usage::Gpu;

const SPARKS: [&str; 8] = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
/// Fixed scale for all temp bars, so they can be compared.
const TEMP_LO: f64 = 20.0;
const TEMP_HI: f64 = 100.0;
/// State colors for temp values (theme-independent so they always read as ok/warn/crit).
const OK: Color = Color::Rgb(0x77, 0xca, 0x9b);
const WARN: Color = Color::Rgb(0xe5, 0xc0, 0x7b);
const CRIT: Color = Color::Rgb(0xe0, 0x4f, 0x4f);
const GIB: f64 = 1073741824.0;

pub struct Heights {
    pub header: u16,
    pub usage: u16,
    pub sensors: u16,
}

pub fn heights(app: &App) -> Heights {
    let side = side_rows(app);
    let sensor_rows = app.temps.len().max(side);
    Heights {
        header: 4,
        usage: 2 + usage_rows(app).len() as u16,
        sensors: if sensor_rows > 0 { 2 + sensor_rows as u16 } else { 0 },
    }
}

/// Draw everything. With `footer`, the sensor boxes fill the space above a 1-line footer.
pub fn draw(buf: &mut Buffer, area: Rect, app: &App, footer: bool) {
    let t = &app.theme;
    let mut base = Style::new().fg(t.fg);
    if let Some(bg) = t.bg {
        base = base.bg(bg);
    }
    buf.set_style(area, base);

    let h = heights(app);
    let mut y = area.y;
    let header = take(area, &mut y, h.header);
    let usage = take(area, &mut y, h.usage);
    let sensors_h = if footer { area.bottom().saturating_sub(y).saturating_sub(1) } else { h.sensors };
    let sensors = take(area, &mut y, sensors_h);

    draw_header(buf, header, app);
    draw_usage(buf, usage, app);
    draw_sensors(buf, sensors, app);
    if footer && area.height > 0 {
        draw_footer(buf, Rect::new(area.x, area.bottom() - 1, area.width, 1), app);
    }
    if app.picker.is_some() {
        draw_picker(buf, area, app, base);
    } else if app.help {
        draw_help(buf, area, app, base);
    }
}

// ---------- primitives ----------

/// Next full-width slice of `area` starting at *y, clipped to the bottom.
fn take(area: Rect, y: &mut u16, want: u16) -> Rect {
    let r = Rect::new(area.x, *y, area.width, want.min(area.bottom().saturating_sub(*y)));
    *y += r.height;
    r
}

/// Write s at (x, y), clipped to `clip` and the buffer. Returns the x after the text.
fn put(buf: &mut Buffer, clip: Rect, x: u16, y: u16, s: &str, style: Style) -> u16 {
    let clip = clip.intersection(buf.area);
    if y < clip.y || y >= clip.bottom() || x < clip.x || x >= clip.right() {
        return x;
    }
    buf.set_stringn(x, y, s, (clip.right() - x) as usize, style).0
}

fn trunc(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn pad_left(s: &str, n: usize) -> String {
    format!("{s:>n$}")
}

/// Meter: filled cells colored along the gradient, the rest dim.
fn bar(buf: &mut Buffer, clip: Rect, x: u16, y: u16, width: u16, frac: f64, grad: &Gradient, t: &Theme) {
    let frac = if frac.is_finite() { frac.clamp(0.0, 1.0) } else { 0.0 };
    let filled = (frac * width as f64).round() as u16;
    for i in 0..width {
        let (sym, color) = if i < filled {
            ("█", grad.at(i as f64 / width.saturating_sub(1).max(1) as f64))
        } else {
            ("░", t.meter_bg)
        };
        put(buf, clip, x + i, y, sym, Style::new().fg(color));
    }
}

/// Right-aligned sparkline of the last `width` samples, auto-scaled with a minimum span.
fn spark(
    buf: &mut Buffer,
    clip: Rect,
    x: u16,
    y: u16,
    width: u16,
    hist: &VecDeque<f64>,
    min_span: f64,
    color: impl Fn(f64, f64) -> Color,
) {
    let n = (width as usize).min(hist.len());
    let vals: Vec<f64> = hist.iter().skip(hist.len() - n).copied().collect();
    let finite = vals.iter().copied().filter(|v| v.is_finite());
    let lo = finite.clone().fold(f64::INFINITY, f64::min);
    let hi = finite.fold(f64::NEG_INFINITY, f64::max).max(lo + min_span);
    let start = x + width - n as u16;
    for (i, v) in vals.iter().enumerate() {
        if !v.is_finite() {
            continue;
        }
        let level = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
        let idx = (level * 7.0).round() as usize;
        put(buf, clip, start + i as u16, y, SPARKS[idx], Style::new().fg(color(*v, level)));
    }
}

/// Rounded box with "─ title ─" on the left and an optional right title. Returns the inner area.
fn draw_box(buf: &mut Buffer, area: Rect, title: Vec<Span<'static>>, right: Option<String>, color: Color, t: &Theme) -> Rect {
    if area.height == 0 || area.width == 0 {
        return Rect::new(area.x, area.y, 0, 0);
    }
    let border = Style::new().fg(color);
    let mut left = vec![Span::styled("─", border), Span::raw(" ")];
    left.extend(title);
    left.push(Span::raw(" "));
    let mut block = Block::bordered().border_type(BorderType::Rounded).border_style(border).title(Line::from(left));
    if let Some(r) = right {
        let line = Line::from(vec![
            Span::raw(" "),
            Span::styled(r, Style::new().fg(t.fg)),
            Span::raw(" "),
            Span::styled("─", border),
        ]);
        block = block.title(line.right_aligned());
    }
    let inner = block.inner(area);
    block.render(area, buf);
    inner
}

fn title_span(s: &str, t: &Theme) -> Span<'static> {
    Span::styled(s.to_string(), Style::new().fg(t.title).add_modifier(Modifier::BOLD))
}

// ---------- header ----------

fn draw_header(buf: &mut Buffer, area: Rect, app: &App) {
    let t = &app.theme;
    let h = &app.header;
    let mut title = vec![title_span(&h.host, t)];
    for part in [h.machine.clone(), h.bios.as_ref().map(|b| format!("BIOS {b}"))].into_iter().flatten() {
        title.push(Span::styled(format!(" · {part}"), Style::new().fg(t.fg)));
    }
    let inner = draw_box(buf, area, title, Some(app.uptime.clone()), t.cpu_box, t);
    let fg = Style::new().fg(t.fg);
    put(buf, inner, inner.x + 1, inner.y, &format!("{}  ·  kernel {}", h.distro, h.kernel), fg);
    put(buf, inner, inner.x + 1, inner.y + 1, &h.hw.join(" · "), fg);
}

// ---------- usage ----------

struct URow<'a> {
    label: String,
    frac: f64,
    pct: String,
    /// Shown as "a · b · c", with the first part padded so the first bullets line up.
    detail: Vec<String>,
    grad: &'a Gradient,
}

fn fmt_pair(used: u64, total: u64) -> String {
    let (u, t) = (used as f64 / GIB, total as f64 / GIB);
    if t >= 1000.0 {
        return format!("{:.1}/{:.1}T", u / 1024.0, t / 1024.0);
    }
    let us = if u < 100.0 { format!("{u:.1}") } else { format!("{u:.0}") };
    let ts = if t < 1.0 { format!("{t:.1}") } else { format!("{t:.0}") };
    format!("{us}/{ts}G")
}

fn pct(p: f64) -> String {
    format!("{p:.0}%")
}

fn usage_rows(app: &App) -> Vec<URow<'_>> {
    let u = &app.usage;
    let t = &app.theme;
    let mut rows = Vec::new();

    let mut detail = Vec::new();
    if let Some(mhz) = u.cpu_mhz {
        detail.push(format!("{:.2} GHz", mhz / 1000.0));
    }
    detail.push(format!("load {:.2} {:.2} {:.2}", u.load[0], u.load[1], u.load[2]));
    rows.push(URow { label: "cpu".into(), frac: u.cpu_pct / 100.0, pct: pct(u.cpu_pct), detail, grad: &t.cpu });

    match &u.gpu {
        Some(Gpu::On { busy, vram_used, vram_total, sclk_mhz }) => {
            let mut d = vec![fmt_pair(*vram_used, *vram_total)];
            if let Some(m) = sclk_mhz {
                d.push(format!("{m:.0} MHz"));
            }
            rows.push(URow { label: "gpu".into(), frac: busy / 100.0, pct: pct(*busy), detail: d, grad: &t.cpu });
        }
        Some(Gpu::Off) => {
            rows.push(URow { label: "gpu".into(), frac: 0.0, pct: "off".into(), detail: Vec::new(), grad: &t.cpu });
        }
        None => {}
    }

    let mut d = vec![fmt_pair(u.mem_used, u.mem_total)];
    if u.swap_total > 0 {
        d.push(format!("swap {}", fmt_pair(u.swap_used, u.swap_total)));
    }
    let mp = if u.mem_total > 0 { 100.0 * u.mem_used as f64 / u.mem_total as f64 } else { 0.0 };
    rows.push(URow { label: "mem".into(), frac: mp / 100.0, pct: pct(mp), detail: d, grad: &t.used });

    for disk in &u.disks {
        rows.push(URow {
            label: disk.label.clone(),
            frac: disk.pct / 100.0,
            pct: pct(disk.pct),
            detail: vec![fmt_pair(disk.used, disk.total), disk.fstype.clone()],
            grad: &t.used,
        });
    }
    rows
}

fn draw_usage(buf: &mut Buffer, area: Rect, app: &App) {
    let t = &app.theme;
    let inner = draw_box(buf, area, vec![title_span("usage", t)], None, t.mem_box, t);
    let rows = usage_rows(app);
    let lw = rows.iter().map(|r| r.label.chars().count()).max().unwrap_or(4).clamp(4, 10);
    let w = inner.width.saturating_sub(2) as u32;
    let barw = (w * 38 / 100).clamp(8, 40) as u16;
    let fg = Style::new().fg(t.fg);
    let first_w = rows.iter().filter_map(|r| r.detail.first()).map(|d| d.chars().count()).max().unwrap_or(0);
    for (i, r) in rows.iter().enumerate() {
        let y = inner.y + i as u16;
        let mut x = inner.x + 1;
        put(buf, inner, x, y, &trunc(&r.label, lw), fg);
        x += lw as u16 + 1;
        bar(buf, inner, x, y, barw, r.frac, r.grad, t);
        x += barw + 1;
        put(buf, inner, x, y, &pad_left(&r.pct, 4), Style::new().fg(t.title));
        x += 4 + 3;
        let detail = match r.detail.split_first() {
            Some((first, rest)) if !rest.is_empty() => format!("{first:<first_w$} · {}", rest.join(" · ")),
            Some((first, _)) => first.clone(),
            None => String::new(),
        };
        put(buf, inner, x, y, &detail, fg);
    }
}

// ---------- sensors ----------

fn side_rows(app: &App) -> usize {
    let gap = usize::from(!app.fans.is_empty() && !app.power.is_empty());
    app.fans.len() + gap + app.power.len()
}

fn label_width(rows: &[&Row], min: usize, max: usize) -> usize {
    rows.iter().map(|r| r.label.chars().count()).max().unwrap_or(min).clamp(min, max)
}

fn draw_sensors(buf: &mut Buffer, area: Rect, app: &App) {
    if area.height == 0 {
        return;
    }
    let has_temps = !app.temps.is_empty();
    let has_side = side_rows(app) > 0;
    let side: Vec<&Row> = app.fans.iter().chain(app.power.iter()).collect();
    let side_lw = label_width(&side, 3, 8);
    // pad + label + space + spark(6) + space + value(8) + pad, plus borders
    let side_w = (side_lw as u16 + 20).min(area.width);

    let (temps_area, side_area) = match (has_temps, has_side) {
        (true, true) => (
            Rect::new(area.x, area.y, area.width - side_w, area.height),
            Rect::new(area.right() - side_w, area.y, side_w, area.height),
        ),
        (true, false) => (area, Rect::default()),
        (false, true) => (Rect::default(), area),
        (false, false) => return,
    };
    if has_temps {
        draw_temps(buf, temps_area, app);
    }
    if has_side {
        draw_side(buf, side_area, app, side_lw);
    }
}

fn temp_color(app: &App, r: &Row) -> Color {
    let s = &app.sensors[r.sensor];
    match r.value {
        Reading::Value(v) if v >= s.crit => CRIT,
        Reading::Value(v) if v >= s.warn => WARN,
        Reading::Value(_) => OK,
        _ => app.theme.inactive_fg,
    }
}

fn draw_temps(buf: &mut Buffer, area: Rect, app: &App) {
    let t = &app.theme;
    let inner = draw_box(buf, area, vec![title_span("temps", t)], None, t.net_box, t);
    let rows: Vec<&Row> = app.temps.iter().collect();
    let lw = label_width(&rows, 3, 12) as u16;
    let w = inner.width.saturating_sub(2);
    let valw = 5;
    let mut barw = (w as u32 * 35 / 100) as u16;
    let mut sparkw = if app.sparks { w.saturating_sub(lw + 1 + 1 + valw + 1 + barw + 1) } else { 0 };
    if sparkw < 4 {
        sparkw = 0;
        barw = w.saturating_sub(lw + 1 + valw + 1);
    }
    let fg = Style::new().fg(t.fg);
    for (i, r) in rows.iter().enumerate() {
        let y = inner.y + i as u16;
        let mut x = inner.x + 1;
        put(buf, inner, x, y, &trunc(&r.label, lw as usize), fg);
        x += lw + 1;
        if sparkw > 0 {
            let grad = &t.temp;
            spark(buf, inner, x, y, sparkw, &r.hist, 10.0, |v, _| grad.at((v - TEMP_LO) / (TEMP_HI - TEMP_LO)));
            x += sparkw + 1;
        }
        let val = fmt_value(Kind::Temp, r.value, false);
        put(buf, inner, x, y, &pad_left(&val, valw as usize), Style::new().fg(temp_color(app, r)));
        x += valw + 1;
        let frac = match r.value {
            Reading::Value(v) => (v - TEMP_LO) / (TEMP_HI - TEMP_LO),
            _ => 0.0,
        };
        bar(buf, inner, x, y, barw, frac, &t.temp, t);
    }
}

fn draw_side(buf: &mut Buffer, area: Rect, app: &App, lw: usize) {
    let t = &app.theme;
    let title = match (app.fans.is_empty(), app.power.is_empty()) {
        (false, false) => "fans · power",
        (false, true) => "fans",
        _ => "power",
    };
    let inner = draw_box(buf, area, vec![title_span(title, t)], None, t.proc_box, t);
    let lw = lw as u16;
    let valw = 8u16;
    let w = inner.width.saturating_sub(2);
    let sparkw = if app.sparks { w.saturating_sub(lw + 1 + 1 + valw) } else { 0 };
    let fg = Style::new().fg(t.fg);
    let mut y = inner.y;
    let groups: [(&[Row], Kind, f64); 2] = [(&app.fans, Kind::Fan, 300.0), (&app.power, Kind::Power, 5.0)];
    for (gi, (rows, kind, span)) in groups.iter().enumerate() {
        if gi == 1 && !app.fans.is_empty() && !app.power.is_empty() {
            y += 1;
        }
        for r in rows.iter() {
            let mut x = inner.x + 1;
            put(buf, inner, x, y, &trunc(&r.label, lw as usize), fg);
            x += lw + 1;
            if sparkw > 0 {
                let grad = &t.cpu;
                spark(buf, inner, x, y, sparkw, &r.hist, *span, |_, level| grad.at(level));
            }
            x = inner.x + 1 + w.saturating_sub(valw);
            let style = match r.value {
                Reading::Value(_) => fg,
                _ => Style::new().fg(t.inactive_fg),
            };
            put(buf, inner, x, y, &pad_left(&fmt_value(*kind, r.value, false), valw as usize), style);
            y += 1;
        }
    }
}

// ---------- footer ----------

fn draw_footer(buf: &mut Buffer, area: Rect, app: &App) {
    let t = &app.theme;
    let key = Style::new().fg(t.hi_fg).add_modifier(Modifier::BOLD);
    let fg = Style::new().fg(t.fg);
    let secs = app.refresh_ms as f64 / 1000.0;
    let refresh = if app.refresh_ms % 100 == 0 { format!("{secs:.1}s") } else { format!("{secs:.2}s") };
    let items = [
        ("q", "quit".to_string()),
        ("h", "help".to_string()),
        ("s", "sensors".to_string()),
        ("t", "theme".to_string()),
        ("y", "copy".to_string()),
        ("+/-", refresh),
    ];
    let mut x = area.x + 1;
    for (k, d) in items {
        x = put(buf, area, x, area.y, k, key);
        x = put(buf, area, x, area.y, &format!(" {d}  "), fg);
    }
    let note = app.note.as_ref().filter(|(_, at)| at.elapsed().as_secs() < 2).map(|(n, _)| n);
    let right = match (&app.status, note) {
        (Some(err), _) => err.clone(),
        (None, Some(n)) => n.clone(),
        _ if t.setting == FOLLOW_BTOP => format!("theme: btop ({})", t.name),
        _ => format!("theme: {}", t.name),
    };
    let rw = right.chars().count() as u16 + 1;
    if area.right().saturating_sub(rw) > x {
        let color = if app.status.is_some() {
            CRIT
        } else if note.is_some() {
            OK
        } else {
            t.inactive_fg
        };
        put(buf, area, area.right() - rw, area.y, &right, Style::new().fg(color));
    }
}

// ---------- help ----------

const HELP: &[(&str, &str)] = &[
    ("q / Esc", "quit"),
    ("h / ?", "show or close this help"),
    ("s", "sensor picker:"),
    ("  space", "show or hide the sensor"),
    ("  r", "rename (empty = default label)"),
    ("  J / K", "move down / up (display order)"),
    ("  Enter", "save to config    Esc  cancel"),
    ("t", "next theme: btop's, Default, then theme files (saved)"),
    ("+ / -", "refresh interval, 250 ms steps, 0.25-5 s (saved)"),
    ("y", "copy the screen as text to the clipboard (OSC 52)"),
];

fn draw_help(buf: &mut Buffer, area: Rect, app: &App, base: Style) {
    let t = &app.theme;
    let home = crate::config::home().to_string_lossy().into_owned();
    let cfg = crate::config::path().to_string_lossy().replacen(&home, "~", 1);
    let notes = [
        format!("config:  {cfg}"),
        "sensors: --list shows every ID; the picker writes [[sensor]]".to_string(),
        "         entries, which can also be edited by hand".to_string(),
    ];
    let keyw = HELP.iter().map(|(k, _)| k.chars().count()).max().unwrap_or(0);
    let content_w = HELP
        .iter()
        .map(|(_, d)| keyw + 2 + d.chars().count())
        .chain(notes.iter().map(|n| n.chars().count()))
        .max()
        .unwrap_or(0) as u16;
    let w = (content_w + 4).min(area.width);
    let h = (HELP.len() + notes.len() + 3) as u16;
    let h = h.min(area.height);
    let r = Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h);
    Clear.render(r, buf);
    buf.set_style(r, base);
    let inner = draw_box(buf, r, vec![title_span("help", t)], None, t.hi_fg, t);
    let key = Style::new().fg(t.hi_fg).add_modifier(Modifier::BOLD);
    let fg = Style::new().fg(t.fg);
    let mut y = inner.y;
    for (k, d) in HELP {
        let x = put(buf, inner, inner.x + 1, y, &format!("{k:<keyw$}"), key);
        put(buf, inner, x + 2, y, d, fg);
        y += 1;
    }
    y += 1;
    for n in &notes {
        put(buf, inner, inner.x + 1, y, n, fg);
        y += 1;
    }
}

// ---------- sensor picker ----------

fn draw_picker(buf: &mut Buffer, area: Rect, app: &App, base: Style) {
    let Some(p) = &app.picker else { return };
    let t = &app.theme;
    let r = Rect::new(area.x + 2, area.y + 1, area.width.saturating_sub(4), area.height.saturating_sub(2));
    if r.width < 10 || r.height < 4 {
        return;
    }
    Clear.render(r, buf);
    buf.set_style(r, base);
    let on = p.items.iter().filter(|i| i.on).count();
    let inner = draw_box(buf, r, vec![title_span("sensors", t)], Some(format!("{on} shown")), t.hi_fg, t);
    let hint = if p.rename.is_some() {
        " type a label · Enter ok · empty = default · Esc cancel "
    } else {
        " space show/hide · r rename · J/K move · Enter save · Esc cancel "
    };
    put(buf, r, r.x + 2, r.bottom() - 1, hint, Style::new().fg(t.fg));

    let lw = 16usize;
    let valw = 9usize;
    let dim = Style::new().fg(t.inactive_fg);
    let head = format!("     {:<lw$} {:>valw$}  id", "label", "value");
    put(buf, inner, inner.x + 1, inner.y, &head, Style::new().fg(t.title).add_modifier(Modifier::BOLD));

    let visible = inner.height.saturating_sub(1) as usize;
    let off = if p.cursor < visible { 0 } else { p.cursor + 1 - visible };
    for (row, (i, it)) in p.items.iter().enumerate().skip(off).take(visible).enumerate() {
        let y = inner.y + 1 + row as u16;
        let sel = i == p.cursor;
        let fg = if sel { Style::new().fg(t.selected_fg) } else { Style::new().fg(t.fg) };
        if sel {
            buf.set_style(Rect::new(inner.x, y, inner.width, 1), Style::new().bg(t.selected_bg));
        }
        let mut x = inner.x + 1;
        let (mark, mark_style) = if it.on { ("[x]", Style::new().fg(OK)) } else { ("[ ]", fg) };
        put(buf, inner, x, y, mark, mark_style);
        x += 4;
        let label = match (&p.rename, sel) {
            (Some(b), true) => format!("{b}_"),
            _ => it.shown_label().to_string(),
        };
        let label_style = if it.label.is_some() || (sel && p.rename.is_some()) { fg.add_modifier(Modifier::BOLD) } else { fg };
        put(buf, inner, x, y, &format!("{:<lw$}", trunc(&label, lw)), label_style);
        x += lw as u16 + 1;
        let (val, val_style) = match it.sensor {
            Some(si) => {
                let s = &app.sensors[si];
                let v = p.values.get(si).copied().unwrap_or(Reading::Unavailable);
                (fmt_value(s.kind, v, false), fg)
            }
            None => ("missing".to_string(), dim),
        };
        put(buf, inner, x, y, &pad_left(&val, valw), val_style);
        x += valw as u16 + 2;
        put(buf, inner, x, y, &it.id, fg);
    }
}

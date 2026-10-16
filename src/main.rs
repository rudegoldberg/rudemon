mod app;
mod config;
mod header;
mod picker;
mod sensors;
mod sysfs;
mod theme;
mod ui;
mod usage;

use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use ratatui::DefaultTerminal;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

use app::App;

const USAGE: &str = "\
rudemon - sensor-first live view of this machine's hardware

usage: rudemon [--once [--color=auto|always|never]] [--list] [--watch=LABEL]

  (none)      live TUI
  --once      print one snapshot to stdout and exit
  --color=    for --once: auto (default, color when stdout is a terminal), always, never
  --list      list every detected sensor with its ID, raw label and value
  --watch=    print one temp (by label or sensor ID) as whole °C, one line per refresh
  -h, --help  this help
  -V          version

config: ~/.config/rudemon/config.toml";

#[derive(PartialEq)]
enum Mode {
    Live,
    Once,
    List,
    Watch,
}

#[derive(PartialEq)]
enum ColorMode {
    Auto,
    Always,
    Never,
}

fn main() -> ExitCode {
    let mut mode = Mode::Live;
    let mut color = ColorMode::Auto;
    let mut watch_name = String::new();
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--once" => mode = Mode::Once,
            "--list" => mode = Mode::List,
            "--color=auto" => color = ColorMode::Auto,
            "--color=always" => color = ColorMode::Always,
            "--color=never" => color = ColorMode::Never,
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("rudemon {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            w if w.starts_with("--watch=") => {
                mode = Mode::Watch;
                watch_name = w["--watch=".len()..].to_string();
            }
            other => {
                eprintln!("rudemon: unknown argument '{other}' (see --help)");
                return ExitCode::from(2);
            }
        }
    }

    if mode == Mode::List {
        sensors::print_list();
        return ExitCode::SUCCESS;
    }

    let cfg = match config::load() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("rudemon: {e}");
            return ExitCode::FAILURE;
        }
    };

    let result = match mode {
        Mode::Once => once(&cfg, color),
        Mode::Watch => watch(&cfg, &watch_name),
        _ => live(&cfg),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("rudemon: {e}");
            ExitCode::FAILURE
        }
    }
}

fn once(cfg: &config::Config, color: ColorMode) -> io::Result<()> {
    let mut app = App::new(cfg, false);
    thread::sleep(Duration::from_millis(250));
    app.tick();
    app.theme.bg = None;

    let tty = io::stdout().is_terminal();
    let use_color = match color {
        ColorMode::Always => true,
        ColorMode::Never => false,
        ColorMode::Auto => tty,
    };
    let width = if tty { ratatui::crossterm::terminal::size().map_or(80, |s| s.0) } else { 80 };
    let h = ui::heights(&app, width);
    let area = Rect::new(0, 0, width, h.header + h.usage + h.disks + h.sensors);
    let mut buf = Buffer::empty(area);
    ui::draw(&mut buf, area, &app, false);

    io::stdout().write_all(buffer_text(&buf, use_color).as_bytes())
}

/// One temp as whole °C (`-` when unreadable), one line per refresh, for the GNOME tray.
/// Matches a temps row label first (case-insensitive), then any temp sensor ID.
fn watch(cfg: &config::Config, name: &str) -> io::Result<()> {
    let app = App::new(cfg, false);
    let sensor = app
        .temps
        .iter()
        .find(|r| r.label.eq_ignore_ascii_case(name))
        .map(|r| &app.sensors[r.sensor])
        .or_else(|| app.sensors.iter().find(|s| s.kind == sensors::Kind::Temp && s.matches(name)));
    let Some(sensor) = sensor else {
        let labels: Vec<&str> = app.temps.iter().map(|r| r.label.as_str()).collect();
        return Err(io::Error::other(format!("no temp '{name}' (shown: {})", labels.join(", "))));
    };
    let mut out = io::stdout().lock();
    loop {
        let line = match sensor.read() {
            sensors::Reading::Value(v) => format!("{}\n", v.round() as i64),
            _ => "-\n".into(),
        };
        // The reader going away (tray app quit) is the normal way to stop.
        match out.write_all(line.as_bytes()).and_then(|()| out.flush()) {
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
            r => r?,
        }
        thread::sleep(Duration::from_millis(app.refresh_ms));
    }
}

/// The buffer as lines of text, with truecolor SGR codes if `color`.
fn buffer_text(buf: &Buffer, color: bool) -> String {
    let area = buf.area;
    let use_color = color;
    let mut out = String::new();
    for y in 0..area.height {
        let mut line = String::new();
        let mut cur: Option<(Color, Modifier)> = None;
        for x in 0..area.width {
            let cell = &buf[(x, y)];
            if use_color && cur != Some((cell.fg, cell.modifier)) {
                line.push_str(&sgr(cell.fg, cell.modifier));
                cur = Some((cell.fg, cell.modifier));
            }
            line.push_str(cell.symbol());
        }
        if use_color {
            line.push_str("\x1b[0m");
        } else {
            line.truncate(line.trim_end().len());
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// Copy the current screen (overlays included) as plain text via OSC 52.
fn copy_screen(terminal: &DefaultTerminal, app: &mut App) -> io::Result<()> {
    let size = terminal.size()?;
    let area = Rect::new(0, 0, size.width, size.height);
    let mut buf = Buffer::empty(area);
    ui::draw(&mut buf, area, app, true);
    let text = buffer_text(&buf, false);
    let mut out = io::stdout();
    write!(out, "\x1b]52;c;{}\x07", base64(text.trim_end().as_bytes()))?;
    out.flush()?;
    app.note = Some(("screen copied".into(), Instant::now()));
    Ok(())
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                s.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

fn sgr(fg: Color, m: Modifier) -> String {
    let mut s = String::from("\x1b[0");
    if m.contains(Modifier::BOLD) {
        s.push_str(";1");
    }
    if let Color::Rgb(r, g, b) = fg {
        s.push_str(&format!(";38;2;{r};{g};{b}"));
    }
    s.push('m');
    s
}

fn live(cfg: &config::Config) -> io::Result<()> {
    let mut app = App::new(cfg, true);
    // Give the first CPU % a real interval to measure.
    thread::sleep(Duration::from_millis(200));
    let mut terminal = ratatui::init();
    let result = run(&mut terminal, &mut app);
    ratatui::restore();
    result
}

fn run(terminal: &mut DefaultTerminal, app: &mut App) -> io::Result<()> {
    let mut last_tick: Option<Instant> = None;
    loop {
        let due = last_tick.map(|t| t + Duration::from_millis(app.refresh_ms));
        if due.is_none_or(|d| Instant::now() >= d) {
            app.tick();
            last_tick = Some(Instant::now());
        }
        terminal.draw(|f| {
            let area = f.area();
            ui::draw(f.buffer_mut(), area, app, true)
        })?;

        let next = last_tick.unwrap_or_else(Instant::now) + Duration::from_millis(app.refresh_ms);
        if !event::poll(next.saturating_duration_since(Instant::now()))? {
            continue;
        }
        // Key presses and resizes both just fall through to a redraw.
        if let Event::Key(k) = event::read()?
            && k.kind == KeyEventKind::Press
        {
            if k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL) {
                return Ok(());
            }
            let renaming = app.picker.as_ref().is_some_and(|p| p.renaming());
            if k.code == KeyCode::Char('y') && !renaming {
                copy_screen(terminal, app)?;
                continue;
            }
            if app.picker.is_some() {
                app.picker_key(k);
                continue;
            }
            if app.help {
                match k.code {
                    KeyCode::Char('q') => return Ok(()),
                    KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => return Ok(()),
                    KeyCode::Char('h' | '?') | KeyCode::Esc => app.help = false,
                    _ => {}
                }
                continue;
            }
            match k.code {
                KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                KeyCode::Char('h' | '?') => app.help = true,
                KeyCode::Char('s') => app.open_picker(),
                KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => return Ok(()),
                KeyCode::Char('+') | KeyCode::Char('=') => app.change_refresh(config::REFRESH_STEP as i64),
                KeyCode::Char('-') => app.change_refresh(-(config::REFRESH_STEP as i64)),
                KeyCode::Char('t') => app.next_theme(),
                _ => {}
            }
        }
    }
}

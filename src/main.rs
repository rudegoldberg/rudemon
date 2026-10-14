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
rudetop - sensor-first live view of this machine's hardware

usage: rudetop [--once [--color=auto|always|never]] [--list]

  (none)      live TUI
  --once      print one snapshot to stdout and exit
  --color=    for --once: auto (default, color when stdout is a terminal), always, never
  --list      list every detected sensor with its ID, raw label and value
  -h, --help  this help
  -V          version

config: ~/.config/rudetop/config.toml";

#[derive(PartialEq)]
enum Mode {
    Live,
    Once,
    List,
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
                println!("rudetop {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("rudetop: unknown argument '{other}' (see --help)");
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
            eprintln!("rudetop: {e}");
            return ExitCode::FAILURE;
        }
    };

    let result = match mode {
        Mode::Once => once(&cfg, color),
        _ => live(&cfg),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("rudetop: {e}");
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
    let h = ui::heights(&app);
    let area = Rect::new(0, 0, width, h.header + h.usage + h.sensors);
    let mut buf = Buffer::empty(area);
    ui::draw(&mut buf, area, &app, false);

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
    io::stdout().write_all(out.as_bytes())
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

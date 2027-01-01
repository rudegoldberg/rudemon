# rudemon

Sensor-first, single-screen live view of a Linux machine's hardware in the terminal: temps,
fans, power, CPU/GPU/RAM/VRAM usage, disks and network, with btop themes. Optionally a GNOME
app around it, with the CPU temperature as a tray icon.

![rudemon in its GNOME window on an AMD mini PC](docs/gnome-window.png)

![rudemon in a terminal on an older laptop, with another theme](docs/terminal.png)

## Build

Needs Rust and the musl target. The binary is static, so one build runs on any x86_64 Linux,
whatever its glibc.

```
rustup target add x86_64-unknown-linux-musl
cargo build --release
```

The binary is `target/x86_64-unknown-linux-musl/release/rudemon` (the musl target is set in
`.cargo/config.toml`).

## Install

**Terminal only:** it's one file, so copy it anywhere on your `PATH`:

```
cp target/x86_64-unknown-linux-musl/release/rudemon ~/.local/bin/
```

For another machine, `scp` the same file. Nothing else is needed. To update, copy it again.

**GNOME app:** `./install.sh` sets up the terminal binary plus the app. It symlinks
everything back into this repo rather than copying, so after a `cargo build` the new
version is live with no reinstall. It installs:

| What | Where |
|---|---|
| `rudemon` (symlink to the build) | `~/.local/bin/` |
| `rudemon-gnome` (symlink to `gnome/rudemon-gnome.js`) | `~/.local/bin/` |
| App grid entry | `~/.local/share/applications/wtf.rudegoldberg.Rudemon.desktop` |
| Icon | `~/.local/share/icons/hicolor/scalable/apps/wtf.rudegoldberg.Rudemon.svg` |
| Login autostart, tray icon only | `~/.config/autostart/wtf.rudegoldberg.Rudemon.desktop` |

The app needs `gjs`, `libadwaita`, `vte291-gtk4` and, for the tray icon, the AppIndicator
extension (`gnome-shell-extension-appindicator`, enabled). `python3-xlib` is optional; without
it the window doesn't reopen where it was. On Fedora:

```
sudo dnf install gjs libadwaita vte291-gtk4 gnome-shell-extension-appindicator python3-xlib
```

The window runs under XWayland, because GTK4 on Wayland can't remember window positions.
Left-click the tray icon to show or hide the window. Right-click has Show/Hide and Quit. Hiding
the window ends that rudemon. The tray shows the temps row labeled `CPU` (`SENSOR` at the top of
`gnome/rudemon-gnome.js`).

To uninstall, delete the five files in the table.

## Use

```
rudemon            live view
rudemon --once     one snapshot to stdout (--color=auto|always|never)
rudemon --list     every detected sensor with its ID, raw label and value
rudemon --watch=CPU   one temp (row label or sensor ID) as whole °C, a line per refresh
```

Keys in the live view: `s` setup, `t` next theme, `+`/`-` refresh interval, `y` copy the
screen as text, `h` help, `q` quit.

Setup (`s`) has four tabs, switched with `Tab`. **sensors**, **disks** and **net** list
every temp/fan/power reading, filesystem and physical interface: `space` shows or hides one,
`r` renames it, `J`/`K` (capital) move it, `j`/`k` move the cursor. **boxes** turns whole
boxes on or off. `Enter` saves, `Esc` cancels.

## Config

`~/.config/rudemon/config.toml`, written by setup and safe to edit by hand (comments are kept).

```toml
refresh_ms = 1000
theme = "btop"              # follow btop's theme, or a btop theme name / path

[[sensor]]
id = "k10temp/temp1"        # from rudemon --list
label = "CPU"

[[disk]]
mount = "/media/user/DATA-EXT4"
label = "data"

[[net]]
iface = "wlp4s0"
label = "wifi"

# Hand-written only: what the hardware won't report without root.
[header]
ram_type = "DDR3L"
gpu = { "1002:6600" = "Radeon HD 8750M", "8086:0a16" = "Intel HD Graphics 4400" }
```

Sensor IDs stay the same across reboots: drives are keyed by serial number and DIMMs by slot,
never by `hwmonN`.

## Hardware notes

- Used on two machines so far, the ones in the screenshots: an AMD Ryzen mini PC on Fedora and a
  Haswell laptop with Intel and Radeon graphics on AlmaLinux. Other hardware may need fixes.
- Sensors come from hwmon, so a chip only shows up if its kernel driver is loaded. Some
  boards need an out-of-tree driver: the IT8613E needs the DKMS `it87` from
  frankcrawford/it87. SATA drive temps need `drivetemp`, which some distro kernels (RHEL/Alma)
  don't ship.
- Nothing needs root. A few things are root-only on Linux (the memory type on DDR3/DDR4 machines
  without SPD sensors, exact GPU retail names), and that's what `[header]` is for.

## License

[MIT](LICENSE). The built-in default theme is from [btop](https://github.com/aristocratos/btop),
which is under [Apache-2.0](licenses/btop-Apache-2.0.txt).

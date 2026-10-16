#!/usr/bin/env bash
# Links rudemon and its GNOME app into ~/.local. The repo stays the source of truth,
# so a rebuild goes live without copying anything.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
app=wtf.rudegoldberg.Rudemon
bin=$here/target/x86_64-unknown-linux-musl/release/rudemon
share=${XDG_DATA_HOME:-$HOME/.local/share}

[ -x "$bin" ] || echo "note: $bin isn't built yet (cargo build --release)" >&2
python3 -c 'import Xlib' 2>/dev/null || echo "note: python3-xlib is missing; the window won't reopen where it was (dnf install python3-xlib)" >&2

autostart=${XDG_CONFIG_HOME:-$HOME/.config}/autostart

mkdir -p "$HOME/.local/bin" "$share/applications" "$share/icons/hicolor/scalable/apps" "$autostart"
ln -sfn "$bin" "$HOME/.local/bin/rudemon"
ln -sfn "$here/gnome/rudemon-gnome.js" "$HOME/.local/bin/rudemon-gnome"
ln -sfn "$here/gnome/rudemon.svg" "$share/icons/hicolor/scalable/apps/$app.svg"
sed "s|@EXEC@|$here/gnome/rudemon-gnome.js|" "$here/gnome/$app.desktop.in" > "$share/applications/$app.desktop"
# At login: tray icon only, no window.
sed "s|@EXEC@|$here/gnome/rudemon-gnome.js --tray|" "$here/gnome/$app.desktop.in" > "$autostart/$app.desktop"
update-desktop-database -q "$share/applications" 2>/dev/null || true

echo "installed: rudemon (terminal), rudemon-gnome (tray + window), app grid entry, login autostart (tray only)"

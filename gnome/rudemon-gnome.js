#!/usr/bin/env -S gjs -m
// rudemon as a GNOME app: a libadwaita window around a VTE terminal running the TUI.
// The window has its own app ID, so the dock and Alt-Tab treat it as rudemon, not a terminal.

import GLib from 'gi://GLib';
import Gio from 'gi://Gio';
import Gdk from 'gi://Gdk?version=4.0';
import Adw from 'gi://Adw?version=1';
import Pango from 'gi://Pango';
import Vte from 'gi://Vte?version=3.91';
import System from 'system';

const APP_ID = 'wtf.rudegoldberg.Rudemon';
const BG = '#222226'; // libadwaita's dark window colour, so the terminal and header bar match
const FG = '#ffffff';

// The desktop session's PATH may not include ~/.local/bin, so check there too.
function findRudemon() {
    const local = GLib.build_filenamev([GLib.get_home_dir(), '.local', 'bin', 'rudemon']);
    return GLib.find_program_in_path('rudemon')
        ?? (GLib.file_test(local, GLib.FileTest.IS_EXECUTABLE) ? local : null);
}

function rgba(s) {
    const c = new Gdk.RGBA();
    c.parse(s);
    return c;
}

const app = new Adw.Application({application_id: APP_ID});

app.connect('activate', () => {
    const existing = app.get_active_window();
    if (existing) {
        existing.present();
        return;
    }

    Adw.StyleManager.get_default().color_scheme = Adw.ColorScheme.FORCE_DARK;

    const term = new Vte.Terminal({
        scrollback_lines: 0,
        audible_bell: false,
        hexpand: true,
        vexpand: true,
    });
    const mono = new Gio.Settings({schema_id: 'org.gnome.desktop.interface'})
        .get_string('monospace-font-name');
    term.set_font(Pango.FontDescription.from_string(mono));
    term.set_colors(rgba(FG), rgba(BG), null);

    const view = new Adw.ToolbarView({content: term});
    view.add_top_bar(new Adw.HeaderBar());

    const win = new Adw.ApplicationWindow({
        application: app,
        title: 'rudemon',
        default_width: 1100,
        default_height: 760,
        content: view,
    });

    // q in rudemon ends the child; take the window with it.
    term.connect('child-exited', () => win.close());

    const bin = findRudemon();
    if (bin) {
        term.spawn_async(Vte.PtyFlags.DEFAULT, null, [bin], null,
            GLib.SpawnFlags.DEFAULT, null, -1, null,
            (_t, _pid, err) => {
                if (err)
                    term.feed(new TextEncoder().encode(`could not start ${bin}: ${err.message}\r\n`));
            });
    } else {
        term.feed(new TextEncoder().encode('rudemon not found in PATH or ~/.local/bin (run install.sh)\r\n'));
    }

    win.present();
    term.grab_focus();
});

app.run([System.programInvocationName, ...System.programArgs]);

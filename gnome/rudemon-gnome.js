#!/usr/bin/env -S gjs -m
// rudemon as a GNOME utility: the CPU temperature as a tray icon (via the AppIndicator
// extension), and a libadwaita window around a VTE terminal running the TUI.
// Left-click the icon shows or hides the window; right-click has Show/Hide and Quit.
// The window only exists while shown: hiding it ends that rudemon.
//
//   rudemon-gnome          tray icon plus window
//   rudemon-gnome --tray   tray icon only (login autostart)

import GLib from 'gi://GLib';
import Gio from 'gi://Gio';
import Gdk from 'gi://Gdk?version=4.0';
import GdkX11 from 'gi://GdkX11?version=4.0';
import Adw from 'gi://Adw?version=1';
import Pango from 'gi://Pango';
import Vte from 'gi://Vte?version=3.91';
import System from 'system';

const APP_ID = 'wtf.rudegoldberg.Rudemon';
const SENSOR = 'CPU'; // temps row label (or sensor ID) shown in the tray, see rudemon --watch
const FONT_SHRINK = 1; // points below GNOME's monospace font size
const BG = '#222226'; // libadwaita's dark window colour, so the terminal and header bar match
const FG = '#ffffff';
// Keep the window off the taskbar. Wayland has no way for an app to ask for that, so this runs
// the window under XWayland and sets the X11 skip-taskbar hint, which dash-to-panel honours.
const HIDE_FROM_TASKBAR = true;

if (HIDE_FROM_TASKBAR)
    GLib.setenv('GDK_BACKEND', 'x11', true);

// This script is usually run through the ~/.local/bin symlink; the tray icons live next to the real file.
function scriptDir() {
    let path = GLib.filename_from_uri(import.meta.url)[0];
    if (GLib.file_test(path, GLib.FileTest.IS_SYMLINK))
        path = GLib.file_read_link(path);
    return GLib.path_get_dirname(path);
}
const TRAY_DIR = GLib.build_filenamev([scriptDir(), 'tray']);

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

const SNI_XML = `<node><interface name="org.kde.StatusNotifierItem">
  <property name="Category" type="s" access="read"/>
  <property name="Id" type="s" access="read"/>
  <property name="Title" type="s" access="read"/>
  <property name="Status" type="s" access="read"/>
  <property name="IconName" type="s" access="read"/>
  <property name="IconThemePath" type="s" access="read"/>
  <property name="ToolTip" type="(sa(iiay)ss)" access="read"/>
  <property name="ItemIsMenu" type="b" access="read"/>
  <property name="Menu" type="o" access="read"/>
  <method name="Activate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
  <method name="SecondaryActivate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
  <method name="ContextMenu"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
  <method name="Scroll"><arg type="i" direction="in"/><arg type="s" direction="in"/></method>
  <method name="ProvideXdgActivationToken"><arg type="s" direction="in"/></method>
  <signal name="NewIcon"/>
  <signal name="NewToolTip"/>
</interface></node>`;

const MENU_XML = `<node><interface name="com.canonical.dbusmenu">
  <property name="Version" type="u" access="read"/>
  <property name="TextDirection" type="s" access="read"/>
  <property name="Status" type="s" access="read"/>
  <property name="IconThemePath" type="as" access="read"/>
  <method name="GetLayout">
    <arg type="i" direction="in"/><arg type="i" direction="in"/><arg type="as" direction="in"/>
    <arg type="u" direction="out"/><arg type="(ia{sv}av)" direction="out"/>
  </method>
  <method name="GetGroupProperties">
    <arg type="ai" direction="in"/><arg type="as" direction="in"/><arg type="a(ia{sv})" direction="out"/>
  </method>
  <method name="GetProperty">
    <arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/>
  </method>
  <method name="Event">
    <arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="in"/><arg type="u" direction="in"/>
  </method>
  <method name="EventGroup"><arg type="a(isvu)" direction="in"/><arg type="ai" direction="out"/></method>
  <method name="AboutToShow"><arg type="i" direction="in"/><arg type="b" direction="out"/></method>
  <method name="AboutToShowGroup">
    <arg type="ai" direction="in"/><arg type="ai" direction="out"/><arg type="ai" direction="out"/>
  </method>
  <signal name="LayoutUpdated"><arg type="u"/><arg type="i"/></signal>
  <signal name="ItemsPropertiesUpdated"><arg type="a(ia{sv})"/><arg type="a(ias)"/></signal>
</interface></node>`;

// X11 window position through winpos.py; returns its output, or null if it failed.
function winpos(op, win, ...xy) {
    const surface = win.get_surface();
    if (!(surface instanceof GdkX11.X11Surface))
        return null;
    try {
        const proc = Gio.Subprocess.new(
            ['python3', '-I', GLib.build_filenamev([scriptDir(), 'winpos.py']), op, `${surface.get_xid()}`, ...xy.map(String)],
            Gio.SubprocessFlags.STDOUT_PIPE);
        const [, out] = proc.communicate_utf8(null, null);
        return proc.get_successful() ? out.trim() : null;
    } catch (e) {
        logError(e, `winpos ${op}`);
        return null;
    }
}

// Window size, kept across runs (not in config.toml, which is rudemon's own).
const STATE_FILE = GLib.build_filenamev([GLib.get_user_config_dir(), 'rudemon', 'window.ini']);

function loadSize() {
    const kf = new GLib.KeyFile();
    try {
        kf.load_from_file(STATE_FILE, GLib.KeyFileFlags.NONE);
        return [kf.get_integer('window', 'width'), kf.get_integer('window', 'height'),
            kf.get_boolean('window', 'maximized')];
    } catch (e) {
        return [1100, 760, false];
    }
}

function saveSize(win) {
    const [width, height] = win.get_default_size(); // GTK keeps the unmaximized size here
    const kf = new GLib.KeyFile();
    kf.set_integer('window', 'width', width);
    kf.set_integer('window', 'height', height);
    kf.set_boolean('window', 'maximized', win.is_maximized());
    try {
        GLib.mkdir_with_parents(GLib.path_get_dirname(STATE_FILE), 0o755);
        kf.save_to_file(STATE_FILE);
    } catch (e) {
        logError(e, 'saving window size');
    }
}

const MENU_SHOW = 1, MENU_SEP = 2, MENU_QUIT = 3;

class Rudemon {
    constructor() {
        this.app = new Adw.Application({application_id: APP_ID});
        this.app.connect('startup', () => this._startup());
        this.app.connect('activate', () => {
            if (this.startHidden)
                this.startHidden = false;
            else
                this.show();
        });
        this.app.connect('shutdown', () => this.watcher?.force_exit());
        this.win = null;
        this.temp = null;
        this.menuRevision = 1;
    }

    run(argv) {
        this.startHidden = argv.includes('--tray');
        return this.app.run([System.programInvocationName]);
    }

    _startup() {
        this.app.hold(); // keep running with no window: the tray icon is the app
        Adw.StyleManager.get_default().color_scheme = Adw.ColorScheme.FORCE_DARK;
        this._exportTray();
        this._watchTemp();
    }

    // --- window ---
    // Built once and hidden rather than destroyed. rudemon itself only runs while the window is
    // shown: hiding ends it, showing starts a fresh one. Under X11 the position is put back by
    // winpos.py, since the window manager places a re-shown window anew and GTK4 can't move it.

    _build() {
        const term = new Vte.Terminal({scrollback_lines: 0, audible_bell: false, hexpand: true, vexpand: true});
        const mono = new Gio.Settings({schema_id: 'org.gnome.desktop.interface'}).get_string('monospace-font-name');
        const font = Pango.FontDescription.from_string(mono);
        font.set_size(font.get_size() - FONT_SHRINK * Pango.SCALE);
        term.set_font(font);
        term.set_colors(rgba(FG), rgba(BG), null);

        const view = new Adw.ToolbarView({content: term});
        view.add_top_bar(new Adw.HeaderBar());
        const [width, height, maximized] = loadSize();
        const win = new Adw.ApplicationWindow({
            application: this.app,
            title: 'rudemon',
            default_width: width,
            default_height: height,
            maximized,
            content: view,
        });
        if (HIDE_FROM_TASKBAR) {
            win.connect('realize', () => {
                const surface = win.get_surface();
                if (surface instanceof GdkX11.X11Surface)
                    surface.set_skip_taskbar_hint(true);
            });
            win.connect('map', () => {
                if (this.pos)
                    GLib.idle_add(GLib.PRIORITY_DEFAULT, () => {
                        winpos('set', win, ...this.pos);
                        return GLib.SOURCE_REMOVE;
                    });
            });
        }
        win.connect('close-request', () => {
            this.hide();
            return true;
        });
        // q in rudemon ends the child; take the window with it.
        term.connect('child-exited', () => {
            this.pid = 0;
            if (this.open)
                this.hide();
        });
        this.win = win;
        this.term = term;
        this.pid = 0;
        this.open = false;
    }

    _start() {
        const term = this.term;
        term.reset(true, true);
        const bin = findRudemon();
        if (!bin) {
            term.feed(new TextEncoder().encode('rudemon not found in PATH or ~/.local/bin (run install.sh)\r\n'));
            return;
        }
        term.spawn_async(Vte.PtyFlags.DEFAULT, null, [bin], null, GLib.SpawnFlags.DEFAULT, null, -1, null,
            (_t, pid, err) => {
                this.pid = pid;
                if (err)
                    term.feed(new TextEncoder().encode(`could not start ${bin}: ${err.message}\r\n`));
            });
    }

    shown() {
        return this.open ?? false;
    }

    show() {
        const token = this.token;
        this.token = null;
        if (!this.win)
            this._build();
        if (!this.shown() && this.pid === 0)
            this._start();
        this.open = true;
        if (token)
            this.win.set_startup_id(token);
        this.win.present();
        this.term.grab_focus();
        this._menuChanged();
    }

    hide() {
        if (!this.shown())
            return;
        saveSize(this.win);
        this.open = false;
        if (HIDE_FROM_TASKBAR)
            this.pos = winpos('get', this.win)?.split(' ').map(Number) ?? null;
        this.win.set_visible(false);
        // Hang up rudemon. Done explicitly because the terminal (and its pty) stays around,
        // and Vte.Terminal.set_pty(null) crashes VTE 0.84.
        if (this.pid > 0)
            Gio.Subprocess.new(['kill', '-HUP', `${this.pid}`], Gio.SubprocessFlags.NONE);
        this.pid = 0;
        this._menuChanged();
    }

    toggle() {
        if (this.shown())
            this.hide();
        else
            this.show();
    }

    // --- temperature from rudemon --watch ---

    _watchTemp() {
        const bin = findRudemon();
        if (!bin)
            return;
        try {
            this.watcher = Gio.Subprocess.new([bin, `--watch=${SENSOR}`], Gio.SubprocessFlags.STDOUT_PIPE);
        } catch (e) {
            logError(e, 'rudemon --watch');
            return;
        }
        const lines = new Gio.DataInputStream({base_stream: this.watcher.get_stdout_pipe()});
        const next = () => lines.read_line_async(GLib.PRIORITY_DEFAULT, null, (s, res) => {
            let line;
            try {
                [line] = s.read_line_finish_utf8(res);
            } catch (e) {
                line = null;
            }
            if (line === null) { // rudemon --watch exited
                this._setTemp(null);
                return;
            }
            const t = parseInt(line, 10);
            this._setTemp(Number.isNaN(t) ? null : t);
            next();
        });
        next();
    }

    _setTemp(t) {
        if (t === this.temp)
            return;
        this.temp = t;
        this.sni.emit_signal('NewIcon', null);
        this.sni.emit_signal('NewToolTip', null);
    }

    _iconName() {
        return this.temp === null ? 'rudemon-temp-none' : `rudemon-temp-${Math.max(0, Math.min(99, this.temp))}`;
    }

    // --- tray: StatusNotifierItem plus its dbusmenu ---

    _exportTray() {
        const self = this;
        const conn = this.app.get_dbus_connection();

        this.sni = Gio.DBusExportedObject.wrapJSObject(SNI_XML, {
            get Category() { return 'Hardware'; },
            get Id() { return 'rudemon'; },
            get Title() { return 'rudemon'; },
            get Status() { return 'Active'; },
            get IconName() { return self._iconName(); },
            get IconThemePath() { return TRAY_DIR; },
            get ToolTip() {
                const text = self.temp === null ? 'no reading' : `${SENSOR} ${self.temp}°C`;
                return ['', [], 'rudemon', text];
            },
            get ItemIsMenu() { return false; },
            get Menu() { return '/MenuBar'; },
            Activate() { self.toggle(); },
            SecondaryActivate() { self.toggle(); },
            ContextMenu() {},
            Scroll() {},
            // Sent just before Activate; lets the window take focus on Wayland.
            ProvideXdgActivationToken(token) { self.token = token; },
        });
        this.sni.export(conn, '/StatusNotifierItem');

        const item = (id, props) => {
            const p = {};
            for (const [k, v] of Object.entries(props))
                p[k] = typeof v === 'boolean' ? GLib.Variant.new_boolean(v) : GLib.Variant.new_string(v);
            return [id, p];
        };
        const items = () => [
            item(MENU_SHOW, {label: self.shown() ? 'Hide' : 'Show'}),
            item(MENU_SEP, {type: 'separator'}),
            item(MENU_QUIT, {label: 'Quit'}),
        ];
        const clicked = id => {
            // Let the menu close before the window appears or the app goes.
            GLib.idle_add(GLib.PRIORITY_DEFAULT, () => {
                if (id === MENU_SHOW)
                    self.toggle();
                else if (id === MENU_QUIT)
                    self.app.quit();
                return GLib.SOURCE_REMOVE;
            });
        };
        this.menu = Gio.DBusExportedObject.wrapJSObject(MENU_XML, {
            get Version() { return 3; },
            get TextDirection() { return 'ltr'; },
            get Status() { return 'normal'; },
            get IconThemePath() { return []; },
            GetLayout() {
                const children = items().map(([id, p]) =>
                    new GLib.Variant('(ia{sv}av)', [id, p, []]));
                const root = {'children-display': GLib.Variant.new_string('submenu')};
                return [self.menuRevision, [0, root, children]];
            },
            GetGroupProperties(ids) {
                return items().filter(([id]) => ids.length === 0 || ids.includes(id));
            },
            GetProperty(id, name) {
                const found = items().find(([i]) => i === id);
                return found?.[1][name] ?? GLib.Variant.new_string('');
            },
            Event(id, event) {
                if (event === 'clicked')
                    clicked(id);
            },
            EventGroup(events) {
                for (const [id, event] of events)
                    if (event === 'clicked')
                        clicked(id);
                return [];
            },
            AboutToShow() { return false; },
            AboutToShowGroup() { return [[], []]; },
        });
        this.menu.export(conn, '/MenuBar');

        // Register now and again whenever the tray host (the AppIndicator extension) comes back.
        Gio.bus_watch_name_on_connection(conn, 'org.kde.StatusNotifierWatcher', Gio.BusNameWatcherFlags.NONE,
            () => conn.call('org.kde.StatusNotifierWatcher', '/StatusNotifierWatcher',
                'org.kde.StatusNotifierWatcher', 'RegisterStatusNotifierItem',
                new GLib.Variant('(s)', [conn.get_unique_name()]), null, Gio.DBusCallFlags.NONE, -1, null,
                (c, res) => {
                    try {
                        c.call_finish(res);
                    } catch (e) {
                        logError(e, 'tray registration');
                    }
                }),
            null);
    }

    _menuChanged() {
        this.menuRevision++;
        this.menu?.emit_signal('LayoutUpdated', new GLib.Variant('(ui)', [this.menuRevision, 0]));
    }
}

new Rudemon().run(System.programArgs);

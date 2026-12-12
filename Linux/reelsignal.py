#!/usr/bin/python3
import ctypes
import base64
import gzip
import hashlib
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import urllib.request
from pathlib import Path

BUNDLED_LAYER_SHELL = None

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, GdkPixbuf, Gio, GLib, Gtk, Pango

try:
    gi.require_version("AyatanaAppIndicator3", "0.1")
    from gi.repository import AyatanaAppIndicator3
except (ImportError, ValueError):
    AyatanaAppIndicator3 = None

try:
    if BUNDLED_LAYER_SHELL and os.environ.get("WAYLAND_DISPLAY") and os.environ.get("XDG_SESSION_TYPE") != "x11":
        gi.require_version("GIRepository", "2.0")
        from gi.repository import GIRepository
        layer_files = tempfile.TemporaryDirectory(prefix="reelsignal-layer-")
        for name, encoded in BUNDLED_LAYER_SHELL.items():
            (Path(layer_files.name) / name).write_bytes(gzip.decompress(base64.b64decode(encoded)))
        ctypes.CDLL(str(Path(layer_files.name) / "libgtk-layer-shell.so.0"), mode=ctypes.RTLD_GLOBAL)
        GIRepository.Repository.prepend_search_path(layer_files.name)
    gi.require_version("GtkLayerShell", "0.1")
    from gi.repository import GtkLayerShell
except (ImportError, ValueError, OSError):
    GtkLayerShell = None

APP_ID = "org.valhalladev.ReelSignal"
RELEASES = "https://api.github.com/repos/Valhalla-Development/ReelSignal/releases"
RELEASE_DOWNLOADS = "https://github.com/Valhalla-Development/ReelSignal/releases/download"
MAX_UPDATE_BYTES = 256 * 1024 * 1024
UPDATE_CHECK_INTERVAL = 24 * 60 * 60
DIRECTORY = Path(__file__).resolve().parent
VERSION_FILE = DIRECTORY / "version"
TMDB_CREDENTIAL = DIRECTORY / "tmdb-read-token"
VERSION = tuple(map(int, VERSION_FILE.read_text().strip().split("."))) if VERSION_FILE.is_file() else (0, 1, 2)


class StatusNotifier:
    """Expose an activatable tray item to Wayland desktop panels."""

    PATH = "/StatusNotifierItem"
    INTERFACE = "org.kde.StatusNotifierItem"
    XML = """<node><interface name="org.kde.StatusNotifierItem">
        <method name="Activate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
        <method name="SecondaryActivate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
        <method name="ContextMenu"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
        <method name="Scroll"><arg type="i" direction="in"/><arg type="s" direction="in"/></method>
        <property name="Category" type="s" access="read"/>
        <property name="Id" type="s" access="read"/>
        <property name="Title" type="s" access="read"/>
        <property name="Status" type="s" access="read"/>
        <property name="IconName" type="s" access="read"/>
        <property name="ItemIsMenu" type="b" access="read"/>
        <property name="Menu" type="o" access="read"/>
    </interface></node>"""

    def __init__(self, activate):
        self.activate = activate
        self.bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
        interface = Gio.DBusNodeInfo.new_for_xml(self.XML).interfaces[0]
        self.registration = self.bus.register_object(self.PATH, interface, self.method, self.property, None)
        try:
            self.bus.call_sync("org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher",
                               "org.kde.StatusNotifierWatcher", "RegisterStatusNotifierItem",
                               GLib.Variant("(s)", (self.PATH,)), None,
                               Gio.DBusCallFlags.NONE, 2000, None)
        except GLib.Error:
            self.bus.unregister_object(self.registration)
            raise

    def method(self, connection, sender, path, interface, method, parameters, invocation):
        if method in ("Activate", "SecondaryActivate", "ContextMenu"):
            self.activate(None)
        invocation.return_value(None)

    def property(self, connection, sender, path, interface, name):
        values = {
            "Category": ("s", "ApplicationStatus"), "Id": ("s", APP_ID),
            "Title": ("s", "ReelSignal"), "Status": ("s", "Active"),
            "IconName": ("s", str(DIRECTORY / "reelsignal.svg")),
            "ItemIsMenu": ("b", False), "Menu": ("o", "/NO_DBUSMENU"),
        }
        return GLib.Variant(*values[name])


class ReelSignal(Gtk.Application):
    def __init__(self):
        super().__init__(application_id=APP_ID, flags=Gio.ApplicationFlags.HANDLES_COMMAND_LINE)
        self.state = {}
        self.process = None
        self.indicator = None
        self.switching = False
        self.quitting = False
        self.update_status = ""
        self.update = None
        self.checking_updates = False
        self.installing_update = False
        self.restart_after_update = False
        self.notified_update = None

    def do_command_line(self, command_line):
        self.activate()
        args = command_line.get_arguments()[1:]
        if len(args) == 1 and args[0].startswith("reelsignal://trakt?"):
            self.send("callback", url=args[0])
        return 0

    def do_activate(self):
        if self.process is not None:
            return
        self.hold()
        self.build_tray()
        try:
            environment = os.environ.copy()
            credential = TMDB_CREDENTIAL
            if not environment.get("REELSIGNAL_TMDB_KEY") and credential.is_file():
                environment["REELSIGNAL_TMDB_KEY"] = credential.read_text().strip()
            self.process = subprocess.Popen(
                [DIRECTORY / "reelsignal-engine"], stdin=subprocess.PIPE,
                stdout=subprocess.PIPE, text=True, bufsize=1, env=environment,
            )
        except OSError as error:
            self.show_error(str(error))
            return
        threading.Thread(target=self.read_events, daemon=True).start()
        update_action = Gio.SimpleAction.new("updates", None)
        update_action.connect("activate", self.show_updates)
        self.add_action(update_action)
        GLib.timeout_add_seconds(15, self.initial_update_check)
        GLib.timeout_add_seconds(UPDATE_CHECK_INTERVAL, self.periodic_update_check)

    def build_tray(self):
        self.wayland = not Gdk.Display.get_default().__class__.__name__.startswith("X11")
        self.layer_panel = self.wayland and GtkLayerShell is not None and GtkLayerShell.is_supported()
        self.panel = Gtk.Window(type=Gtk.WindowType.TOPLEVEL if self.layer_panel else Gtk.WindowType.POPUP)
        if self.layer_panel:
            self.panel.set_app_paintable(True)
            visual = self.panel.get_screen().get_rgba_visual()
            if visual:
                self.panel.set_visual(visual)
            GtkLayerShell.init_for_window(self.panel)
            GtkLayerShell.set_layer(self.panel, GtkLayerShell.Layer.OVERLAY)
            for edge in (GtkLayerShell.Edge.TOP, GtkLayerShell.Edge.BOTTOM,
                         GtkLayerShell.Edge.LEFT, GtkLayerShell.Edge.RIGHT):
                GtkLayerShell.set_anchor(self.panel, edge, True)
            GtkLayerShell.set_keyboard_mode(self.panel, GtkLayerShell.KeyboardMode.EXCLUSIVE)
            self.panel.set_decorated(False)
        self.panel.set_type_hint(Gdk.WindowTypeHint.POPUP_MENU)
        self.panel.set_name("reelsignal-overlay" if self.layer_panel else "reelsignal")
        self.panel.connect("key-press-event", self.panel_key)
        self.panel.connect("button-press-event", self.outside_click)
        css = Gtk.CssProvider()
        css.load_from_data(b"""
            #reelsignal-overlay { background: transparent; }
            #reelsignal { background-color: @theme_bg_color; }
            #reelsignal button { border-radius: 7px; }
            #reelsignal .view { border-radius: 9px; }
            #reelsignal .heading { font-weight: bold; font-size: 115%; }
            #reelsignal .muted { opacity: .7; font-size: 90%; }
        """)
        Gtk.StyleContext.add_provider_for_screen(Gdk.Screen.get_default(), css, 600)
        self.page = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10, margin=14)
        self.page.set_size_request(326, -1)
        if self.layer_panel:
            overlay = Gtk.Overlay()
            dismiss = Gtk.EventBox()
            dismiss.set_visible_window(False)
            dismiss.connect("button-press-event", lambda *_: self.close_panel())
            overlay.add(dismiss)
            frame = Gtk.EventBox()
            frame.set_name("reelsignal")
            frame.set_halign(Gtk.Align.END)
            frame.set_valign(Gtk.Align.START)
            frame.set_margin_top(32)
            frame.set_margin_end(240)
            frame.add(self.page)
            overlay.add_overlay(frame)
            self.panel.add(overlay)
            overlay.show_all()
        else:
            self.panel.add(self.page)
        self.poster_url = None
        self.poster_pixbuf = None
        self.poster_retry_after = None
        self.settings = False
        self.autostart = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config") / "autostart" / (APP_ID + ".desktop")
        if not self.wayland:
            self.indicator = Gtk.StatusIcon.new_from_file(str(DIRECTORY / "reelsignal.svg"))
            self.indicator.set_tooltip_text("ReelSignal")
            self.indicator.connect("activate", self.toggle_panel)
            self.indicator.connect("popup-menu", lambda icon, *_: self.toggle_panel(icon))
        else:
            try:
                self.indicator = StatusNotifier(self.toggle_panel)
                return
            except GLib.Error:
                # Keep the menu-based indicator available when a tray host is unavailable.
                pass
            if AyatanaAppIndicator3 is None:
                self.show_error("No system tray is available.")
                return
            self.indicator = AyatanaAppIndicator3.Indicator.new(
                APP_ID, str(DIRECTORY / "reelsignal.svg"),
                AyatanaAppIndicator3.IndicatorCategory.APPLICATION_STATUS)
            menu = Gtk.Menu()
            row = Gtk.MenuItem(label="Open ReelSignal")
            row.connect("activate", lambda *_: self.toggle_panel(None))
            menu.append(row)
            menu.show_all()
            self.indicator.set_menu(menu)
            self.indicator.set_status(AyatanaAppIndicator3.IndicatorStatus.ACTIVE)

    def close_panel(self):
        if self.panel.get_visible():
            if not self.layer_panel:
                Gdk.Display.get_default().get_default_seat().ungrab()
            self.panel.hide()

    def panel_key(self, _, event):
        if event.keyval == Gdk.KEY_Escape:
            self.close_panel()
            return True
        return False

    def outside_click(self, _, event):
        if self.layer_panel:
            width, height = self.panel.get_size()
            if not (0 <= event.x < width and 0 <= event.y < height):
                self.close_panel()
                return True
            return False
        width, height = self.panel.get_size()
        x, y = self.panel.get_position()
        if not (x <= event.x_root < x + width and y <= event.y_root < y + height):
            self.close_panel()
            return True
        return False

    def toggle_panel(self, icon):
        if self.panel.get_visible():
            self.close_panel()
            return
        self.anchor = None
        if icon:
            ok, _, rect, _ = icon.get_geometry()
            if ok:
                self.anchor = rect
        self.render(False)
        self.panel.show()
        self.position_panel()
        if not self.layer_panel:
            seat = Gdk.Display.get_default().get_default_seat()
            seat.grab(self.panel.get_window(), Gdk.SeatCapabilities.ALL, True, None, None, None, None)

    def position_panel(self):
        if self.layer_panel:
            return
        display = Gdk.Display.get_default()
        _, x, y = display.get_default_seat().get_pointer().get_position()
        if self.anchor:
            x, y = self.anchor.x, self.anchor.y
        area = display.get_monitor_at_point(x, y).get_workarea()
        size = self.page.get_preferred_size()[1]
        width, height = size.width, size.height
        self.panel.resize(width, height)
        below = y + (self.anchor.height if self.anchor else 1)
        self.panel.move(max(area.x, min(x + 16 - width, area.x + area.width - width)),
                        max(area.y, below if below + height <= area.y + area.height else y - height))

    def label(self, parent, value, style=None):
        label = Gtk.Label(label=value, xalign=0)
        label.set_ellipsize(Pango.EllipsizeMode.END)
        label.set_max_width_chars(36)
        if style:
            label.get_style_context().add_class(style)
        parent.pack_start(label, False, False, 0)
        return label

    def button(self, parent, text, fn, icon=None, end=False):
        button = Gtk.Button(label=None if icon else text, relief=Gtk.ReliefStyle.NONE)
        if icon:
            button.add(Gtk.Image.new_from_icon_name(icon, Gtk.IconSize.MENU))
            button.set_tooltip_text(text)
            button.get_accessible().set_name(text)
        button.connect("clicked", fn)
        (parent.pack_end if end else parent.pack_start)(button, False, False, 0)
        return button

    def render(self, settings):
        self.settings = settings
        for child in self.page.get_children():
            child.destroy()
        header = Gtk.Box(spacing=8)
        self.page.add(header)
        if settings:
            self.button(header, "Back", lambda *_: self.render(False), "go-previous-symbolic")
        else:
            header.add(Gtk.Image.new_from_icon_name("video-display-symbolic", Gtk.IconSize.MENU))
            self.button(header, "Settings", lambda *_: self.render(True), "preferences-system-symbolic", True)
        self.label(header, "Settings" if settings else "ReelSignal", "heading")
        if settings:
            self.build_settings()
        else:
            card = Gtk.Box(spacing=12)
            card.get_style_context().add_class(Gtk.STYLE_CLASS_VIEW)
            self.page.add(card)
            self.poster = Gtk.Image(margin=8)
            self.poster.set_size_request(60, 90)
            card.add(self.poster)
            info = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4, valign=Gtk.Align.CENTER, margin_end=10)
            card.pack_start(info, True, True, 0)
            self.eyebrow = self.label(info, "", "muted")
            self.title = self.label(info, "", "heading")
            self.detail = self.label(info, "", "muted")
            self.progress = Gtk.ProgressBar()
            info.add(self.progress)
            self.time_left = self.label(info, "", "muted")
            self.open_button = self.button(header, "Open playing title", self.open_title, "go-jump-symbolic", True)
        self.page.add(Gtk.Separator())
        foot = Gtk.Box(spacing=6)
        self.page.add(foot)
        self.status_label = self.label(foot, "", "muted")
        self.button(foot, "Quit ReelSignal", self.quit_engine, "system-shutdown-symbolic", True)
        self.page.show_all()
        self.paint()
        if settings:
            self.paint_update_status()
        self.position_panel()

    def build_settings(self):
        self.connections = Gtk.Expander(label="Connections")
        self.page.add(self.connections)
        rows = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4, margin=6)
        self.connections.add(rows)
        self.connection_buttons = {}
        for service in ("Trakt", "Plex", "Jellyfin"):
            row = Gtk.Box(spacing=6)
            rows.add(row)
            mark = DIRECTORY / (service.lower() + ".svg")
            if mark.is_file():
                try:
                    image = GdkPixbuf.Pixbuf.new_from_file_at_scale(str(mark), 18, 18, True)
                except GLib.Error:
                    # Minimal GTK installs can lack the optional SVG loader.
                    pass
                else:
                    row.add(Gtk.Image.new_from_pixbuf(image))
            self.label(row, service)
            self.connection_buttons[service] = self.button(row, "", lambda b, s=service: self.connection_clicked(b, s, s.lower()), end=True)
        self.quick_connect = self.label(rows, "", "muted")
        self.source_row = Gtk.Box(spacing=8)
        self.page.add(self.source_row)
        self.label(self.source_row, "Playback source")
        self.source = Gtk.ComboBoxText()
        self.source_row.pack_end(self.source, False, False, 0)
        self.source.connect("changed", lambda combo: self.send("source", source=combo.get_active_id() or "") if not self.switching else None)
        self.sources = None
        self.button(self.page, "Artwork and ratings", self.edit_metadata)
        self.button(self.page, "Discord application IDs", lambda *_: self.prompt("Discord application IDs", "discordIDs", (
            ("Movie application ID", "movie", False), ("TV application ID", "series", False))))
        self.sharing = Gtk.CheckButton(label="Share on Discord")
        self.sharing.connect("toggled", self.sharing_changed)
        self.page.add(self.sharing)
        updates = Gtk.Box(spacing=8)
        self.page.add(updates)
        self.update_button = self.button(updates, "Check for Updates", self.check_updates)
        self.update_label = self.label(updates, "", "muted")
        self.download_button = self.button(updates, "Install Update", self.open_update, end=True)
        self.paint_update_status()
        self.button(self.page, "View Log", self.show_log)
        login = Gtk.CheckButton(label="Launch at login")
        login.set_active(self.autostart.is_file())
        login.connect("toggled", self.login_changed)
        self.page.add(login)
        self.connections.connect_after("notify::expanded", lambda *_: GLib.idle_add(self.position_panel))

    def show_log(self, *_):
        self.close_panel()
        state_home = Path(os.environ.get("XDG_STATE_HOME") or "")
        if not state_home.is_absolute():
            state_home = Path.home() / ".local/state"
        directory = state_home / "reelsignal"
        dialog = Gtk.Dialog(title="ReelSignal Log")
        dialog.set_default_size(680, 400)
        dialog.add_button("Close", Gtk.ResponseType.CLOSE)
        dialog.connect("response", lambda window, _: window.destroy())

        content = dialog.get_content_area()
        content.set_border_width(12)
        content.set_spacing(8)
        tools = Gtk.Box(spacing=8)
        content.pack_start(tools, False, False, 0)
        history = Gtk.ComboBoxText()
        history.append("reelsignal.log", "Current")
        history.append("reelsignal.old.log", "Previous")
        history.set_active(0)
        tools.pack_start(history, False, False, 0)
        scroller = Gtk.ScrolledWindow(shadow_type=Gtk.ShadowType.IN)
        view = Gtk.TextView(editable=False, monospace=True, cursor_visible=False)
        view.set_left_margin(10)
        view.set_right_margin(10)
        scroller.add(view)
        content.pack_start(scroller, True, True, 0)
        buffer = view.get_buffer()

        def reload(*_):
            try:
                contents = (directory / history.get_active_id()).read_text(errors="replace")
            except OSError:
                contents = ""
            buffer.set_text(contents or "No entries in this log.")
            copy.set_sensitive(bool(contents))

        def copy_log(*_):
            Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD).set_text(
                buffer.get_text(buffer.get_start_iter(), buffer.get_end_iter(), True), -1)

        copy = self.button(tools, "Copy", copy_log, end=True)
        self.button(tools, "Refresh", reload, end=True)
        history.connect("changed", reload)
        reload()
        dialog.show_all()

    def paint_update_status(self):
        busy = self.checking_updates or self.installing_update
        self.update_button.set_sensitive(not busy)
        self.update_label.set_text(self.update_status)
        self.update_label.set_tooltip_text(self.update_status)
        self.download_button.set_visible(self.update is not None and not busy)
        self.download_button.set_label("Install Update" if self.update and self.update["digest"] else "Download Update")

    def initial_update_check(self):
        self.check_updates()
        return False

    def periodic_update_check(self):
        self.check_updates()
        return not self.quitting

    def show_updates(self, *_):
        if not self.panel.get_visible():
            self.toggle_panel(None)
        self.render(True)

    def check_updates(self, *_):
        if self.quitting or self.checking_updates or self.installing_update:
            return
        self.checking_updates = True
        self.update_status = "Checking…"
        self.update = None
        if self.settings and self.panel.get_visible():
            self.paint_update_status()
        threading.Thread(target=self.find_update, daemon=True).start()

    def find_update(self):
        architecture = {"aarch64": "arm64", "x86_64": "x64"}.get(platform.machine())
        try:
            request = urllib.request.Request(RELEASES, headers={"Accept": "application/vnd.github+json"})
            with urllib.request.urlopen(request, timeout=10) as response:
                releases = json.load(response)
            downloads = []
            for release in releases:
                version = re.fullmatch(r"v(\d+)\.(\d+)\.(\d+)", release["tag_name"])
                if not version or release["draft"] or release["prerelease"]:
                    continue
                for asset in release["assets"]:
                    tag = release["tag_name"]
                    number = tag[1:]
                    names = (f"ReelSignal-{number}-linux-{architecture}.tar.gz", f"ReelSignal-linux-{architecture}.tar.gz")
                    if not architecture or asset["name"] not in names:
                        continue
                    url = f"{RELEASE_DOWNLOADS}/{tag}/{asset['name']}"
                    digest = asset.get("digest") or ""
                    size = asset.get("size")
                    managed_install = DIRECTORY == Path(GLib.get_user_data_dir()) / "reelsignal-app"
                    verified = (managed_install and re.fullmatch(r"sha256:[0-9a-f]{64}", digest) and
                                isinstance(size, int) and 0 < size <= MAX_UPDATE_BYTES)
                    update = {"url": url, "digest": digest if verified else None,
                              "size": size, "version": number, "directory": f"ReelSignal-linux-{architecture}"}
                    downloads.append((tuple(map(int, version.groups())), update))
            latest, update = max(downloads, key=lambda entry: entry[0], default=(VERSION, None))
            if latest > VERSION:
                GLib.idle_add(self.finish_update_check, "Update available", update)
            else:
                status = "Up to date" if downloads else "No Linux release yet"
                GLib.idle_add(self.finish_update_check, status)
        except (OSError, ValueError, KeyError, TypeError):
            GLib.idle_add(self.finish_update_check, "Check failed")

    def finish_update_check(self, status, update=None):
        self.checking_updates = False
        self.update_status = status
        self.update = update
        if status == "Check failed":
            self.send("updateCheckFailed")
        if update and update["version"] != self.notified_update and not self.quitting:
            self.send("updateAvailable")
            self.notified_update = update["version"]
            notification = Gio.Notification.new("ReelSignal update available")
            notification.set_body(f"Version {update['version']} is ready. Open Settings to update.")
            notification.set_default_action("app.updates")
            self.send_notification("update-available", notification)
        if self.settings and self.panel.get_visible():
            self.paint_update_status()

    def open_update(self, *_):
        if not self.update or self.installing_update:
            return
        if not self.update["digest"]:
            self.close_panel()
            self.handle_event({"url": self.update["url"]})
            return
        self.installing_update = True
        self.update_status = "Installing…"
        self.paint_update_status()
        threading.Thread(target=self.install_update, args=(self.update,), daemon=True).start()

    def install_update(self, update):
        try:
            with tempfile.TemporaryDirectory(prefix=".reelsignal-update-", dir=DIRECTORY.parent) as workspace:
                archive = Path(workspace) / "update.tar.gz"
                staged = Path(workspace) / "app"
                self.download_update(update, archive)
                self.stage_update(update, archive, staged)
                self.replace_installation(staged)
        except (OSError, ValueError, tarfile.TarError) as error:
            GLib.idle_add(self.finish_install, str(error))
            return
        GLib.idle_add(self.finish_install, None)

    def download_update(self, update, destination):
        digest = hashlib.sha256()
        total = 0
        with urllib.request.urlopen(update["url"], timeout=30) as response, destination.open("wb") as output:
            while chunk := response.read(1024 * 1024):
                total += len(chunk)
                if total > update["size"]:
                    raise ValueError("The download exceeded the expected size.")
                digest.update(chunk)
                output.write(chunk)
        if total != update["size"] or "sha256:" + digest.hexdigest() != update["digest"]:
            raise ValueError("The update download failed verification.")

    def stage_update(self, update, archive, staged):
        required = {"reelsignal.py": 0o755, "reelsignal-engine": 0o755, "reelsignal.svg": 0o644, "version": 0o644}
        optional = {"install.sh": 0o755, "README.md": 0o644, "LICENSE": 0o644, "tmdb-read-token": 0o600,
                    "trakt.svg": 0o644, "plex.svg": 0o644, "jellyfin.svg": 0o644}
        files = required | optional
        staged.mkdir()
        total = 0
        with tarfile.open(archive, "r:gz") as package:
            for member in package:
                path = Path(member.name)
                if path.parts == (update["directory"],) and member.isdir():
                    continue
                if len(path.parts) != 2 or path.parts[0] != update["directory"] or not member.isfile():
                    raise ValueError("The update archive contains an unexpected entry.")
                total += member.size
                if path.name not in files or total > MAX_UPDATE_BYTES:
                    raise ValueError("The update archive contains an unexpected file or size.")
                destination = staged / path.name
                with package.extractfile(member) as source, destination.open("xb") as output:
                    shutil.copyfileobj(source, output)
                destination.chmod(files[path.name])
        if not all((staged / name).is_file() for name in required):
            raise ValueError("The update archive is missing required files.")
        if (staged / "version").read_text().strip() != update["version"]:
            raise ValueError("The update archive version does not match the release.")

    def replace_installation(self, staged):
        # Exchange directories atomically so an interruption cannot leave a partial installation.
        rename_exchange = ctypes.CDLL(None, use_errno=True).renameat2
        rename_exchange.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint]
        at_fdcwd = -100
        if rename_exchange(at_fdcwd, os.fsencode(staged), at_fdcwd, os.fsencode(DIRECTORY), 2) != 0:
            raise OSError(ctypes.get_errno(), "Could not replace the installed app. Download the update manually.")

    def finish_install(self, error):
        self.installing_update = False
        if error:
            self.send("updateInstallFailed")
            self.update_status = "Install failed"
            self.update["digest"] = None
            if self.settings and self.panel.get_visible():
                self.paint_update_status()
            self.show_error(error)
            return
        self.restart_after_update = True
        self.quit_engine()

    def login_changed(self, button):
        try:
            if button.get_active():
                desktop = Path(GLib.get_user_data_dir()) / "applications" / (APP_ID + ".desktop")
                self.autostart.parent.mkdir(parents=True, exist_ok=True)
                self.autostart.write_bytes(desktop.read_bytes())
            else:
                self.autostart.unlink(missing_ok=True)
        except OSError as error:
            self.show_error(str(error))

    def open_title(self, *_):
        if self.state.get("link"):
            self.close_panel()
            self.handle_event({"url": self.state["link"]})

    def send(self, action, **values):
        if self.process is None:
            return
        try:
            self.process.stdin.write(json.dumps({"action": action, "values": values}) + "\n")
            self.process.stdin.flush()
        except (BrokenPipeError, OSError):
            if self.quitting:
                return
            self.show_error("The playback engine stopped.")

    def read_events(self):
        for line in self.process.stdout:
            try:
                event = json.loads(line)
            except ValueError:
                continue
            GLib.idle_add(self.handle_event, event)
        GLib.idle_add(self.engine_exited)

    def engine_exited(self):
        if not self.quitting:
            self.show_error("The playback engine stopped.")

    def quit_engine(self, *_):
        if self.quitting or self.installing_update:
            return
        self.quitting = True
        self.close_panel()
        if self.process is None or self.process.poll() is not None:
            self.quit()
            return
        self.send("quit")
        threading.Thread(target=self.wait_for_shutdown, args=(self.process,), daemon=True).start()

    def wait_for_shutdown(self, process):
        # Give Discord a chance to clear presence before stopping an unresponsive engine.
        try:
            process.wait(timeout=2)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
        GLib.idle_add(self.quit)

    def handle_event(self, event):
        if self.quitting:
            return
        if "error" in event:
            self.show_error(event["error"])
        elif "url" in event:
            try:
                Gio.AppInfo.launch_default_for_uri(event["url"], None)
            except GLib.Error as error:
                self.show_error(str(error))
        elif "state" in event:
            self.update_state(event["state"])

    def show_error(self, message):
        self.close_panel()
        dialog = Gtk.MessageDialog(modal=True,
                                   message_type=Gtk.MessageType.ERROR,
                                   buttons=Gtk.ButtonsType.CLOSE, text=message)
        dialog.connect("response", lambda dialog, _: dialog.destroy())
        dialog.show()

    def update_state(self, state):
        self.state = state
        if self.panel.get_visible():
            self.paint()

    def paint(self):
        state = self.state
        sources = state.get("sources", [])
        if self.settings:
            self.status_label.set_text("v" + ".".join(map(str, VERSION)) + " · Linux preview")
            self.switching = True
            if self.sources != sources:
                self.sources = list(sources)
                self.source.remove_all()
                for name in ["", *sources]:
                    self.source.append(name, name or "Automatic")
            self.source.set_active_id(state.get("source", ""))
            self.source_row.set_visible(len(sources) > 1)
            self.sharing.set_active(not state.get("paused", False))
            self.switching = False
            for name, button in self.connection_buttons.items():
                pending = name == "Jellyfin" and state.get("jellyfinPending")
                button.set_label("Disconnect" if name in sources else "Cancel" if pending else "Connect")
            code = state.get("code")
            message = f"Quick Connect code: {code}" if code else state.get("jellyfinError")
            if not message and state.get("jellyfinPending"):
                message = "Connecting…"
            message = message or ""
            self.quick_connect.set_text(message)
            self.quick_connect.set_visible(bool(message))
            return
        title = state.get("title")
        self.eyebrow.set_text("Now watching" if title else "Playback")
        self.title.set_text(title or state.get("status", "Checking playback…"))
        self.title.set_tooltip_text(self.title.get_text())
        self.detail.set_text(state.get("detail", ""))
        self.detail.set_visible(bool(state.get("detail")))
        self.open_button.set_visible(bool(state.get("link")))
        left = state.get("remaining", 0)
        duration = state.get("duration", 0)
        self.progress.set_fraction(max(0, min(1, 1 - left / duration)) if duration else 0)
        self.progress.set_visible(bool(title and duration))
        self.time_left.set_text(f"{left // 60}:{left % 60:02d} left")
        self.time_left.set_visible(bool(title))
        services = [s for s in ("Trakt", "Plex", "Jellyfin") if s in sources] + ["Discord"]
        statuses = [s + " " + state.get(s.lower(), "Checking").lower() for s in services]
        self.status_label.set_text("   ".join(("● " if state.get(s.lower()) == "Connected" else "○ ") + s for s in services))
        self.status_label.set_tooltip_text(" · ".join(statuses))
        url = state.get("poster")
        if url != self.poster_url:
            self.poster_url = url
            self.poster_pixbuf = None
            self.poster_retry_after = 0
        if url and self.poster_retry_after is not None and time.monotonic() >= self.poster_retry_after:
            self.poster_retry_after = None
            threading.Thread(target=self.fetch_poster, args=(url,), daemon=True).start()
        issue = state.get("artworkIssue")
        if url and self.poster_pixbuf is None and self.poster_retry_after:
            issue = "Could not load the poster. ReelSignal will retry."
        self.poster.set_tooltip_text(issue)
        if self.poster_pixbuf:
            self.poster.set_from_pixbuf(self.poster_pixbuf)
        else:
            self.poster.set_from_icon_name("video-x-generic-symbolic", Gtk.IconSize.DIALOG)

    def fetch_poster(self, url):
        try:
            with urllib.request.urlopen(url, timeout=8) as response:
                loader = GdkPixbuf.PixbufLoader()
                loader.set_size(60, 90)
                loader.write(response.read(8 * 1024 * 1024))
                loader.close()
                pixbuf = loader.get_pixbuf()
        except (OSError, GLib.Error, ValueError):
            pixbuf = None

        def loaded():
            if self.poster_url == url:
                self.poster_pixbuf = pixbuf
                if pixbuf is None:
                    self.poster_retry_after = time.monotonic() + 15
                if self.panel.get_visible() and not self.settings:
                    self.paint()
        GLib.idle_add(loaded)

    def connection_clicked(self, _, service, action):
        if service in self.state.get("sources", []):
            self.send("disconnect" + service)
        elif service == "Jellyfin" and self.state.get("jellyfinPending"):
            self.send("cancelJellyfin")
        elif service == "Trakt":
            self.close_panel()
            self.send(action)
        elif service == "Plex":
            self.prompt("Connect Plex", action, (
                ("Server URL", "server", False), ("Plex username", "username", False),
                ("Plex token", "token", True),
            ))
        else:
            self.prompt("Connect Jellyfin", action, (
                ("Server", "server", False), ("Username", "username", False), ("Password", "password", True),
            ))

    def prompt(self, title, action, fields):
        self.close_panel()
        dialog = Gtk.Dialog(title=title, modal=True)
        dialog.add_button("Cancel", Gtk.ResponseType.CANCEL)
        if action == "jellyfin":
            dialog.add_button("Quick Connect", Gtk.ResponseType.APPLY)
            dialog.add_button("Sign In", Gtk.ResponseType.OK)
        else:
            dialog.add_button("Continue", Gtk.ResponseType.OK)
        grid = Gtk.Grid(column_spacing=12, row_spacing=10, margin=18)
        dialog.get_content_area().add(grid)
        entries = {}
        for row, (label, name, secret) in enumerate(fields):
            entry = Gtk.Entry(visibility=not secret)
            if action == "metadata" and name == "tmdb":
                if os.environ.get("REELSIGNAL_TMDB_KEY") or TMDB_CREDENTIAL.is_file():
                    entry.set_placeholder_text("Bundled key available")
            if action == "discordIDs":
                entry.set_text(self.state.get(name + "ID", ""))
            caption = Gtk.Label(label=label, xalign=0)
            caption.set_mnemonic_widget(entry)
            grid.attach(caption, 0, row, 1, 1)
            grid.attach(entry, 1, row, 1, 1)
            entries[name] = entry

        if action == "jellyfin":
            entries["server"].set_placeholder_text("jellyfin.example.com")

            def check_jellyfin_fields(*_):
                has_server = bool(entries["server"].get_text().strip())
                has_username = bool(entries["username"].get_text().strip())
                dialog.set_response_sensitive(Gtk.ResponseType.APPLY, has_server)
                dialog.set_response_sensitive(Gtk.ResponseType.OK, has_server and has_username)

            entries["server"].connect("changed", check_jellyfin_fields)
            entries["username"].connect("changed", check_jellyfin_fields)
            check_jellyfin_fields()

        def submit(dialog, response):
            if response == Gtk.ResponseType.APPLY and action == "jellyfin":
                self.send(action, server=entries["server"].get_text())
            elif response == Gtk.ResponseType.OK:
                values = {name: entry.get_text() for name, entry in entries.items()}
                if action == "jellyfin":
                    values["username"] = values["username"].strip()
                self.send(action, **values)
            dialog.destroy()

        dialog.connect("response", submit)
        dialog.show_all()

    def edit_metadata(self, *_):
        self.prompt("Replace artwork and ratings keys", "metadata",
                    (("OMDb API key", "omdb", True), ("TMDB API key", "tmdb", True)))

    def sharing_changed(self, toggle):
        if not self.switching:
            self.send("resume" if toggle.get_active() else "pause")


if __name__ == "__main__":
    app = ReelSignal()
    status = app.run(sys.argv)
    if app.restart_after_update:
        os.execv(sys.executable, [sys.executable, str(DIRECTORY / "reelsignal.py")])
    sys.exit(status)

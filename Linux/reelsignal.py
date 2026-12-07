#!/usr/bin/python3
import json
import subprocess
import sys
import threading
from pathlib import Path

import gi

gi.require_version("Gtk", "3.0")
from gi.repository import Gio, GLib, Gtk

try:
    gi.require_version("AyatanaAppIndicator3", "0.1")
    from gi.repository import AyatanaAppIndicator3
except (ImportError, ValueError):
    AyatanaAppIndicator3 = None

APP_ID = "org.valhalladev.ReelSignal"
DIRECTORY = Path(__file__).resolve().parent


class ReelSignal(Gtk.Application):
    def __init__(self):
        super().__init__(application_id=APP_ID, flags=Gio.ApplicationFlags.HANDLES_COMMAND_LINE)
        self.state = {}
        self.process = None
        self.indicator = None
        self.switching = False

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
            self.process = subprocess.Popen(
                [DIRECTORY / "reelsignal-engine"], stdin=subprocess.PIPE,
                stdout=subprocess.PIPE, text=True, bufsize=1,
            )
        except OSError as error:
            self.show_error(str(error))
            return
        threading.Thread(target=self.read_events, daemon=True).start()

    def build_tray(self):
        self.menu = Gtk.Menu()

        def item(menu, label, callback=None, *args):
            row = Gtk.MenuItem(label=label)
            menu.append(row)
            if callback:
                row.connect("activate", callback, *args)
            return row

        def submenu(menu, label):
            row = item(menu, label)
            child = Gtk.Menu()
            row.set_submenu(child)
            return row, child

        self.title = item(self.menu, "Checking playback…", self.open_title)
        self.detail = item(self.menu, "")
        self.detail.set_sensitive(False)
        self.discord = item(self.menu, "Discord · Checking…")
        self.discord.set_sensitive(False)
        self.menu.append(Gtk.SeparatorMenuItem())
        _, settings = submenu(self.menu, "Settings")
        _, connections = submenu(settings, "Connections")
        self.connection_buttons = {}
        for service in ("Trakt", "Plex", "Jellyfin"):
            self.connection_buttons[service] = item(
                connections, service, self.connection_clicked, service, service.lower()
            )
        self.quick_connect = item(connections, "")
        self.quick_connect.set_sensitive(False)
        self.source_row, self.source_menu = submenu(settings, "Playback source")
        self.sources = None
        item(settings, "Artwork and ratings…", self.edit_metadata)
        settings.append(Gtk.SeparatorMenuItem())
        self.sharing = Gtk.CheckMenuItem(label="Share on Discord")
        self.sharing.connect("toggled", self.sharing_changed)
        settings.append(self.sharing)
        item(self.menu, "Quit ReelSignal", self.quit_engine)
        self.menu.show_all()
        for row in (self.detail, self.quick_connect, self.source_row):
            row.hide()

        if AyatanaAppIndicator3 is not None:
            self.indicator = AyatanaAppIndicator3.Indicator.new(
                APP_ID, str(DIRECTORY / "reelsignal.svg"),
                AyatanaAppIndicator3.IndicatorCategory.APPLICATION_STATUS,
            )
            self.indicator.set_menu(self.menu)
            self.indicator.set_status(AyatanaAppIndicator3.IndicatorStatus.ACTIVE)
        else:
            self.indicator = Gtk.StatusIcon.new_from_file(str(DIRECTORY / "reelsignal.svg"))
            self.indicator.set_tooltip_text("ReelSignal")
            self.indicator.connect("activate", lambda icon: self.popup(icon, 1, Gtk.get_current_event_time()))
            self.indicator.connect("popup-menu", self.popup)

    def popup(self, icon, button, timestamp):
        self.menu.popup(None, None, Gtk.StatusIcon.position_menu, icon, button, timestamp)

    def open_title(self, *_):
        if self.state.get("link"):
            self.handle_event({"url": self.state["link"]})

    def send(self, action, **values):
        if self.process is None:
            return
        try:
            self.process.stdin.write(json.dumps({"action": action, "values": values}) + "\n")
            self.process.stdin.flush()
        except (BrokenPipeError, OSError):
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
        if getattr(self, "quitting", False):
            self.quit()
        else:
            self.show_error("The playback engine stopped.")

    def quit_engine(self, *_):
        self.quitting = True
        if self.process is None or self.process.poll() is not None:
            self.quit()
        else:
            self.send("quit")

    def handle_event(self, event):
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
        dialog = Gtk.MessageDialog(modal=True,
                                   message_type=Gtk.MessageType.ERROR,
                                   buttons=Gtk.ButtonsType.CLOSE, text=message)
        dialog.connect("response", lambda dialog, _: dialog.destroy())
        dialog.show()

    def update_state(self, state):
        self.state = state
        self.title.set_label(state.get("title", state["status"]))
        detail = state.get("detail", "")
        if "remaining" in state:
            minutes, seconds = divmod(state["remaining"], 60)
            detail += f"  ·  {minutes}:{seconds:02d} left"
        self.title.set_sensitive(bool(state.get("link")))
        self.detail.set_label(detail)
        self.detail.set_visible(bool(detail))
        self.discord.set_label("Discord · " + state["discord"])
        sources = state["sources"]
        for service, button in self.connection_buttons.items():
            label = "Disconnect" if service in sources else "Connect"
            if service == "Jellyfin" and state["jellyfinPending"]:
                label = "Cancel"
            button.set_label(f"{service} · {label}")

        code = state.get("code")
        self.quick_connect.set_label(
            f"Approve code {code} in Jellyfin Quick Connect." if code
            else "Requesting a Quick Connect code…" if state["jellyfinPending"]
            else state.get("jellyfinError", "")
        )
        self.quick_connect.set_visible(bool(self.quick_connect.get_label()))
        self.switching = True
        if self.sources != sources:
            self.sources = list(sources)
            for row in self.source_menu.get_children():
                row.destroy()
            self.source_items = {}
            group = None
            for name in ["", *sources]:
                row = Gtk.RadioMenuItem.new_with_label_from_widget(group, name or "Automatic")
                group = row
                row.connect("toggled", self.source_changed, name)
                self.source_menu.append(row)
                self.source_items[name] = row
            self.source_menu.show_all()
        self.source_items.get(state["source"], self.source_items[""]).set_active(True)
        self.source_row.set_visible(len(sources) > 1)
        self.sharing.set_active(not state["paused"])
        self.switching = False

    def connection_clicked(self, _, service, action):
        if service in self.state.get("sources", []):
            self.send("disconnect" + service)
        elif service == "Jellyfin" and self.state.get("jellyfinPending"):
            self.send("cancelJellyfin")
        elif service == "Trakt":
            self.send(action)
        elif service == "Plex":
            self.prompt("Connect Plex", action, (
                ("Server URL", "server", False), ("Plex username", "username", False),
                ("Plex token", "token", True),
            ))
        else:
            self.prompt("Connect Jellyfin", action, (("Server URL", "server", False),))

    def prompt(self, title, action, fields):
        dialog = Gtk.Dialog(title=title, modal=True)
        dialog.add_buttons("Cancel", Gtk.ResponseType.CANCEL, "Continue", Gtk.ResponseType.OK)
        grid = Gtk.Grid(column_spacing=12, row_spacing=10, margin=18)
        dialog.get_content_area().add(grid)
        entries = {}
        for row, (label, name, secret) in enumerate(fields):
            entry = Gtk.Entry(visibility=not secret)
            caption = Gtk.Label(label=label, xalign=0)
            caption.set_mnemonic_widget(entry)
            grid.attach(caption, 0, row, 1, 1)
            grid.attach(entry, 1, row, 1, 1)
            entries[name] = entry

        def submit(dialog, response):
            if response == Gtk.ResponseType.OK:
                self.send(action, **{name: entry.get_text() for name, entry in entries.items()})
            dialog.destroy()

        dialog.connect("response", submit)
        dialog.show_all()

    def edit_metadata(self, *_):
        self.prompt("Replace artwork and ratings keys", "metadata",
                    (("OMDb API key", "omdb", True), ("TMDB API key", "tmdb", True)))

    def source_changed(self, row, source):
        if row.get_active() and not self.switching:
            self.send("source", source=source)

    def sharing_changed(self, toggle):
        if not self.switching:
            self.send("resume" if toggle.get_active() else "pause")


if __name__ == "__main__":
    sys.exit(ReelSignal().run(sys.argv))

#!/usr/bin/python3
import json
import subprocess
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
        self.window = None
        self.switching = False

    def do_command_line(self, command_line):
        self.activate()
        args = command_line.get_arguments()[1:]
        if len(args) == 1 and args[0].startswith("reelsignal://trakt?"):
            self.send("callback", url=args[0])
        return 0

    def do_activate(self):
        if self.window is None:
            self.build_window()
            try:
                self.process = subprocess.Popen(
                    [DIRECTORY / "reelsignal-engine"], stdin=subprocess.PIPE,
                    stdout=subprocess.PIPE, text=True, bufsize=1,
                )
            except OSError as error:
                self.show_error(str(error))
            else:
                threading.Thread(target=self.read_events, daemon=True).start()
            self.build_tray()
        self.window.present()

    def build_window(self):
        self.window = Gtk.ApplicationWindow(application=self, title="ReelSignal")
        self.window.set_default_size(440, 440)
        self.window.connect("delete-event", self.on_window_close)
        header = Gtk.HeaderBar(title="ReelSignal", show_close_button=True)
        self.window.set_titlebar(header)

        self.pages = Gtk.Stack(transition_type=Gtk.StackTransitionType.CROSSFADE)
        header.set_custom_title(Gtk.StackSwitcher(stack=self.pages))
        self.window.add(self.pages)

        playback = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12, margin=24)
        self.pages.add_titled(playback, "playback", "Playback")
        symbol = Gtk.Image.new_from_icon_name("video-display-symbolic", Gtk.IconSize.DIALOG)
        playback.pack_start(symbol, False, False, 10)
        self.title = Gtk.Label(label="Checking playback…", wrap=True)
        self.title.get_style_context().add_class("title")
        playback.pack_start(self.title, False, False, 0)
        self.detail = Gtk.Label(wrap=True)
        self.detail.get_style_context().add_class("dim-label")
        playback.pack_start(self.detail, False, False, 0)
        self.services = Gtk.Label(xalign=0, wrap=True)
        playback.pack_end(self.services, False, False, 0)
        self.media_link = Gtk.LinkButton(label="Open title", uri="https://trakt.tv")
        self.media_link.set_no_show_all(True)
        playback.pack_start(self.media_link, False, False, 0)

        scroller = Gtk.ScrolledWindow()
        scroller.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.pages.add_titled(scroller, "settings", "Settings")
        settings = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10, margin=18)
        scroller.add(settings)
        self.connection_buttons = {}
        for service, action in (("Trakt", "trakt"), ("Plex", "plex"), ("Jellyfin", "jellyfin")):
            row = Gtk.Box(spacing=12)
            row.pack_start(Gtk.Label(label=service, xalign=0), True, True, 0)
            button = Gtk.Button(label="Connect")
            button.connect("clicked", self.connection_clicked, service, action)
            self.connection_buttons[service] = button
            row.pack_end(button, False, False, 0)
            settings.pack_start(row, False, False, 0)

        self.quick_connect = Gtk.Label(xalign=0, wrap=True, selectable=True)
        settings.pack_start(self.quick_connect, False, False, 0)
        self.source = Gtk.ComboBoxText()
        self.source.connect("changed", self.source_changed)
        settings.pack_start(self.source, False, False, 0)
        self.sources = None

        settings.pack_start(Gtk.Separator(), False, False, 0)
        sharing = Gtk.Box(spacing=12)
        sharing.pack_start(Gtk.Label(label="Share on Discord", xalign=0), True, True, 0)
        self.sharing = Gtk.Switch(active=True)
        self.sharing.connect("notify::active", self.sharing_changed)
        sharing.pack_end(self.sharing, False, False, 0)
        settings.pack_start(sharing, False, False, 0)

        artwork = Gtk.Button(label="Artwork and Ratings…")
        artwork.connect("clicked", self.edit_metadata)
        settings.pack_start(artwork, False, False, 0)
        quit_button = Gtk.Button(label="Quit ReelSignal")
        quit_button.connect("clicked", self.quit_engine)
        settings.pack_end(quit_button, False, False, 0)
        self.window.show_all()
        self.source.hide()

    def build_tray(self):
        if AyatanaAppIndicator3 is None:
            return
        self.indicator = AyatanaAppIndicator3.Indicator.new(
            APP_ID, "video-display", AyatanaAppIndicator3.IndicatorCategory.APPLICATION_STATUS
        )
        menu = Gtk.Menu()
        for text, action in (("Open ReelSignal", lambda _: self.window.present()),
                             ("Quit ReelSignal", self.quit_engine)):
            item = Gtk.MenuItem(label=text)
            item.connect("activate", action)
            menu.append(item)
        menu.show_all()
        self.indicator.set_menu(menu)
        self.indicator.set_status(AyatanaAppIndicator3.IndicatorStatus.ACTIVE)

    def on_window_close(self, *_):
        if self.indicator is not None:
            self.window.hide()
        else:
            self.quit_engine()
        return True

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
        dialog = Gtk.MessageDialog(transient_for=self.window, modal=True,
                                   message_type=Gtk.MessageType.ERROR,
                                   buttons=Gtk.ButtonsType.CLOSE, text=message)
        dialog.connect("response", lambda dialog, _: dialog.destroy())
        dialog.show()

    def update_state(self, state):
        self.state = state
        self.title.set_text(state.get("title", state["status"]))
        detail = state.get("detail", "")
        if "remaining" in state:
            minutes, seconds = divmod(state["remaining"], 60)
            detail += f"  ·  {minutes}:{seconds:02d} left"
        self.detail.set_text(detail)
        self.media_link.set_visible("link" in state)
        if "link" in state:
            self.media_link.set_uri(state["link"])
        self.services.set_text(
            "  ·  ".join(f"{service}  {state[service.lower()]}" for service in ("Discord", "Trakt", "Plex", "Jellyfin"))
        )
        sources = state["sources"]
        for service, button in self.connection_buttons.items():
            label = "Disconnect" if service in sources else "Connect"
            if service == "Jellyfin" and state["jellyfinPending"]:
                label = "Cancel"
            button.set_label(label)

        code = state.get("code")
        self.quick_connect.set_text(
            f"Approve code {code} in Jellyfin Quick Connect." if code
            else "Requesting a Quick Connect code…" if state["jellyfinPending"]
            else state.get("jellyfinError", "")
        )
        self.switching = True
        if self.sources != sources:
            self.sources = sources
            self.source.remove_all()
            self.source.append("", "Automatic source")
            for name in sources:
                self.source.append(name, name)
        self.source.set_active_id(state["source"])
        self.source.set_visible(len(sources) > 1)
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
        dialog = Gtk.Dialog(title=title, transient_for=self.window, modal=True)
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

    def source_changed(self, combo):
        if not self.switching:
            self.send("source", source=combo.get_active_id() or "")

    def sharing_changed(self, toggle, _):
        if not self.switching:
            self.send("resume" if toggle.get_active() else "pause")


if __name__ == "__main__":
    ReelSignal().run()

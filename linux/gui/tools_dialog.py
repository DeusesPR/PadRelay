"""On-demand Linux diagnostics, update checks and desktop sign-in preferences."""
import json
import time
from datetime import datetime
import players
import os
from pathlib import Path
import re
import threading
import urllib.request
from gi.repository import Gtk, GLib, Gio
from widgets import put, box, label, button, question
from profile_model import atomic

VERSION = (0, 3, 1)
PROJECT = "https://github.com/DeusesPR/PadRelay"
LINUX_NEXT_FILES = (
    "PadRelay-Next-linux-x86_64.deb",
    "PadRelay-Next-linux-x86_64.rpm",
    "PadRelay-Next-linux-x86_64.tar.gz",
)


def output_ready():
    return any(os.access(path, os.R_OK | os.W_OK) for path in ("/dev/uinput", "/dev/input/uinput"))


def newer(tags):
    versions = [tuple(map(int, m.groups())) for t in tags
                if (m := re.fullmatch(r"linux-v(\d+)\.(\d+)\.(\d+)", t))]
    return max([VERSION, *versions])


def newer_next(releases):
    best = None
    for r in releases:
        if not isinstance(r, dict) or r.get("draft") or r.get("prerelease"):
            continue
        tag = r.get("tag_name")
        if not isinstance(tag, str):
            continue
        m = re.fullmatch(r"padrelay-next-v?(\d+)\.(\d+)\.(\d+)", tag)
        if not m:
            continue
        ver = tuple(map(int, m.groups()))
        assets = r.get("assets")
        if not isinstance(assets, list):
            continue
        ok = False
        for a in assets:
            if not isinstance(a, dict):
                continue
            name = a.get("name")
            if name not in LINUX_NEXT_FILES:
                continue
            state = a.get("state", "")
            if state and state != "uploaded":
                continue
            if a.get("browser_download_url") == f"{PROJECT}/releases/download/{tag}/{name}":
                ok = True
                break
        if ok and (best is None or ver > best[0]):
            best = (ver, tag)
    return best


def check_updates(callback):
    def run():
        try:
            with urllib.request.urlopen("https://api.github.com/repos/DeusesPR/PadRelay/releases?per_page=100",
                                        timeout=8) as response:
                items = json.loads(response.read(5_000_000))
            legacy = newer([r["tag_name"] for r in items if not r.get("draft") and not r.get("prerelease")])
            next_rel = newer_next(items)
            result = (legacy, next_rel)
        except (OSError, ValueError, TypeError, KeyError):
            result = None
        GLib.idle_add(callback, result)
    threading.Thread(target=run, daemon=True).start()


def settings(parent, root):
    dialog = Gtk.Dialog(title="Updates & startup", transient_for=parent, modal=True)
    dialog.add_button("Close", Gtk.ResponseType.CLOSE)
    content = put(dialog.get_content_area(), box(True, 14, 22))
    def firmware():
        if not question(parent=dialog, title="Open Steam Settings?", text="Choose Controller in Steam to check for controller and puck firmware updates.", accept="Open Steam"):
            return
        try:
            Gio.AppInfo.launch_default_for_uri("steam://open/settings", None)
        except GLib.Error:
            parent.info("Steam is unavailable", "Open Steam Settings → Controller to check for controller or puck firmware.")
    put(content, button("Controller & puck firmware in Steam", firmware))
    start = root.parent / "autostart/io.github.deusespr.padrelay.desktop"
    launcher = Path("/usr/bin/padrelay-gui")
    if launcher.is_file():
        login = put(content, Gtk.CheckButton.new_with_label("Start playing at sign-in"))
        login.set_active(start.exists())
        def toggle(widget):
            if widget.get_active():
                atomic(start, "[Desktop Entry]\nType=Application\nName=PadRelay\nExec=/usr/bin/padrelay-gui --play\n")
            else:
                start.unlink(missing_ok=True)
        login.connect("toggled", toggle)
    put(content, Gtk.Separator())
    put(content, label("PadRelay Legacy for Linux 0.3.1", "title"))
    status = put(content, label("Checks GitHub for Legacy and PadRelay 2 (Rust) updates. Downloads open in your browser.", "dim-label", True))
    auto = put(content, Gtk.CheckButton.new_with_label("Check GitHub automatically every 24 hours"))
    auto.set_active(parent.desktop.enabled())
    schedule = put(content, label(parent.desktop.schedule(), "small dim-label", True))
    def change_auto(widget):
        parent.desktop.set_auto(widget.get_active())
        schedule.set_text(parent.desktop.schedule())
    auto.connect("toggled", change_auto)
    def checked(result):
        if dialog.get_visible():
            check.set_sensitive(True)
            if result is None:
                status.set_text("Could not reach GitHub. Try again later.")
                download.hide()
                return
            legacy, next_rel = result
            if legacy > VERSION:
                tag = "linux-v" + ".".join(map(str, legacy))
                status.set_text("A PadRelay Legacy update is available.")
                download.set_label("View update")
                download.set_uri(PROJECT + "/releases/tag/" + tag)
                download.show()
            elif next_rel:
                ver, tag = next_rel
                ver_text = ".".join(map(str, ver))
                status.set_text(f"PadRelay {ver_text} (new Rust rewrite) is available. Legacy 0.3.1 is up to date — import profiles via Guide → Bring over Legacy profiles.")
                download.set_label(f"Download PadRelay {ver_text}")
                download.set_uri(f"{PROJECT}/releases/tag/{tag}")
                download.show()
            else:
                status.set_text("You're up to date.")
                download.hide()
    def check_now():
        check.set_sensitive(False)
        status.set_text("Checking GitHub…")
        check_updates(checked)
    check = put(content, button("Check for updates", check_now))
    download = put(content, Gtk.LinkButton.new_with_label(PROJECT, "View update"))
    dialog.show_all()
    download.hide()
    dialog.run()
    dialog.destroy()


class Desktop:
    def __init__(self, parent, config):
        self.window = parent
        self.opt_in = config / "automatic-checks"
        self.timestamp = config / "last-check"
        self.closed = False
        self.icon = Gtk.StatusIcon.new_from_pixbuf(parent.get_icon())
        self.icon.set_tooltip_text("PadRelay")
        self.icon.connect("activate", lambda *_: self.open())
        self.icon.connect("popup-menu", self.menu)
        self.announced_next = None
        self.timer = 0
        self.arm()

    def open(self):
        self.window.resume()
        self.window.present()

    def menu(self, icon, mouse, when):
        self.popup = Gtk.Menu()
        for title, action in (("Open PadRelay", self.open),
                              ("Player profiles…", lambda: players.choose(self.window)),
                              ("Settings…", self.show_settings),
                              ("Quit", self.window.close)):
            item = Gtk.MenuItem(label=title)
            item.connect("activate", lambda _, fn=action: fn())
            self.popup.append(item)
        self.popup.show_all()
        self.popup.popup(None, None, Gtk.StatusIcon.position_menu, icon, mouse, when)

    def show_settings(self):
        self.open()
        settings(self.window, self.opt_in.parent)

    def enabled(self):
        return self.opt_in.is_file()

    def set_auto(self, enabled):
        if enabled:
            atomic(self.opt_in, "1\n")
        else:
            self.opt_in.unlink(missing_ok=True)
        self.arm()

    def last_check(self):
        try:
            t = int(self.timestamp.read_text(encoding="ascii"))
            return t if 0 < t <= time.time() else 0
        except (OSError, ValueError):
            return 0

    def schedule(self):
        def fmt(t):
            return datetime.fromtimestamp(t).strftime("%x %H:%M")
        last = self.last_check()
        next_check = fmt(max(time.time()+30, last+86400)) if self.enabled() else "Off"
        return f"Last automatic check · {fmt(last) if last else 'Never'}\nNext check · {next_check}"

    def arm(self):
        if self.timer:
            GLib.source_remove(self.timer)
            self.timer = 0
        if self.enabled():
            delay = max(30, int(self.last_check()+86400-time.time()+1))
            self.timer = GLib.timeout_add_seconds(delay, self.due)

    def due(self):
        self.timer = 0
        if self.enabled():
            atomic(self.timestamp, str(int(time.time())))
            self.arm()
            check_updates(self.notify)

    def notify(self, result):
        if self.closed or not self.enabled() or result is None:
            return
        legacy, next_rel = result
        if legacy > VERSION:
            message = Gio.Notification.new("A PadRelay update is available")
            message.set_body("Open Settings to download Linux " + ".".join(map(str, legacy)))
            self.window.get_application().send_notification("linux-update", message)
        elif next_rel and next_rel[0] != self.announced_next:
            self.announced_next = next_rel[0]
            ver_text = ".".join(map(str, next_rel[0]))
            message = Gio.Notification.new(f"PadRelay {ver_text} is available")
            message.set_body("A new Rust rewrite of PadRelay is out. Open Settings to download it.")
            self.window.get_application().send_notification("linux-update", message)

    def close(self):
        self.closed = True
        if self.timer:
            GLib.source_remove(self.timer)
        self.icon.set_visible(False)

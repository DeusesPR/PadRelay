"""On-demand Linux diagnostics, update checks and desktop sign-in preferences."""
import json
import os
from pathlib import Path
import re
import threading
import urllib.request
from gi.repository import Gtk, GLib
from widgets import put, box, label, button
from profile_model import atomic

VERSION = (0, 2, 0)
PROJECT = "https://github.com/DeusesPR/PadRelay"


def output_ready():
    return any(os.access(path, os.R_OK | os.W_OK) for path in ("/dev/uinput", "/dev/input/uinput"))


def newer(tags):
    versions = [tuple(map(int, m.groups())) for t in tags
                if (m := re.fullmatch(r"linux-v(\d+)\.(\d+)\.(\d+)", t))]
    return max([VERSION, *versions])


def check_updates(callback):
    def run():
        try:
            with urllib.request.urlopen("https://api.github.com/repos/DeusesPR/PadRelay/releases?per_page=100",
                                        timeout=8) as response:
                items = json.loads(response.read(5_000_000))
            latest = newer([r["tag_name"] for r in items if not r["draft"]])
        except (OSError, ValueError, TypeError, KeyError):
            latest = None
        GLib.idle_add(callback, latest)
    threading.Thread(target=run, daemon=True).start()


def settings(parent, root):
    dialog = Gtk.Dialog(title="PadRelay settings", transient_for=parent, modal=True)
    dialog.add_button("Close", Gtk.ResponseType.CLOSE)
    content = put(dialog.get_content_area(), box(True, 14, 22))
    put(content, label("Controller setup", "title"))
    put(content, label("Xbox output permission granted" if output_ready() else
                       "Xbox output unavailable. Install the desktop package and restart Linux.",
                       "signal" if output_ready() else "accent", True))
    put(content, label("Connect with USB-C, a wireless puck or Bluetooth. Check live input in Test.", "dim-label", True))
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
    put(content, label("PadRelay for Linux 0.2.0", "title"))
    status = put(content, label("Checks GitHub for Linux releases. Downloads open in your browser.", "dim-label", True))
    def checked(result):
        if dialog.get_visible():
            check.set_sensitive(True)
            if result and result > VERSION:
                tag = "linux-v" + ".".join(map(str, result))
                status.set_text("An update is available.")
                download.set_uri(PROJECT + "/releases/tag/" + tag)
                download.show()
            else:
                status.set_text("You're up to date." if result else "Could not reach GitHub. Try again later.")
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

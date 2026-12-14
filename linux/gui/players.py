"""Session-only player choices. All game detection stays on this PC."""
import os

from gi.repository import Gtk
from profile_model import atomic
from widgets import box, put, combo, label, button


def foreground_pid():
    # X11 window properties are unavailable on most native Wayland desktops.
    if os.environ.get("WAYLAND_DISPLAY"):
        return None
    try:
        from Xlib import Xatom, display, error
    except ImportError:
        return None
    try:
        connection = display.Display()
        try:
            root = connection.screen().root
            prop = root.get_full_property(connection.intern_atom("_NET_ACTIVE_WINDOW"), Xatom.WINDOW)
            if not prop or not len(prop.value) or not prop.value[0]:
                return None
            window = connection.create_resource_object("window", prop.value[0])
            value = window.get_full_property(connection.intern_atom("_NET_WM_PID"), Xatom.CARDINAL)
            return int(value.value[0]) if value and len(value.value) else None
        finally:
            connection.close()
    except (error.XError, error.DisplayError, error.ConnectionClosedError, OSError):
        return None


def resolve(library, config, pins, pid, active, read):
    game = library.running(pid) if None in pins else ""
    paths = {}
    result = []
    for index, pin in enumerate(pins):
        key = game if pin is None else pin
        path = library.path(key) if key else config / "profile.conf"
        if not path.is_file():
            key, path = "", config / "profile.conf"
        if active[index] != key and path not in paths:
            paths[path] = read(path)
        result.append((key, paths.get(path) if active[index] != key else None))
    return result


def choose(parent):
    dialog = Gtk.Dialog(title="Player profiles", transient_for=parent, modal=True)
    dialog.add_button("Cancel", Gtk.ResponseType.CANCEL)
    dialog.add_button("Apply", Gtk.ResponseType.OK)
    content = put(dialog.get_content_area(), box(True, 14, 20))
    put(content, label("Player profiles", "title"))
    put(content, label("Automatic follows the game. Your choices last until you quit PadRelay.", "dim-label", True))
    choices = {"*": "Automatic", "": "Default profile"}
    choices.update({k: v for k, v in parent.library.profiles().items() if parent.library.path(k).is_file()})
    selectors = []
    for i, pin in enumerate(parent.pins):
        row = put(content, box())
        put(row, label(f"Pad {i+1}"), True)
        selectors.append(put(row, combo(choices, "*" if pin is None else pin, width=22)))
    put(content, button("All automatic", lambda: [w.set_active(0) for w in selectors], "flat"))
    dialog.show_all()
    if dialog.run() == Gtk.ResponseType.OK:
        parent.pins = [None if w.get_active_id() == "*" else w.get_active_id() for w in selectors]
    dialog.destroy()


def sync_calibration(root, temp):
    for i in range(1, 5):
        file = f"calibration{i}.txt"
        path = root / file
        if path.is_file() and path.stat().st_size <= 4096:
            atomic(temp / file, path.read_text(encoding="utf-8"))
        else:
            (temp / file).unlink(missing_ok=True)

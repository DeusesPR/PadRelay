#!/usr/bin/env python3
"""Verify Play at sign-in with a private X server, D-Bus and controller library."""

import argparse
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from desktop_linux import Window
from gi.repository import Gio, GLib
from Xlib import X

WATCHER = "org.kde.StatusNotifierWatcher"
HOST = "/StatusNotifierWatcher"
MENU = "com.canonical.dbusmenu"


class Panel(dbus.service.Object):
    def __init__(self, bus):
        bus.request_name(WATCHER, dbus.bus.NAME_FLAG_DO_NOT_QUEUE)
        super().__init__(bus, HOST)
        self.item = None
        self.visible = True

    @dbus.service.method(dbus.PROPERTIES_IFACE, in_signature="ss", out_signature="v")
    def Get(self, iface, key):
        if iface == WATCHER and key == "IsStatusNotifierHostRegistered":
            return dbus.Boolean(self.visible)
        raise dbus.exceptions.DBusException("Unknown property")

    @dbus.service.method(WATCHER, in_signature="s", out_signature="")
    def RegisterStatusNotifierItem(self, name):
        self.item = str(name)

    @dbus.service.signal(WATCHER, signature="")
    def StatusNotifierHostUnregistered(self):
        self.visible = False


def until(proc, description, check):
    context = GLib.MainContext.default()
    end = time.monotonic() + 10
    while time.monotonic() < end:
        if proc.poll() is not None:
            raise AssertionError(f"Editor closed while waiting for {description}")
        while context.pending():
            context.iteration(False)
        if result := check():
            return result
        time.sleep(0.015)
    raise AssertionError(f"Timed out waiting for {description}")


def configure(home, binary):
    # No services from the host session can be activated on this bus.
    config = home / "test.conf"
    config.write_text(
        """<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen>
        <auth>EXTERNAL</auth><policy context="default">
        <allow send_destination="*"/><allow receive_sender="*"/>
        <allow own="*"/></policy></busconfig>""",
        encoding="utf-8",
    )
    executable = home / "PadRelay Next 100%"
    shutil.copyfile(binary, executable)
    executable.chmod(0o700)
    fixture = Path(__file__).resolve().parents[1] / "tests/fixtures/fake_sdl.rs"
    subprocess.run(
        [
            "rustc",
            "--edition=2024",
            "--crate-type=cdylib",
            "--crate-name=sdl3",
            "-C",
            "panic=abort",
            str(fixture),
            "-o",
            str(home / "libSDL3.so.0"),
        ],
        cwd=home,
        check=True,
    )
    # Zero devices in all scenarios. Play cannot create a pad or send input.
    (home / "empty").write_text("poll 1000000000\nend\n", encoding="utf-8")
    return Window(executable, home, 1), config


def startup_toggle(app, proc, menu):
    entry = app.home / "autostart/padrelay-next.desktop"

    def enabled():
        return int(menu.GetProperty(7, "toggle-state", timeout=2)) == 1

    def toggle():
        menu.Event(7, "clicked", dbus.Int32(0, variant_level=1), 0, timeout=2)

    if enabled() or entry.exists():
        raise AssertionError("Sign-in was enabled by default")
    toggle()
    until(proc, "opt-in sign-in command", lambda: enabled() and entry.is_file())
    subprocess.run(["desktop-file-validate", entry], check=True, timeout=5)
    data = GLib.KeyFile.new()
    data.load_from_file(str(entry), GLib.KeyFileFlags.NONE)
    command = data.get_string("Desktop Entry", "Exec")
    if GLib.shell_parse_argv(command.replace("%%", "%"))[1] != [
        "/usr/bin/env",
        "--",
        str(app.exe),
        "--play",
    ]:
        raise AssertionError("The login command changed the path or options")
    if data.get_string("Desktop Entry", "TryExec") != str(app.exe):
        raise AssertionError("The desktop cannot detect an uninstalled copy")
    if not Gio.DesktopAppInfo.new_from_filename(str(entry)):
        raise AssertionError("The desktop rejected the saved command")
    # Ask GIO to evaluate a copy with a missing TryExec. No app is launched.
    data.set_string("Desktop Entry", "TryExec", str(app.home / "removed"))
    missing = app.home / "missing.desktop"
    data.save_to_file(str(missing))
    try:
        available = Gio.DesktopAppInfo.new_from_filename(str(missing))
    except TypeError:  # Some PyGObject versions throw when a constructor returns null.
        available = None
    if available:
        raise AssertionError("The desktop still offers the uninstalled app")
    toggle()
    until(proc, "disabled sign-in", lambda: not enabled() and not entry.exists())
    print("Sign-in toggle and desktop lookup passed")


def run(app, bus, action):
    # Drop the preceding scenario's intentional open and close events before
    # observing this launch. No other clients share the private desktop.
    app.d.sync()
    while app.d.pending_events():
        app.d.next_event()
    panel = Panel(bus)
    home = app.home
    env = app.env.copy()
    if action == "input failure":
        env["PADRELAY_SDL_SCRIPT"] = str(home / "missing-script")
    proc = app.app = subprocess.Popen(
        [app.exe, "--play"],
        cwd=home,
        env=env,
    )
    try:
        name = until(proc, "panel registration", lambda: panel.item)
        menu = dbus.Interface(bus.get_object(name, "/MenuBar"), MENU)

        def on():
            return int(menu.GetProperty(2, "toggle-state", timeout=2)) == 1

        if action != "input failure":
            until(proc, "PadRelay to turn on", on)
            # Catch even a brief flash during startup or a redundant login launch.
            subprocess.run(
                [app.exe, "--play"], cwd=home, env=app.env, check=True, timeout=8
            )
            app.d.sync()
            while app.d.pending_events():
                if app.d.next_event().type == X.MapNotify:
                    raise AssertionError(
                        "Sign-in mapped a window before the editor was requested"
                    )
            status = Path(f"/proc/{proc.pid}/status").read_text().splitlines()
            rss = next(line.split()[1] for line in status if line.startswith("VmRSS:"))
            print(
                f"Play started without a visible window. Editor RSS {int(rss) / 1024:.1f} MiB."
            )
            if action == "tray":
                startup_toggle(app, proc, menu)
                item = dbus.Interface(
                    bus.get_object(name, "/StatusNotifierItem"),
                    "org.kde.StatusNotifierItem",
                )
                item.Activate(0, 0, timeout=2)
            elif action == "shortcut":
                subprocess.run([app.exe], cwd=home, env=app.env, check=True, timeout=8)
            else:
                panel.StatusNotifierHostUnregistered()
        else:
            # A small notice says so. The window waits until it is asked for.
            def notice():
                for w in app.root.query_tree().children:
                    a = w.get_attributes()
                    if a.map_state == X.IsViewable:
                        if not a.override_redirect:
                            raise AssertionError("A failed start covered the screen")
                        return w
                return None

            until(proc, "a notice about the failed start", notice)
            subprocess.run([app.exe], cwd=home, env=app.env, check=True, timeout=8)

        def mapped():
            for w in app.root.query_tree().children:
                if (
                    w.get_attributes().map_state == X.IsViewable
                    and w.get_wm_name() == "PadRelay"
                ):
                    return w
            return None

        window = until(proc, f"an editor window after {action}", mapped)
        if action in ("tray", "shortcut"):
            # Xvfb has no window manager to focus the mapped window.
            window.set_input_focus(X.RevertToParent, X.CurrentTime)
            app.d.sync()
            time.sleep(0.25)
        if action == "panel loss":
            # Xvfb has no window manager. Observe the native minimize request.
            atom = app.d.intern_atom("WM_CHANGE_STATE")

            def minimize_requested():
                while app.d.pending_events():
                    event = app.d.next_event()
                    if (
                        event.type == X.ClientMessage
                        and event.client_type == atom
                        and event.data[1][0] == 3
                    ):
                        return True
                return False

            until(proc, "minimized taskbar fallback", minimize_requested)
        if not on():
            raise AssertionError(f"{action} turned PadRelay off")
        menu.Event(9, "clicked", dbus.Int32(0, variant_level=1), 0, timeout=2)
        if proc.wait(timeout=6):
            raise AssertionError("Tray Quit failed")
        app.app = None
        print(f"Sign-in and {action} passed")
    finally:
        app.stop()
        panel.remove_from_connection()
        bus.release_name(WATCHER)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("editor", type=Path)
    options = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="padrelay-login-") as folder:
        home = Path(folder)
        app, config = configure(home, options.editor)
        try:
            with subprocess.Popen(
                [
                    "dbus-daemon",
                    "--nofork",
                    "--print-address=1",
                    f"--config-file={config}",
                ],
                cwd=home,
                stdout=subprocess.PIPE,
                text=True,
            ) as daemon:
                try:
                    address = daemon.stdout.readline().strip()
                    if not address.startswith("unix:"):
                        raise AssertionError("Private session bus did not start")
                    app.env.update(
                        DBUS_SESSION_BUS_ADDRESS=address,
                        XDG_RUNTIME_DIR=folder,
                        XDG_SESSION_TYPE="x11",
                        PADRELAY_SDL_SCRIPT=str(home / "empty"),
                        SteamGameId="0",
                        SteamAppId="0",
                    )
                    app.root.change_attributes(event_mask=X.SubstructureNotifyMask)
                    bus = dbus.bus.BusConnection(address, mainloop=DBusGMainLoop())
                    for action in ("tray", "shortcut", "panel loss", "input failure"):
                        run(app, bus, action)
                    bus.close()
                finally:
                    daemon.terminate()
        finally:
            app.finish()


if __name__ == "__main__":
    main()

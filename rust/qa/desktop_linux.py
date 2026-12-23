"""Run the editor on a new Xvfb server with a private cookie and no TCP listener."""

import os
import secrets
import select
import socket
import struct
import subprocess
import time
from pathlib import Path

from Xlib import XK, X, Xatom, display
from Xlib.ext import xtest


def auth(cookie, number):
    """Xauthority FamilyLocal entry. The server reads the cookie before picking its number."""
    parts = (socket.gethostname().encode(), number, b"MIT-MAGIC-COOKIE-1", cookie)
    return struct.pack(">H", 256) + b"".join(
        struct.pack(">H", len(p)) + p for p in parts
    )


class Window:
    def __init__(self, exe, home, scale):
        self.home = Path(home)
        self.exe = Path(exe).resolve(strict=True)
        self.app = None
        rights = self.home / ".Xauthority"
        cookie = secrets.token_bytes(16)
        # WSLg mounts /tmp/.X11-unix read-only. Use a separate abstract
        # socket, well clear of the normal range of real display numbers.
        number = str(10000 + secrets.randbelow(30000)).encode()
        display_name = ":" + number.decode("ascii")
        rights.write_bytes(auth(cookie, number))
        read, write = os.pipe()
        try:
            self.server = subprocess.Popen(
                [
                    "Xvfb",
                    display_name,
                    "-nolisten",
                    "unix",
                    "-nolisten",
                    "tcp",
                    "-noreset",
                    "-displayfd",
                    str(write),
                    "-auth",
                    str(rights),
                    "-screen",
                    "0",
                    f"{max(3000, round(1360 * scale) + 40)}x{max(1900, round(810 * scale) + 40)}x24",
                ],
                pass_fds=(write,),
            )
        finally:
            os.close(write)
        try:
            if not select.select([read], [], [], 12)[0]:
                raise TimeoutError("Xvfb did not start")
            if os.read(read, 64).strip() != number:
                raise RuntimeError("Xvfb could not create the requested display")
            os.environ["XAUTHORITY"] = str(rights)
            self.d = display.Display(display_name)
            with socket.fromfd(
                self.d.fileno(), socket.AF_UNIX, socket.SOCK_STREAM
            ) as peer:
                creds = peer.getsockopt(
                    socket.SOL_SOCKET, socket.SO_PEERCRED, struct.calcsize("3i")
                )
                if struct.unpack("3i", creds)[0] != self.server.pid:
                    raise RuntimeError("The display is not the private Xvfb server")
            self.root = self.d.screen().root
            self.env = dict(
                os.environ,
                XDG_CONFIG_HOME=str(home),
                XDG_CACHE_HOME=str(home),
                HOME=str(home),
                DISPLAY=display_name,
                WINIT_UNIX_BACKEND="x11",
                SLINT_BACKEND="winit-software",
                SLINT_SCALE_FACTOR=str(scale),
                DBUS_SESSION_BUS_ADDRESS="unix:path=/dev/null",
            )
            self.env.pop("WAYLAND_DISPLAY", None)
            self.env.pop("WAYLAND_SOCKET", None)
        except Exception:
            self.server.terminate()
            self.server.wait()
            raise
        finally:
            os.close(read)

    def copied_summary(self):
        clipboard = self.d.intern_atom("CLIPBOARD")
        target = self.d.intern_atom("UTF8_STRING")
        prop = self.d.intern_atom("PADRELAY_QA_SUMMARY")
        window = self.root.create_window(0, 0, 1, 1, 0, X.CopyFromParent)
        try:
            window.convert_selection(clipboard, target, prop, X.CurrentTime)
            self.d.flush()
            deadline = time.monotonic() + 3
            while time.monotonic() < deadline:
                if not self.d.pending_events():
                    select.select([self.d.fileno()], [], [], 0.05)
                    continue
                event = self.d.next_event()
                if event.type == X.SelectionNotify and event.selection == clipboard:
                    text = window.get_full_property(prop, target)
                    if text:
                        return text.value.decode("utf-8")
                    break
            raise AssertionError("Private X11 clipboard did not receive a summary")
        finally:
            window.destroy()

    def _spawn(self, handoff=()):
        return subprocess.Popen(
            [self.exe, *handoff, "--offline"], env=self.env, cwd=self.home
        )

    def start(self, settle=0.6, handoff=(), timeout=10):
        self.app = self._spawn(handoff)
        for _ in range(int(timeout * 100)):
            if self.app.poll() is not None:
                raise RuntimeError("Editor exited before painting")
            for w in self.root.query_tree().children:
                if (
                    w.get_wm_name() == "PadRelay"
                    and w.get_attributes().map_state == X.IsViewable
                ):
                    if w.get_wm_class() != ("padrelay-next", "padrelay-next"):
                        raise AssertionError(
                            f"Unexpected launcher identity: {w.get_wm_class()}"
                        )
                    self.win = w
                    w.set_input_focus(X.RevertToParent, X.CurrentTime)
                    self.d.sync()
                    time.sleep(settle)
                    return
            time.sleep(0.01)
        raise TimeoutError("No PadRelay window")

    def relaunch(self):
        # Stand in for the absent window manager on our private X server.
        # Only map the client again if the editor sends _NET_ACTIVE_WINDOW
        # with its original window id after the second launch.
        state = self.d.intern_atom("_NET_WM_STATE")
        hidden = self.d.intern_atom("_NET_WM_STATE_HIDDEN")
        active = self.d.intern_atom("_NET_ACTIVE_WINDOW")
        self.root.change_attributes(event_mask=X.SubstructureNotifyMask)
        self.win.change_property(state, Xatom.ATOM, 32, [hidden])
        self.win.unmap()
        self.d.sync()
        time.sleep(0.3)
        while self.d.pending_events():
            self.d.next_event()
        if self.win.get_attributes().map_state == X.IsViewable:
            raise AssertionError("The editor did not hide")
        subprocess.run(
            [self.exe, "--offline"],
            env=self.env,
            cwd=self.home,
            check=True,
            timeout=6,
        )
        for _ in range(100):
            while self.d.pending_events():
                event = self.d.next_event()
                if (
                    event.type == X.ClientMessage
                    and event.client_type == active
                    and event.window.id == self.win.id
                ):
                    self.win.change_property(state, Xatom.ATOM, 32, [])
                    self.win.map()
                    self.win.set_input_focus(X.RevertToParent, X.CurrentTime)
                    self.root.change_attributes(event_mask=0)
                    self.d.sync()
                    time.sleep(0.3)
                    return
            time.sleep(0.02)
        raise AssertionError("Second launch did not restore the original window")

    def stop(self):
        if self.app is not None:
            self.app.terminate()
            self.app.wait(5)
            self.app = None

    def finish(self):
        try:
            self.stop()
            self.d.close()
        finally:
            self.server.terminate()
            self.server.wait(5)

    def size(self):
        a = self.win.get_geometry()
        return a.width, a.height

    def resize(self, width, height):
        self.win.configure(width=width, height=height)
        self.d.sync()
        time.sleep(0.4)

    def _event(self, *args, **kwargs):
        xtest.fake_input(self.d, *args, **kwargs)
        self.d.sync()
        time.sleep(0.05)

    def hover(self, x, y):
        self._event(X.MotionNotify, x=x, y=y)

    def drag_to(self, x, y):
        # Send one movement on our private display without the usual wait.
        xtest.fake_input(self.d, X.MotionNotify, x=x, y=y)
        self.d.sync()

    def drag(self, x, y, stage):
        # The display is a private, cookie-authenticated Xvfb.
        self.hover(x, y)
        if stage != "move":
            self._event({"press": X.ButtonPress, "release": X.ButtonRelease}[stage], 1)

    def click(self, x, y):
        self.hover(x, y)
        self._event(X.ButtonPress, 1)
        self._event(X.ButtonRelease, 1)
        time.sleep(0.16)

    def scroll(self, notches):
        """Turn the wheel down where the pointer is."""
        for _ in range(notches):
            self._event(X.ButtonPress, 5)
            self._event(X.ButtonRelease, 5)

    def key(self, name, ctrl=False):
        if ctrl:
            self._event(X.KeyPress, self.d.keysym_to_keycode(XK.XK_Control_L))
        code = self.d.keysym_to_keycode(XK.string_to_keysym(name))
        self._event(X.KeyPress, code)
        self._event(X.KeyRelease, code)
        if ctrl:
            self._event(X.KeyRelease, self.d.keysym_to_keycode(XK.XK_Control_L))
            time.sleep(0.1)

    def snapshot(self):
        w, h = self.size()
        return self.win.get_image(0, 0, w, h, X.ZPixmap, 0xFFFFFFFF).data

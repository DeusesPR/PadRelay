"""Run an isolated Slint window on a private desktop without switching desktops."""

import ctypes as c
import os
import struct
import subprocess
import time
import uuid
from ctypes.wintypes import (
    BOOL,
    BYTE,
    DWORD,
    HANDLE,
    HWND,
    LPARAM,
    LPCWSTR,
    LPWSTR,
    RECT,
    UINT,
    WORD,
    WPARAM,
)
from pathlib import Path


class StartupInfo(c.Structure):
    _fields_ = [
        ("cb", DWORD),
        ("reserved", LPWSTR),
        ("desktop", LPWSTR),
        ("title", LPWSTR),
        ("x", DWORD),
        ("y", DWORD),
        ("w", DWORD),
        ("h", DWORD),
        ("xc", DWORD),
        ("yc", DWORD),
        ("fill", DWORD),
        ("flags", DWORD),
        ("show", WORD),
        ("reserved2", WORD),
        ("reservedPointer", c.POINTER(BYTE)),
        ("stdin", HANDLE),
        ("stdout", HANDLE),
        ("stderr", HANDLE),
    ]


class ProcessInfo(c.Structure):
    _fields_ = [("proc", HANDLE), ("thread", HANDLE), ("pid", DWORD), ("tid", DWORD)]


u = c.WinDLL("user32", use_last_error=True)
k = c.WinDLL("kernel32", use_last_error=True)
g = c.WinDLL("gdi32", use_last_error=True)


def func(lib, name, restype, *args):
    f = getattr(lib, name)
    f.restype = restype
    f.argtypes = args
    return f


def require(result):
    if not result:
        raise c.WinError(c.get_last_error())
    return result


get_current_desktop = func(u, "GetThreadDesktop", HANDLE, DWORD)
use_desktop = func(u, "SetThreadDesktop", BOOL, HANDLE)
release = func(u, "CloseDesktop", BOOL, HANDLE)
make = func(u, "CreateDesktopW", HANDLE, LPCWSTR, LPCWSTR, HANDLE, DWORD, DWORD, HANDLE)
func(u, "SetThreadDpiAwarenessContext", HANDLE, HANDLE)(-4)
getpid = func(u, "GetWindowThreadProcessId", DWORD, HWND, c.POINTER(DWORD))
winproc = c.WINFUNCTYPE(BOOL, HWND, LPARAM)
enum = func(u, "EnumDesktopWindows", BOOL, HANDLE, winproc, LPARAM)
visible = func(u, "IsWindowVisible", BOOL, HWND)
title = func(u, "GetWindowTextW", c.c_int, HWND, LPWSTR, c.c_int)
window_class = func(u, "GetClassNameW", c.c_int, HWND, LPWSTR, c.c_int)
bounds = func(u, "GetClientRect", BOOL, HWND, c.POINTER(RECT))
outer_rect = func(u, "GetWindowRect", BOOL, HWND, c.POINTER(RECT))
set_window_pos = func(
    u, "SetWindowPos", BOOL, HWND, HWND, c.c_int, c.c_int, c.c_int, c.c_int, UINT
)
start_process = func(
    k,
    "CreateProcessW",
    BOOL,
    LPCWSTR,
    LPWSTR,
    HANDLE,
    HANDLE,
    BOOL,
    DWORD,
    HANDLE,
    LPCWSTR,
    c.POINTER(StartupInfo),
    c.POINTER(ProcessInfo),
)
close = func(k, "CloseHandle", BOOL, HANDLE)
wait = func(k, "WaitForSingleObject", DWORD, HANDLE, DWORD)
terminate = func(k, "TerminateProcess", BOOL, HANDLE, UINT)
post = func(u, "PostMessageW", BOOL, HWND, UINT, WPARAM, LPARAM)
get_dc = func(u, "GetDC", HANDLE, HWND)
release_dc = func(u, "ReleaseDC", c.c_int, HWND, HANDLE)
dc_for = func(g, "CreateCompatibleDC", HANDLE, HANDLE)
make_bitmap = func(
    g,
    "CreateDIBSection",
    HANDLE,
    HANDLE,
    HANDLE,
    UINT,
    c.POINTER(HANDLE),
    HANDLE,
    DWORD,
)
select = func(g, "SelectObject", HANDLE, HANDLE, HANDLE)
free = func(g, "DeleteObject", BOOL, HANDLE)
free_dc = func(g, "DeleteDC", BOOL, HANDLE)
print_window = func(u, "PrintWindow", BOOL, HWND, HANDLE, UINT)


class Window:
    def __init__(self, exe, home, scale):
        self.scale = scale
        self.exe = Path(exe).resolve(strict=True)
        self.home = Path(home)
        self.parent = get_current_desktop(k.GetCurrentThreadId())
        self.name = "PadrelayTesting-" + uuid.uuid4().hex
        self.desktop = require(make(self.name, None, None, 0, 0xC7, None))
        self.pid = 0
        try:
            require(use_desktop(self.desktop))
        except Exception:
            release(self.desktop)
            raise

    def find(self):
        @winproc
        def examine(win, _):
            pid = DWORD()
            if getpid(win, c.byref(pid)) and pid.value == self.pid and visible(win):
                name = c.create_unicode_buffer(226)
                title(win, name, len(name))
                if name.value == "PadRelay":
                    # Notification cards use the same title as the editor.
                    window_class(win, name, len(name))
                    if not name.value.startswith("PadRelayNextPopup_"):
                        self.h = win
            return True

        enum(self.desktop, examine, 0)
        return self.h

    def _spawn(self, handoff=()):
        return self._launch((*handoff, "--offline"), {})

    def _launch(self, arguments, settings):
        p = ProcessInfo()
        s = StartupInfo()
        s.cb = c.sizeof(s)
        s.desktop = self.name
        env = dict(
            os.environ,
            APPDATA=str(self.home),
            LOCALAPPDATA=str(self.home),
            USERPROFILE=str(self.home),
            SLINT_BACKEND="winit-software",
            SLINT_SCALE_FACTOR=str(self.scale),
        )
        env.update(settings)
        block = c.create_unicode_buffer(
            "".join(
                key + "=" + v + "\0"
                for key, v in sorted(env.items(), key=lambda kv: kv[0].lower())
            )
        )
        cmd = c.create_unicode_buffer(
            subprocess.list2cmdline([str(self.exe), *arguments])
        )
        require(
            start_process(
                str(self.exe),
                cmd,
                None,
                None,
                False,
                0x8000400,
                block,
                str(self.home),
                c.byref(s),
                c.byref(p),
            )
        )
        close(p.thread)
        return p

    def start(self, settle=0.6, handoff=(), timeout=7):
        p = self._spawn(handoff)
        self.proc, self.pid = p.proc, p.pid
        self.h = None
        for _ in range(int(timeout * 100)):
            if wait(p.proc, 10) == 0:
                status = DWORD()
                func(k, "GetExitCodeProcess", BOOL, HANDLE, c.POINTER(DWORD))(
                    p.proc, c.byref(status)
                )
                raise RuntimeError(f"App exited {status.value}")
            if self.find():
                time.sleep(settle)
                return
        raise TimeoutError("No app window on private desktop")

    def check_maximized(self):
        zoomed = func(u, "IsZoomed", BOOL, HWND)
        for _ in range(100):
            if zoomed(self.h):
                return
            time.sleep(0.02)
        raise AssertionError("Open maximized did not reach the Windows desktop")

    def relaunch(self):
        # Minimize only the editor window on this test desktop.
        iconic = func(u, "IsIconic", BOOL, HWND)
        require(post(self.h, 0x112, 0xF020, 0))  # WM_SYSCOMMAND / SC_MINIMIZE
        for _ in range(100):
            if iconic(self.h):
                break
            time.sleep(0.02)
        else:
            raise AssertionError("The editor did not minimize")
        p = self._spawn()
        try:
            if wait(p.proc, 6000) != 0:
                terminate(p.proc, 0)
                wait(p.proc, 5000)
                raise AssertionError("Second launch did not defer to the first")
            status = DWORD()
            require(
                func(k, "GetExitCodeProcess", BOOL, HANDLE, c.POINTER(DWORD))(
                    p.proc, c.byref(status)
                )
            )
            if status.value:
                raise AssertionError("Second launch failed")
        finally:
            close(p.proc)
        for _ in range(100):
            if not iconic(self.h) and self.find() and wait(self.proc, 0) == 0x102:
                time.sleep(0.3)
                return
            time.sleep(0.02)
        raise AssertionError("Second launch did not restore the original window")

    def stop(self):
        if self.pid:
            if self.h:
                post(self.h, 0x10, 0, 0)
            if wait(self.proc, 600) == 0x102:
                terminate(self.proc, 0)
                if wait(self.proc, 5000) != 0:
                    raise TimeoutError("Test process did not exit")
            require(close(self.proc))
            self.pid = 0

    def finish(self):
        try:
            self.stop()
        finally:
            require(use_desktop(self.parent))
            require(release(self.desktop))

    def size(self):
        r = RECT()
        require(bounds(self.h, c.byref(r)))
        return r.right, r.bottom

    def resize(self, width, height):
        # The editor may start maximized on a small monitor. Restore only
        # our isolated test window before requesting an exact client size.
        if func(u, "IsZoomed", BOOL, HWND)(self.h):
            func(u, "ShowWindowAsync", BOOL, HWND, c.c_int)(self.h, 9)
            time.sleep(0.25)
        r = RECT()
        require(outer_rect(self.h, c.byref(r)))
        w, h = self.size()
        # Resize the client area without changing focus, location or Z order.
        require(
            set_window_pos(
                self.h,
                None,
                0,
                0,
                r.right - r.left + width - w,
                r.bottom - r.top + height - h,
                22,
            )
        )
        time.sleep(0.4)

    def desktop_reduces_motion(self):
        # SPI_GETCLIENTAREAANIMATION only reads the preference. When the
        # desktop disables effects, the matching check box is read only.
        animate = BOOL()
        get_animation = func(
            u, "SystemParametersInfoW", BOOL, UINT, UINT, c.POINTER(BOOL), UINT
        )
        return bool(get_animation(0x1042, 0, c.byref(animate), 0) and not animate.value)

    def center_map(self):
        # At a forced 250–300% scale the reference window can be taller
        # than the private desktop. Keep both label rails on the monitor
        # to prevent PrintWindow from returning black off-screen strips.
        self.check_target()
        rect = RECT()
        require(outer_rect(self.h, c.byref(rect)))
        x = (u.GetSystemMetrics(0) - (rect.right - rect.left)) // 2
        y = (u.GetSystemMetrics(1) - (rect.bottom - rect.top)) // 2
        require(
            set_window_pos(self.h, None, x, y, 0, 0, 21)
        )  # preserve size, Z order and focus
        time.sleep(0.4)

    def check_target(self):
        # Only the private window gets these messages. Never change the
        # system cursor, desktop input queue or keyboard state.
        pid = DWORD()
        require(getpid(self.h, c.byref(pid)))
        if pid.value != self.pid or wait(self.proc, 0) != 0x102:
            raise RuntimeError("Editor test window closed")

    def key(self, name):
        # Keys go directly to the private test HWND.
        vk, scan = {
            "Escape": (0x1B, 0x01),
            "Tab": (0x09, 0x0F),
            "Return": (0x0D, 0x1C),
            "Home": (0x24, 0x47),
            "End": (0x23, 0x4F),
            "Left": (0x25, 0x4B),
            "Up": (0x26, 0x48),
            "Right": (0x27, 0x4D),
            "Down": (0x28, 0x50),
        }[name]
        self.check_target()
        extended = name in ("Home", "End", "Left", "Up", "Right", "Down")
        key_info = 1 | (scan << 16) | (int(extended) << 24)
        require(post(self.h, 0x100, vk, key_info))
        require(post(self.h, 0x101, vk, key_info | (3 << 30)))
        time.sleep(0.1)

    def drag_to(self, x, y):
        # Drag benchmarks pace their own samples.
        self.check_target()
        require(post(self.h, 0x200, 1, x + (y << 16)))

    def drag(self, x, y, stage):
        if stage == "press":
            self.hover(x, y)
        self.pointer(
            x,
            y,
            [{"press": (0x201, 1), "move": (0x200, 1), "release": (0x202, 0)}[stage]],
        )

    def pointer(self, x, y, events):
        self.check_target()
        point = x + y * 65536
        for msg, button in events:
            require(post(self.h, msg, button, point))
            time.sleep(0.07)

    def hover(self, x, y):
        self.pointer(x, y, [(0x200, 0)])

    def click(self, x, y):
        self.pointer(x, y, [(0x200, 0), (0x201, 1), (0x202, 0)])
        time.sleep(0.2)

    def scroll(self, notches):
        """Turn the wheel down where the pointer is."""
        self.check_target()
        for _ in range(notches):
            require(post(self.h, 0x20A, (-120 & 0xFFFF) << 16, 0))
            time.sleep(0.02)
        time.sleep(0.2)

    def snapshot(self):
        w, h = self.size()
        dc = require(get_dc(self.h))
        surface = require(dc_for(dc))
        hdr = c.create_string_buffer(
            struct.pack("<IiiHH6I", 40, w, -h, 1, 32, 0, 0, 0, 0, 0, 0)
        )
        ptr = HANDLE()
        bm = require(make_bitmap(dc, hdr, 0, c.byref(ptr), None, 0))
        old = select(surface, bm)
        try:
            require(print_window(self.h, surface, 1))  # PW_CLIENTONLY
            g.GdiFlush()
            return c.string_at(ptr, w * h * 4)
        finally:
            select(surface, old)
            free(bm)
            free_dc(surface)
            release_dc(self.h, dc)

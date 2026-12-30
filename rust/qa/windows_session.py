"""Private-desktop integration test with a scripted controller and USB/IP peer.

Only the test build in a temporary directory gets the fixture adapters. The
distribution build, user settings, input devices and driver are untouched.
"""

import argparse
import json
import os
import shutil
import socket
import struct
import subprocess
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def stage_sources(directory, prepare=None):
    # Separate source and target directories. Even an interrupted test must
    # never produce an editor with a dummy driver in the package build.
    stage = directory / "rust"
    for sub in ("src", "assets", "examples"):
        shutil.copytree(ROOT / sub, stage / sub)
    for file in ("build.rs", "Cargo.toml", "Cargo.lock"):
        shutil.copyfile(ROOT / file, stage / file)
    for asset in (
        "standalone/art/front.png",
        "standalone/art/rear.png",
        "assets/logo/padrelay.ico",
        "assets/logo/padrelay-32.png",
        "assets/logo/padrelay-128.png",
    ):
        dest = directory / asset
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT.parent / asset, dest)
    if prepare is not None:
        prepare(stage)
    return stage


def build(directory, prepare=None, *, mock_startup=True):
    stage = stage_sources(directory, prepare)

    def replace(path, old, new):
        p = stage / "src" / path
        s = p.read_text(encoding="utf8")
        if s.count(old) != 1:
            raise RuntimeError(f"Check the test override in {path} before running.")
        p.write_text(s.replace(old, new), encoding="utf8")

    # Share the lock across re-launches in just this temporary profile.
    replace(
        "instance/windows.rs",
        "claim_within(LIVE, activate, settle)",
        """{
            use sha2::{Digest, Sha256};
            let path = crate::profiles::root().map_err(io::Error::other)?;
            let hash = Sha256::digest(path.as_os_str().as_encoded_bytes());
            claim_within(&format!("{LIVE}.QA.{hash:x}"), activate, settle)
        }""",
    )
    if mock_startup:
        replace(
            "editor/shell.rs",
            "(Tray::start().ok(), tray::startup_enabled())",
            "(Tray::start().ok(), false)",
        )
    # Windows returns NULL for the foreground HWND on an inactive desktop.
    # Simulate only that lookup when app_switch has supplied a second window.
    # The ownership check, minimize, popup and reactivation still use Win32.
    replace(
        "editor/focus.rs",
        "let front = unsafe { GetForegroundWindow() };",
        """let mut front = unsafe { GetForegroundWindow() };
        if front == 0 {
            if let Some(game) = std::env::var("PADRELAY_QA_GAME").ok()
                .and_then(|id| id.parse::<isize>().ok()) {
                front = if unsafe { IsWindowVisible(game) } != 0 { game } else { hwnd };
            } else if focused(window) {
                front = hwnd;
            }
        }""",
    )
    # One run delivers startup, controller connection and the opening Steam
    # press in a single tick, as when the player presses it during startup.
    # Other runs deliver reports immediately as normal.
    replace(
        "relay/client.rs",
        "self.inbox.lock().unwrap().drain()",
        """use std::sync::atomic::{AtomicBool, Ordering};
        static OPENED: AtomicBool = AtomicBool::new(false);
        let mut inbox = self.inbox.lock().unwrap();
        if std::env::var_os("PADRELAY_QA_BATCH").is_some()
            && !OPENED.load(Ordering::Relaxed) && !inbox.stopped {
            if !inbox.events.iter().any(|ev| matches!(ev, Notice::OpenEditor(_))) {
                return Inbox::default();
            }
            OPENED.store(true, Ordering::Relaxed);
        }
        inbox.drain()""",
    )
    # Keep the normal Win32 tray thread and taskbar restart handling. Its
    # only shell-facing function writes to this test's scratch directory.
    replace(
        "tray/windows.rs",
        """#[link(name = "shell32")]
unsafe extern "system" {
    fn Shell_NotifyIconW(dw_message: u32, lp_data: *mut NotifyIconDataW) -> i32;
}""",
        """#[allow(non_snake_case)]
unsafe fn Shell_NotifyIconW(action: u32, nid: *mut NotifyIconDataW) -> i32 {
    if action == NIM_ADD {
        let home = std::path::PathBuf::from(std::env::var_os("PADRELAY_QA_DIR").unwrap());
        if !home.join("panel").exists() {
            std::fs::write(home.join("no-panel"), b"").unwrap();
            return 0;
        }
        let handle = unsafe { (*nid).h_wnd };
        std::fs::write(home.join("tray"), handle.to_string()).unwrap();
    }
    1
}""",
    )
    # Drive the actual Players command through the private tray callback.
    # Never display a native context menu or use the desktop cursor.
    replace(
        "tray/windows.rs",
        "ctx.show_menu(hwnd, w_param);",
        """if w_param == 1 {
                        let _ = ctx.shared.tx.send(Command::Players);
                    } else {
                        ctx.show_menu(hwnd, w_param);
                    }""",
    )
    for src, dest in (
        ("driver.rs", "windows_xbox/driver.rs"),
        ("sender.rs", "desktop/windows/sender.rs"),
    ):
        shutil.copyfile(ROOT / "qa/mock_windows" / src, stage / "src" / dest)

    cache = ROOT / "target" / "qa-windows"
    subprocess.run(
        [
            "cargo",
            "build",
            "--locked",
            "--offline",
            "--bin",
            "padrelay",
            "--no-default-features",
            "--features",
            "editor",
            "--target-dir",
            cache,
        ],
        cwd=stage,
        check=True,
    )
    exe = directory / "Session.exe"
    shutil.copyfile(cache / "debug/padrelay.exe", exe)
    subprocess.run(
        [
            "rustc",
            "--edition",
            "2024",
            "--crate-name",
            "sdl3",
            "--crate-type",
            "cdylib",
            "-C",
            "panic=abort",
            "-o",
            directory / "SDL3.dll",
            ROOT / "tests/fixtures/fake_sdl.rs",
        ],
        check=True,
        cwd=directory,
    )
    return exe


def until(description, predicate, timeout=10):
    deadline = time.monotonic() + timeout
    while True:
        if result := predicate():
            return result
        if time.monotonic() > deadline:
            raise TimeoutError(f"Timed out waiting for {description}")
        time.sleep(0.01)


def rows(path):
    try:
        data = path.read_bytes()
    except FileNotFoundError:
        return []
    return [line.split() for line in data.split(b"\n")[:-1]]


def build_reader(directory):
    import virtual_input

    stage = directory / "separate game"
    stage.mkdir()
    dll = stage / "SDL3.dll"
    shutil.copyfile(virtual_input.build(4, game_hid=True), dll)
    reader = stage / "game reader.exe"
    subprocess.run(
        [
            "clang", "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror",
            "-I", ROOT.parent / "deps/SDL/include", ROOT / "qa/game-windows.c",
            dll, "-o", reader,
        ],
        check=True,
    )
    return reader


def game_client(exe, home, reader, report, *, direct):
    # Forward the button bits that arrived on the actual USB/IP wire.
    buttons = struct.unpack_from("<H", report, 2)[0]
    assert buttons == 0x2000
    env = dict(os.environ, APPDATA=str(home))
    for key in list(env):
        if key.startswith(("SDL_", "Steam")):
            del env[key]
    other = ["045e:028e A=0 B=1", "1234:abcd A=0 B=0"]
    raw = [f"28de:130{i} A=1 B=0" for i in range(2, 6)]

    def check(prefix, physical):
        lines = subprocess.check_output(
            [*prefix, reader, str(buttons)], env=env, text=True, timeout=10
        ).splitlines()
        expected = sorted(other + (raw if physical else []))
        assert sorted(lines[:len(expected)]) == expected, lines
        assert sorted(lines[len(expected):]) == expected, lines  # After reconnect

    check([], True)
    wrapped = [exe, "launch", "--"]
    check(wrapped, not direct)
    env["SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT"] = ",".join(
        [f"0x28de/0x130{i}" for i in range(2, 6)] + ["0x045e/0x028e", "0x1234/0xabcd"]
    )
    check(wrapped, not direct)
    print("Independent SDL game verified", "mapped B only" if direct else "pass-through")


class Xbox:
    """Game-side client of the real 360 USB/IP endpoint on loopback."""

    def __init__(self, stack, home, slot, attempt=0):
        bus = f"1-{slot}".encode()

        def attached():
            ports = [p for p, name in rows(home / "attached") if name == bus]
            return int(ports[attempt]) if len(ports) > attempt else None

        self.port = until(f"pad {slot} to attach", attached)
        self.conn = stack.enter_context(
            socket.create_connection(("127.0.0.1", self.port), timeout=4)
        )
        self.seq = 0
        self.conn.sendall(struct.pack(">HHI32s", 0x111, 0x8003, 0, bus))
        reply = self.read(320)
        assert struct.unpack_from(">HHI", reply) == (0x111, 3, 0)
        assert struct.unpack_from(">HH", reply, 308) == (0x45E, 0x28E)
        assert reply[264:296].rstrip(b"\0") == bus

    def read(self, length):
        result = b""
        while len(result) < length:
            part = self.conn.recv(length - len(result))
            if not part:
                raise EOFError("Xbox connection closed early")
            result += part
        return result

    def transfer(self, data=b""):
        self.seq += 1
        direction = int(not data)
        size = len(data) or 20
        request = struct.pack(">7I20x", 1, self.seq, 0, direction, 1, 0, size)
        self.conn.sendall(request + data)
        cmd, seq, _, _, _, status, actual = struct.unpack_from(">7I", self.read(48))
        if (cmd, seq, status) != (3, self.seq, 0) or actual > size:
            raise AssertionError(
                f"Unexpected USB/IP reply {cmd}, {seq}, {status}, {actual}"
            )
        if direction:
            return self.read(actual)

    def rumble(self, low, high):
        self.transfer(bytes((0, 8, 0, low, high, 0, 0, 0)))

    def expect(self, buttons=0, lx=0):
        deadline = time.monotonic() + 4
        while True:
            report = self.transfer()
            assert len(report) == 20 and report[:2] == b"\x00\x14"
            fields = struct.unpack_from("<HBBhhhh", report, 2)
            if fields == (buttons, 0, 0, lx, 0, 0, 0):
                return report
            if time.monotonic() > deadline:
                raise AssertionError(
                    f"Expected buttons {buttons:#x}, LX {lx}. Last report {fields}"
                )


class Timeline:
    def __init__(self, home, steam):
        self.home = home
        self.cursor = home / "cursor"

        def add(n):
            result = [f"add {n} 0x28de 0x1302"]
            if steam:
                result.append(f"state {n} steam {9000 + n}")
            return result

        self.stages = [
            [line for n in range(11, 15) for line in add(n)],
            # One SDL drain. With only one touch the first turn must be silent.
            # With both, turn 0.08 rad in 10 ms then swipe to the pad edge.
            [
                "capsense 14 0 1 1050000000",
                "gyro 14 0 0 0 1060000000",
                "gyro 14 -1 8 0 1070000000",
                "capsense 14 1 1 1075000000",
                "gyro 14 0 0 0 1080000000",
                "gyro 14 -1 8 0 1090000000",
                "gyro 14 0 0 0 1095000000",
                "capsense 14 0 0 1097000000",
                "capsense 14 1 0 1098000000",
                "button 11 0 1",
                "button 11 0 0",
                "axis 13 2 32767",
                "axis 13 2 0",
                "touch 12 0 0 1 0.5 0.5",
                "touch 12 0 0 1 0 0.5",
                "touch 12 0 0 0 0 0.5",
                "touch 14 1 0 1 0.5 0.5",
                "touch 14 1 0 1 0.75 0.5",
                "touch 14 1 0 1 0.875 0.5",
                "touch 14 1 0 0 0.875 0.5",
            ],
            ["button 12 0 1", "axis 14 0 16000", "button 14 2 1"],
            ["button 11 0 1"],
            ["button 11 0 0"],
            ["button 13 5 1"],  # Steam on Player 3
            ["button 13 5 0", "button 12 0 0", "axis 14 0 0", "button 14 2 0"],
            ["button 11 5 1"],  # Another pad cannot send the editor away
            ["button 11 5 0"],
            ["button 13 5 1"],
            ["button 13 5 0"],
            ["button 11 0 1"],
            ["remove 14"],
            add(15),
            ["button 15 0 1"],
            ["button 11 0 0"],
            ["button 11 0 1"],  # Pad 1 has switched profile, Pad 4 stays held.
            ["button 11 0 0"],
            ["button 11 0 1"],  # All automatic.
            ["button 11 0 0"],
        ]
        script = ""
        for i, events in enumerate(self.stages):
            clock = 1_000_000_000 + i * 100_000_000
            script += f"poll {clock}\n"
            for j, event in enumerate(events):
                stamp = (
                    f" {clock - len(events) + j + 1}"
                    if event.startswith(("button", "axis", "touch"))
                    else ""
                )
                script += event + stamp + "\n"
            script += "end\n"
        (home / "script").write_text(script, encoding="ascii")
        self.cursor.write_text("0", encoding="ascii")

    def step(self, i):
        advance_cursor(self.home, i)


def advance_cursor(home, index):
    # The test SDL library reads the file on every poll. Windows can deny
    # replacement for the duration of that read. Never expose a partial step.
    temp = home / "next"
    temp.write_text(str(index), encoding="ascii")

    def move():
        try:
            temp.replace(home / "cursor")
            return True
        except PermissionError:
            return False

    until("controller script step", move)
    time.sleep(0.15)


def startup(exe, home, arguments):
    import desktop_windows as win

    class Session(win.Window):
        def _spawn(self, handoff=()):
            return self._launch(
                arguments,
                {
                    "PADRELAY_QA_DIR": str(home),
                    **({"PADRELAY_QA_BATCH": "1"} if arguments == ("--play",) else {}),
                    "PADRELAY_SDL_SCRIPT": str(home / "script"),
                    "PADRELAY_SDL_CURSOR": str(home / "cursor"),
                    "PADRELAY_SDL_RUMBLE": str(home / "motors"),
                    "SteamGameId": "0",
                    "SteamAppId": "0",
                    "SteamVirtualGamepadInfo": str(home / "virtualgamepadinfo.txt"),
                },
            )

        def sign_in(self):
            (home / "panel").touch()
            child = self._spawn()
            self.proc, self.pid, self.h = child.proc, child.pid, None
            until("tray registration", lambda: (home / "tray").exists())

        def tray_handle(self):
            hwnd = int((home / "tray").read_text())
            pid = win.DWORD()
            win.require(win.getpid(hwnd, win.c.byref(pid)))
            assert pid.value == self.pid
            return hwnd

        def minimize(self):
            win.require(win.post(self.h, 0x112, 0xF020, 0))
            until("PadRelay to minimize", self.minimized)
            time.sleep(0.4)  # the switch back to the game

        def players(self):
            win.require(win.post(self.tray_handle(), 0x8001, 1, 0x7B))
            until(
                "the Players page", lambda: self.find() and not self.minimized()
            )
            time.sleep(0.5)

        def remove_panel(self):
            # Simulate Explorer announcing a new taskbar, with the
            # replacement icon unavailable. Never broadcast to other apps.
            (home / "panel").unlink()
            hwnd = self.tray_handle()
            message = win.func(win.u, "RegisterWindowMessageW", win.UINT, win.LPCWSTR)(
                "TaskbarCreated"
            )
            win.require(message)
            win.require(win.post(hwnd, message, 0, 0))
            until("tray loss", lambda: (home / "no-panel").exists())

        def minimized(self):
            return bool(
                self.find() and win.func(win.u, "IsIconic", win.BOOL, win.HWND)(self.h)
            )

    env = dict(
        os.environ, APPDATA=str(home), LOCALAPPDATA=str(home), USERPROFILE=str(home)
    )
    for cmd in (
        ["map", "guide", "open-editor"],
        ["map", "a", "b", "--also", "key-32"],
        ["map", "x", "mouse-left", "--also", "wheel-up"],
        ["axis", "right-stick", "--target", "d-pad"],
        ["map", "rs-right", "y"],
        ["axis", "left-pad", "--target", "d-pad"],
        ["map", "lpad-left", "x"],
        ["axis", "right-pad", "--target", "mouse", "--deadzone", "0", "--sensitivity", "200"],
        ["axis", "gyro", "--target", "mouse", "--sensitivity", "200", "--activation", "ls-touch+rs-touch"],
    ):
        subprocess.run(
            [exe, *cmd], cwd=home, env=env, capture_output=True, timeout=10, check=True
        )
    file = home / "PadRelay-Next/preferences.json"
    if not file.exists():
        raise RuntimeError("The test mapping was not saved in the temporary library.")
    if arguments == ("--play",):
        # A local association with a name that cannot match the test process.
        prefs = json.loads(file.read_bytes())
        alt = json.loads(file.read_bytes())["default"]
        alt["base"]["a"] = {"output": "y", "mode": "held"}
        game = home / "Circuit.exe"
        game.write_bytes(b"test fixture")
        prefs["games"] = [
            {"name": "Circuit", "executables": [str(game)], "profile": alt}
        ]
        file.write_text(json.dumps(prefs), encoding="utf-8")
    return Session(exe, home, 1)


def run(exe, home, arguments, *, panel=None, reader=None):
    import desktop_windows as win

    print("Checking", *arguments, flush=True)
    home.mkdir()
    controller = Timeline(home, "--steam-input" in arguments)
    app = startup(exe, home, arguments)
    step = controller.step
    buttons_b = 0x2000

    def keys():
        events = [row for row in rows(home / "desktop") if row[0] == b"key"]
        assert all(row[:2] == [b"key", b"32"] for row in events)
        return [int(row[2]) for row in events]

    def motors():
        return [tuple(int(f) for f in row[:3]) for row in rows(home / "motors")]

    try:
        if panel:
            app.sign_in()
        else:
            app.start()
        with ExitStack() as stack:
            p1, p2, p3, p4 = [Xbox(stack, home, i) for i in [1, 2, 3, 4]]
            if panel:
                assert not app.find(), "Sign-in opened an editor window over the game"
                print("Play started in the tray without mapping a window.")
                if panel == "loss":
                    app.remove_panel()
            if panel != "controller":
                until("Play to minimize the editor", app.minimized)
            for pad in (p1, p2, p3, p4):
                pad.expect()
            print("Connected four players with separate USB/IP endpoints.")
            p4.rumble(37, 64)
            until("Player 4 rumble", lambda: (14, 37 * 257, 64 * 257) in motors())
            p4.rumble(0, 0)
            until("Player 4 rumble stop", lambda: motors()[-1] == (14, 0, 0))
            assert all(pad == 14 for pad, low, high in motors() if low or high)
            step(1)
            p1.expect(buttons_b)
            p1.expect()
            assert keys() == [0, 2]
            p3.expect(0x8000)  # stick flick
            p3.expect()
            p2.expect(0x4000)  # trackpad direction
            p2.expect()
            print(
                "A quick tap reached Xbox and desktop output. Rumble returned to Pad 4."
            )
            step(2)
            report = p2.expect(buttons_b)
            if reader:
                game_client(exe, home, reader, report, direct="--steam-input" not in arguments)
            p4.expect(lx=16000)
            step(3)
            p1.expect(buttons_b)
            step(4)
            p1.expect()
            p2.expect(buttons_b)
            assert keys() == [0, 2, 0]
            step(5)
            until(
                "Steam to open the editor", lambda: app.find() and not app.minimized()
            )
            for pad in (p1, p2, p3, p4):
                pad.expect()
            assert keys() == [0, 2, 0, 2]
            # Button held for multiple polls and released on editor entry.
            # There must be exactly one wheel notch across that interval.
            mouse = [
                tuple(map(int, r[1:]))
                for r in rows(home / "desktop")
                if r[0] == b"mouse"
            ]
            assert mouse == [
                (-32, 4, 1, 0),
                (400, 0, 1, 0),
                (200, 0, 1, 0),
                (0, 0, 2, 0),
                (0, 0, 0x800, 120),
                (0, 0, 4, 0),
            ], mouse
            print(
                "Pad 3 opened the editor. All pads and the shared key returned to neutral."
            )
            if reader:
                # A game that starts now gets the mapped controller only.
                game_client(exe, home, reader, report, direct="--steam-input" not in arguments)
            step(6)
            step(7)
            step(8)
            assert not app.minimized(), "Pad 1 interrupted Pad 3's editing session"
            step(9)
            until("Steam to minimize the editor", app.minimized)
            step(10)
            step(11)
            p1.expect(buttons_b)
            print("Only Pad 3 could return to play.")
            if reader and "--steam-input" not in arguments:
                game_client(exe, home, reader, report, direct=True)
            step(12)
            step(13)
            replacement = Xbox(stack, home, 4, 1)
            replacement.expect()
            p1.expect(buttons_b)
            step(14)
            replacement.expect(buttons_b)
            p1.conn.close()
            recovered = Xbox(stack, home, 1, 1)
            recovered.expect(buttons_b)
            # A second driver drop must not cause rapid USB reimports. The
            # other player keeps playing and Pad 1 recovers without a restart.
            if arguments == ("--play",):
                recovered.conn.close()
                time.sleep(0.4)
                assert sum(bus == b"1-1" for _, bus in rows(home / "attached")) == 2
                replacement.expect(buttons_b)
                recovered = Xbox(stack, home, 1, 2)
                recovered.expect(buttons_b)
            step(15)
            recovered.expect()
            replacement.expect(buttons_b)
            assert keys() == [0, 2, 0, 2, 0]
            print(
                "Replug and USB/IP reconnect preserved the other player's held input."
            )

            neutral = [0, 2, 0, 2, 0, 2]
            if arguments == ("--play",):
                # The tray opens Players. PadRelay is in front, so all input
                # stops, and it comes back with the player's own controls.
                file = home / "PadRelay-Next/preferences.json"
                before = file.read_bytes()
                app.players()
                app.resize(800, 400)
                recovered.expect()
                replacement.expect()
                assert keys() == neutral
                app.click(630, 173)  # Pad 1
                app.click(630, 304)  # Circuit
                app.minimize()
                step(16)
                recovered.expect(0x8000)
                assert keys() == neutral, "A button held since before was replayed"
                step(17)
                recovered.expect()
                app.players()
                app.click(218, 67)  # Everyone follows the game
                app.minimize()
                step(18)
                recovered.expect(buttons_b)
                step(19)
                recovered.expect()
                neutral += [0, 2]
                assert keys() == neutral
                assert file.read_bytes() == before
                # Lose the tray immediately before Close. The normal editor
                # tick need not have refreshed its cached tray state yet.
                app.remove_panel()
                print("One player got a game's controls and gave them back. Nothing was saved.")

            # Pad 4 can still hold its button. A pending read must see the
            # release before the socket goes away.
            win.require(win.post(app.h, 0x10, 0, 0))
            replacement.expect()
            assert win.wait(app.proc, 5000) == 0, "Editor did not shut down"
            until("shared key release on shutdown", lambda: keys() == neutral)
            print("Windows relay and controller shortcut checks passed.")
    finally:
        app.finish()


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Tests require Python assertions.")
    if os.name != "nt":
        raise SystemExit("This test needs Windows.")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--game", action="store_true", help="Also build the isolated SDL game")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="padrelay-") as tmp:
        directory = Path(tmp)
        reader = build_reader(directory) if args.game else None
        executable = build(directory)
        if reader:
            import windows_access
            windows_access.check(executable, directory, reader, Xbox)
        run(executable, directory / "direct", ("--play",), panel="controller", reader=reader)
        run(executable, directory / "steam", ("--play", "--steam-input"), panel="loss", reader=reader)
        run(executable, directory / "shortcut", ("--steam-input", "--play"))

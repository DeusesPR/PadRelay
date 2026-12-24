"""Switch between PadRelay and a game on a private desktop.

Games have the controller whenever PadRelay is not in front."""

import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path
from types import SimpleNamespace

from locator import ROOT, WINDOWS, Editor, Session, settings, stage
from windows_session import Xbox, advance_cursor, rows, stage_sources, until
from windows_session import build as windows_build


def delay_pause_reply(crate):
    # The native file chooser cannot run in a headless desktop. Stage only
    # its return value in this private build, leaving validation and launch real.
    library = crate / "src/editor/library.rs"
    data = library.read_text(encoding="utf8")
    chooser = "match super::focus::pick_file(w, dialog) {"
    assert data.count(chooser) == 1
    library.write_text(data.replace(chooser, """
        let _ = w;
        drop(dialog);
        let home = std::path::PathBuf::from(std::env::var_os("PADRELAY_QA_DIR").unwrap());
        match std::fs::read_to_string(home.join("selection")).ok().map(std::path::PathBuf::from) {
    """), encoding="utf8")
    # This barrier lives only in the disposable build. Let the game receive
    # neutral input before the editor learns that Pause completed.
    relay = crate / "src/relay.rs"
    source = relay.read_text(encoding="utf8")
    event = "notify(Notice::Editing {"
    if source.count(event) != 1:
        raise RuntimeError("Check the pause acknowledgement in the relay")
    relay.write_text(
        source.replace(
            event,
            """if player.is_none() {
            let home = std::path::PathBuf::from(std::env::var_os("PADRELAY_QA_DIR").unwrap());
            let barrier = home.join("delay-pause");
            if barrier.exists() {
                std::fs::write(home.join("paused"), b"").unwrap();
                let start = std::time::Instant::now();
                while barrier.exists() && start.elapsed().as_secs() < 5 {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
        }
        notify(Notice::Editing {""",
        ),
        encoding="utf8",
    )
    # Wait for the service to capture its baseline, especially after a
    # synchronous display preference write on a slow VM. A press before
    # that baseline is a held button, not a new input.
    arm = "self.watch = ticket.map(|t| use_notice::Watch::new(t, &self.current));"
    source = relay.read_text(encoding="utf8")
    assert source.count(arm) == 1
    relay.write_text(
        source.replace(
            arm, arm + """
                if ticket.is_some() {
                    let root = std::path::PathBuf::from(std::env::var_os("PADRELAY_QA_DIR").unwrap());
                    std::fs::write(root.join("watch-ready"), b"ready").unwrap();
                }""",
        ),
        encoding="utf8",
    )
    # Non-interactive Windows desktops have no global foreground window.
    # Resolve the HWND supplied by this private desktop in the game matcher
    # too. Keep the real Win32 process image and saved path checks.
    if WINDOWS:
        source_file = crate / "src/games/match_proc.rs"
        source = source_file.read_text(encoding="utf8")
        read_window = "let hwnd = unsafe { GetForegroundWindow() };"
        assert source.count(read_window) == 1
        source_file.write_text(
            source.replace(
                read_window,
                """let mut hwnd = unsafe { GetForegroundWindow() };
    if let Ok(root) = std::env::var("PADRELAY_QA_DIR") {
        if let Ok(pid) = std::fs::read_to_string(std::path::Path::new(&root).join("other-pid")) {
            return pid.parse().ok();
        }
    }
    if hwnd.is_null() {
        unsafe extern "system" { fn IsWindowVisible(handle: isize) -> i32; }
        if let Some(id) = std::env::var("PADRELAY_QA_GAME").ok()
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|&id| unsafe { IsWindowVisible(id as isize) } != 0) {
            hwnd = id as Hwnd;
        } else {
            // The player picker and the editor belong to this process.
            return Some(std::process::id());
        }
    }""",
            ),
            encoding="utf8",
        )


def build(folder, prepare=None):
    if WINDOWS:
        return windows_build(folder, prepare)
    crate = stage_sources(folder, prepare)
    shutil.copyfile(ROOT / "qa/mock_linux/output.rs", crate / "src/linux_output.rs")
    # Also make the real desktop backend incapable of opening uinput.
    desktop = crate / "src/desktop/linux.rs"
    paths = desktop.read_text()
    assert paths.count('b"/dev/') == 2
    desktop.write_text(paths.replace('b"/dev/', 'b"/dev/null/'))
    target = (
        Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).absolute()
        / "qa-linux"
    )
    subprocess.run(
        [
            "cargo",
            "build",
            "--locked",
            "--offline",
            "--bin",
            "padrelay",
            "--target-dir",
            target,
        ],
        check=True,
        cwd=crate,
    )
    return stage(folder, target / "debug/padrelay")


class LinuxSwitch:
    """Act as the WM on this test's private X server."""

    def __init__(self, app, stack):
        from Xlib import X

        self.app = app
        self.desktop = app.d
        self.hidden = self.desktop.intern_atom("_NET_WM_STATE_HIDDEN")
        self.state = self.desktop.intern_atom("_NET_WM_STATE")
        self.active = self.desktop.intern_atom("_NET_ACTIVE_WINDOW")
        self.change = self.desktop.intern_atom("WM_CHANGE_STATE")
        self.sent = []
        app.root.change_attributes(event_mask=X.SubstructureNotifyMask)
        self.other = app.root.create_window(110, 130, 260, 200, 0, X.CopyFromParent)
        self.other.set_wm_name("Game")
        # Map the second window only when leaving. Otherwise it can hide
        # the View button from real pointer events on this private display.
        self.desktop.sync()

    def messages(self, kind):
        from Xlib import X

        while self.desktop.pending_events():
            event = self.desktop.next_event()
            if event.type == X.ClientMessage and event.window.id == self.app.win.id:
                self.sent.append((event.client_type, event.data[1][0]))
        return any(
            t == kind and (kind != self.change or arg == 3) for t, arg in self.sent
        )

    def leave(self, game=True):
        from Xlib import X, Xatom

        self.messages(self.change)
        self.sent.clear()
        self.other.change_property(
            self.desktop.intern_atom("_NET_WM_PID"), Xatom.CARDINAL, 32,
            [os.getpid() if game else os.getppid()],
        )
        self.app.root.change_property(self.active, Xatom.WINDOW, 32, [self.other.id])
        self.other.map()
        self.other.set_input_focus(X.RevertToParent, X.CurrentTime)
        self.desktop.sync()

    def minimize(self):
        from Xlib import Xatom

        until("editor's minimize request", lambda: self.messages(self.change))
        self.app.win.change_property(self.state, Xatom.ATOM, 32, [self.hidden])
        self.app.win.unmap()
        self.desktop.sync()
        time.sleep(0.25)

    def restore_behind_game(self):
        from Xlib import Xatom

        self.messages(self.change)
        self.sent.clear()
        self.app.win.change_property(self.state, Xatom.ATOM, 32, [])
        self.app.win.map()
        self.other.raise_window()
        self.desktop.sync()

    def popup(self):
        from Xlib import X
        from Xlib.ext import shape

        assert self.desktop.get_input_focus().focus.id == self.other.id, "Focus stolen"
        for window in self.app.root.query_tree().children:
            attrs = window.get_attributes()
            if attrs.map_state == X.IsViewable and attrs.override_redirect:
                box = window.get_geometry()
                if 100 < box.width < 700 and 25 < box.height < 240:
                    region = shape.get_rectangles(window, shape.SK.Input)
                    assert not region.rectangles, "A notification blocked the game"
                    return window
        return None

    def stays_open(self):
        assert not self.messages(self.change), "PadRelay minimized itself"
        assert self.desktop.get_input_focus().focus.id == self.other.id

    def restore(self, how):
        from Xlib import X, Xatom

        if how == "launcher":
            assert self.app._spawn().wait(timeout=6) == 0
        if how != "taskbar":
            until("original editor activation", lambda: self.messages(self.active))
        if how == "controller":
            # A window manager can leave HIDDEN set until after the editor
            # receives its pause reply and handles the activation request.
            time.sleep(0.2)
        self.other.unmap()
        self.app.root.change_property(self.active, Xatom.WINDOW, 32, [self.app.win.id])
        self.app.win.change_property(self.state, Xatom.ATOM, 32, [])
        self.app.win.map()
        self.app.win.set_input_focus(X.RevertToParent, X.CurrentTime)
        self.desktop.sync()


class WindowsSwitch:
    def __init__(self, app, stack):
        import desktop_windows as w

        self.app = app
        self.w = w
        i = w.c.c_int
        create = w.func(
            w.u,
            "CreateWindowExW",
            w.HWND,
            w.DWORD,
            w.LPCWSTR,
            w.LPCWSTR,
            w.DWORD,
            i,
            i,
            i,
            i,
            w.HWND,
            w.HANDLE,
            w.HANDLE,
            w.HANDLE,
        )
        self.other = w.require(
            create(
                0, "STATIC", "Game", 0x80C00000, 0, 0, 300, 200, None, None, None, None
            )
        )
        stack.callback(w.func(w.u, "DestroyWindow", w.BOOL, w.HWND), self.other)
        self.fg = w.func(w.u, "GetForegroundWindow", w.HWND)
        self.set_fg = w.func(w.u, "SetForegroundWindow", w.BOOL, w.HWND)
        self.iconic = w.func(w.u, "IsIconic", w.BOOL, w.HWND)
        self.get_class = w.func(w.u, "GetClassNameW", i, w.HWND, w.LPWSTR, i)
        self.show = w.func(w.u, "ShowWindow", w.BOOL, w.HWND, i)
        self.ex_style = w.func(w.u, "GetWindowLongW", w.DWORD, w.HWND, i)
        # This variable is read exclusively in the disposable QA build.
        self.app.game = self.other

    def leave(self, game=True):
        marker = self.app.home / "other-pid"
        if game:
            marker.unlink(missing_ok=True)
        else:
            marker.write_text(str(os.getppid()), encoding="ascii")
        self.show(self.other, 5)
        self.set_fg(self.other)
        assert self.w.visible(self.other) and self.fg() in (None, self.other)

    def minimize(self):
        until("PadRelay to minimize", lambda: self.iconic(self.app.h))

    def restore_behind_game(self):
        self.show(self.app.h, 4)  # SW_SHOWNOACTIVATE
        until("editor restored behind game", lambda: not self.iconic(self.app.h))

    def popup(self):
        w = self.w
        windows = []
        assert self.fg() in (None, self.other), "Focus stolen"

        @w.winproc
        def examine(h, _):
            name = w.c.create_unicode_buffer(128)
            if (
                w.visible(h)
                and self.get_class(h, name, 128)
                and name.value.startswith(f"PadRelayNextPopup_{self.app.pid}_")
            ):
                windows.append(h)
            return 1

        w.enum(self.app.desktop, examine, 0)
        for popup in windows:
            style = self.ex_style(popup, -20)
            assert style & 0x08000000, "Popup could steal focus"
            assert style & 0x20, "Passive notification blocked game input"
        return windows[0] if windows else None

    def stays_open(self):
        assert not self.iconic(self.app.h) and self.fg() in (None, self.other)

    def restore(self, how):
        w = self.w
        if how == "launcher":
            process = self.app._spawn()
            try:
                if w.wait(process.proc, 6000) != 0:
                    w.terminate(process.proc, 0)
                    raise AssertionError("Second launch did not defer to the first")
            finally:
                w.close(process.proc)
        elif how == "taskbar":
            w.require(w.post(self.app.h, 0x112, 0xF120, 0))  # SC_RESTORE
        elif how == "tray":
            tray = int((self.app.home / "tray").read_text())
            pid = w.DWORD()
            w.require(w.getpid(tray, w.c.byref(pid)))
            assert pid.value == self.app.pid
            w.require(w.post(tray, 0x8001, 1, 0x400))
        until("same window restored", lambda: not self.iconic(self.app.h))
        self.set_fg(self.app.h)
        self.show(self.other, 0)
        (self.app.home / "other-pid").unlink(missing_ok=True)


class SwitchSession(Session):
    def _launch(self, arguments, settings):
        return super()._launch(
            arguments, dict(settings, PADRELAY_QA_GAME=str(self.game))
        )

    def stop(self):
        if WINDOWS and self.pid and (self.home / "tray").is_file():
            # Lose the private tray before closing. This lets WM_CLOSE quit
            # and wait for the relay to drop its executable and fixture DLL.
            import desktop_windows as w

            (self.home / "panel").unlink(missing_ok=True)
            tray = int((self.home / "tray").read_text())
            pid = w.DWORD()
            if w.getpid(tray, w.c.byref(pid)) and pid.value == self.pid:
                message = w.func(w.u, "RegisterWindowMessageW", w.UINT, w.LPCWSTR)(
                    "TaskbarCreated"
                )
                w.require(w.post(tray, w.require(message), 0, 0))
                until(
                    "private tray shutdown", lambda: (self.home / "no-panel").exists()
                )
                time.sleep(0.12)
        super().stop()


A, B, X, Y = 2, 4, 8, 16  # masks from output_reader


def output_reader(stack, home, attempt=0):
    """Read PadRelay button masks through USB/IP reports or mock uinput."""
    if WINDOWS:
        pad = Xbox(stack, home, 1, attempt)

        def expect(buttons):
            pad.expect(buttons << 11)
    else:
        path = home / "pad-0"

        def expect(buttons):
            def reports():
                data = path.read_bytes().splitlines() if path.exists() else []
                return data and data[-1] == str(buttons).encode()

            until(f"buttons {buttons} in virtual Xbox output", reports)

    return expect


def launch_game(exe, home, output):
    """Exercise the actual editor path, including cancel and a game with spaces."""
    home.mkdir()
    settings(home, False)
    (home / "script").write_text(
        "poll 1000000000\nadd 11 0x28de 0x1302\nend\n", encoding="ascii"
    )
    folder = home / "My Game Ω"
    folder.mkdir()
    game = folder / ("Game Client.exe" if WINDOWS else "Game Client")
    source = folder / "probe.rs"
    source.write_text(
        r"""
        #![cfg_attr(windows, windows_subsystem = "windows")]
        fn main() {
            let ids = "0x28de/0x1302,0x28de/0x1303,0x28de/0x1304,0x28de/0x1305";
            let game = std::env::var("SDL_GAMECONTROLLER_IGNORE_DEVICES").unwrap();
            let hid = std::env::var("SDL_HIDAPI_IGNORE_DEVICES").unwrap();
            let args: Vec<_> = std::env::args().skip(1).collect();
            if !args.is_empty() {
                assert_eq!(args, ["--offline", "First level Ω", "", "--profile", "A&B $HOME"]);
                assert_eq!(game, "@my filters.txt");
                assert_eq!(std::env::var("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT").unwrap(), "allow");
                let expected = if std::env::var("EXPECT_FILTER").unwrap() == "1" {
                    format!("0x1234/0x4444,{ids}")
                } else {
                    "0x1234/0x4444".to_owned()
                };
                assert_eq!(hid, expected);
                assert!(std::path::Path::new("script").is_file());
                std::process::exit(29);
            }
            assert!(game.ends_with(ids) && hid.ends_with(ids));
            std::fs::File::create_new("started").unwrap();
        }
        """,
        encoding="utf8",
    )
    subprocess.run(["rustc", "--edition=2024", source, "-o", game], check=True)
    receipt = folder / "started"

    def wrapper(active):
        env = dict(
            os.environ,
            APPDATA=str(home),
            XDG_CONFIG_HOME=str(home),
            HOME=str(home),
            SDL_GAMECONTROLLER_IGNORE_DEVICES="@my filters.txt",
            SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT="allow",
            SDL_HIDAPI_IGNORE_DEVICES="0x1234/0x4444",
            EXPECT_FILTER=str(int(active)),
        )
        result = subprocess.run(
            [exe, "launch", "--", game, "--offline", "First level Ω", "", "--profile", "A&B $HOME"],
            cwd=home,
            env=env,
            timeout=10,
        )
        assert result.returncode == 29, result

    wrapper(False)
    with ExitStack() as stack:
        app = Session(exe, home, 1)
        stack.callback(app.finish)
        editor = Editor(app, SimpleNamespace(scale=1, output=output))
        app.start()
        editor.size(1360, 810)
        time.sleep(0.8)
        editor.settings(2, 1)  # One press does two things
        editor.park()
        before = editor.frame("game-options")
        editor.click(256, 396)  # Cancel the chooser
        editor.park()
        area = (150, 370, 520, 50)
        assert editor.region(editor.frame("game-cancel"), *area) == editor.region(before, *area)
        assert not receipt.exists()
        (home / "selection").write_text(str(game), encoding="utf8")
        editor.click(256, 396)
        editor.park()
        picked = editor.frame("game-picked")
        assert editor.region(picked, *area) != editor.region(before, *area)
        assert not receipt.exists(), "Picking a file ran it before Start the game"
        editor.click(420, 396)  # Start the game
        expect = output_reader(stack, home)
        expect(0)
        until("protected game launch", receipt.exists)
        assert not (home / "PadRelay-Next/preferences.json").exists()
        wrapper(True)
        print("Cancel, choose, start, both game filters and working directory passed.")
    wrapper(False)
    print("Launcher arguments, existing SDL settings, exit code and closed-session fallback passed.")


def connect_in_game(exe, home, output):
    """Sign in with no pads, connect during play and deny the first activation."""
    home.mkdir()
    root = settings(home, False)
    (home / "panel").touch()
    env = dict(os.environ, APPDATA=str(home), XDG_CONFIG_HOME=str(home), HOME=str(home))
    subprocess.run(
        [exe, "map", "guide", "open-editor"], env=env, cwd=home, check=True, timeout=10
    )
    saved = root / "preferences.json"
    before = saved.read_bytes()
    commands = [
        "", "add 11 0x28de 0x1304", "state 11 power 1 73",
        "button 11 5 1", "button 11 0 1", "button 11 0 0",
        "button 11 0 1", "button 11 5 0", "button 11 0 0",
        "button 11 5 1", "button 11 5 0",
        "button 11 0 1", "button 11 0 0",
        "button 11 5 1", "button 11 5 0",
        "button 11 0 1", "button 11 0 0",
    ]
    for button in (5, 5, 1, 5, 1, 5, 5, 1, 5, 5, 1):
        commands.extend(f"button 11 {button} {value}" for value in (1, 0))
    script = ""
    for i, command in enumerate(commands):
        clock = 1_000_000_000 + i * 1_000_000_000
        stamp = f" {clock}" if command.startswith("button") else ""
        script += f"poll {clock}\n{command}{stamp}\nend\n"
    (home / "script").write_text(script, encoding="ascii")

    def step(index):
        advance_cursor(home, index)

    with ExitStack() as stack:
        app = SwitchSession(exe, home, 1)
        stack.callback(app.finish)
        if WINDOWS:
            switch = WindowsSwitch(app, stack)
            child = app._spawn(("--play",))
            app.proc, app.pid, app.h = child.proc, child.pid, None
            until("sign-in tray icon", (home / "tray").exists)
        else:
            # Xvfb has no tray. The window manager receives a minimized
            # taskbar entry on that desktop.
            app.start(handoff=("--play",))
            switch = LinuxSwitch(app, stack)
        switch.leave()
        time.sleep(0.5)
        assert not switch.popup(), "Sign-in with no pads raised a connection notice"
        step(1)
        until("Pad 1 connected before pressing a button", switch.popup)
        if WINDOWS:
            assert not app.find(), "Connection showed the editor"
        expect = output_reader(stack, home)
        expect(0)
        until("connection notice expired", lambda: not switch.popup())
        step(2)
        time.sleep(0.3)
        assert not switch.popup(), "Battery or heartbeat repeated a connection notice"
        print("Pad 1 connected in Play without a button press or focus change.")

        # Keep the game in front after Steam. Neither holding Steam nor
        # missing an activation may suppress A, even for the requesting pad.
        step(3)
        if WINDOWS:
            until("attempt to show editor", app.find)
        else:
            until("attempt to activate editor", lambda: switch.messages(switch.active))
        step(4)
        expect(2)
        step(5)
        expect(0)
        until("focus refusal hint", switch.popup)
        switch.minimize()
        # The desktop can deliver the original restore after the request
        # timed out. Even an unminimized window is not proof of focus.
        switch.restore_behind_game()
        time.sleep(0.6)
        switch.stays_open()
        step(6)
        expect(2)
        step(7)
        expect(2)
        step(8)
        expect(0)
        print("Xbox A worked while Steam was held and after a late restore behind the game.")

        # Accept a second request. Only the actual foreground editor pauses
        # input. The same controller can return to play without using a mouse.
        switch.leave()
        step(9)
        switch.restore("controller")
        step(10)
        time.sleep(0.45)
        step(11)
        expect(0)
        step(12)
        step(13)
        switch.minimize()
        step(14)
        step(15)
        expect(2)
        step(16)
        expect(0)
        assert saved.read_bytes() == before
        print("A second Steam press opened settings and the return press resumed play.")

        editor = Editor(app, SimpleNamespace(scale=1, output=output))
        switch.leave()
        step(17)
        switch.restore("controller")
        step(18)
        editor.size(1360, 810)
        time.sleep(0.3)
        editor.click(428, 362)  # B
        time.sleep(0.3)
        editor.click(1226, 252)  # Xbox X
        step(19)  # Straight back to the game, before the change has settled.
        step(20)
        switch.minimize()
        step(21)
        expect(X)
        step(22)
        expect(0)
        assert json.loads(saved.read_bytes())["default"]["base"]["b"]["output"] == "x"
        print("A change saved itself on the way back to the game.")

        # Let activation succeed, then switch back before the helper can
        # acknowledge Pause.
        barrier = home / "delay-pause"
        barrier.touch()
        switch.leave()
        step(23)
        switch.restore("controller")
        until("Pause after confirmed activation", (home / "paused").exists)
        switch.leave()
        barrier.unlink()
        step(24)
        time.sleep(0.4)
        step(25)
        expect(X)
        step(26)
        expect(0)
        if not WINDOWS:
            assert not switch.messages(switch.active), "Late Pause reclaimed the game"

        # Another press during a denied activation cancels the request.
        switch.restore("taskbar")
        time.sleep(0.4)
        app_minimize(app, switch)
        switch.leave()
        time.sleep(0.4)
        step(27)
        if WINDOWS:
            until("pending editor", lambda: not switch.iconic(app.h))
        else:
            until("pending activation", lambda: switch.messages(switch.active))
        step(28)
        step(29)
        step(30)
        switch.minimize()
        step(31)
        expect(X)
        step(32)
        expect(0)
        print("A late Pause reply and a cancelled activation both left the game playable.")

        # The way back also works while Settings is still open.
        switch.restore("taskbar")
        editor.open("settings")
        time.sleep(0.3)
        switch.leave()
        time.sleep(0.5)
        step(33)
        switch.restore("controller")
        step(34)
        time.sleep(0.45)
        step(35)
        step(36)
        switch.minimize()
        step(37)
        expect(X)
        step(38)
        expect(0)
        print("The same button led back to the game from Settings.")


def app_minimize(app, switch):
    if WINDOWS:
        import desktop_windows as w

        w.require(w.post(app.h, 0x112, 0xF020, 0))  # SC_MINIMIZE
        until("PadRelay to minimize", lambda: switch.iconic(app.h))
    else:
        from Xlib import Xatom

        app.win.change_property(switch.state, Xatom.ATOM, 32, [switch.hidden])
        app.win.unmap()
        switch.desktop.sync()


def run(exe, home, output):
    home.mkdir()
    profiles = settings(home, False)
    (home / "panel").touch()
    env = dict(
        os.environ,
        APPDATA=str(home),
        LOCALAPPDATA=str(home),
        HOME=str(home),
        USERPROFILE=str(home),
        XDG_CONFIG_HOME=str(home),
        PADRELAY_QA_DIR=str(home),
    )
    for key, action in [("b", "y"), ("guide", "open-editor")]:
        subprocess.run(
            [exe, "map", key, action], env=env, cwd=home, check=True, timeout=12
        )
    file = profiles / "preferences.json"
    library = json.loads(file.read_bytes())
    executable = str(Path(sys.executable if WINDOWS else "/proc/self/exe").resolve())
    library["games"] = [{
        "name": "Saved game",
        "executables": [str(home / "Other.exe"), executable],
        "profile": library["default"],
    }]
    saved = json.dumps(library).encode()
    file.write_bytes(saved)
    commands = ["add 11 0x28de 0x1302\nstate 11 path first"]
    for _ in range(20):
        commands.extend(f"button 11 1 {value}" for value in (1, 0))
    script = ""
    for index, command in enumerate(commands):
        clock = 1_000_000_000 + index * 100_000_000
        stamp = f" {clock}" if index else ""
        script += f"poll {clock}\n{command}{stamp}\nend\n"
    (home / "script").write_text(script, encoding="ascii")
    at = iter(range(1, len(commands)))

    def step():
        advance_cursor(home, next(at))

    def saved_b():
        return json.loads(file.read_bytes())["default"]["base"]["b"]["output"]

    with ExitStack() as stack:
        app = SwitchSession(exe, home, 1)
        stack.callback(app.finish)
        editor = Editor(app, SimpleNamespace(scale=1, output=output))
        if WINDOWS:
            switch = WindowsSwitch(app, stack)
        app.start()
        editor.size(1360, 810)
        if not WINDOWS:
            switch = LinuxSwitch(app, stack)
        time.sleep(1.5)

        def choose(x, y):
            """Give B another action in the controls for all games."""
            editor.open("controls")
            time.sleep(0.2)
            editor.click(428, 362)
            time.sleep(0.3)
            editor.click(x, y)

        def press(value):
            step()
            expect(value)
            step()
            expect(0)

        def back(how="taskbar"):
            switch.restore(how)
            time.sleep(0.4)

        choose(1226, 252)  # X
        until("the change to save", lambda: saved_b() == "x")
        # A game with its own controls gets those. Anything else gets the
        # controls for all games. PadRelay stays where it is.
        switch.leave()
        expect = output_reader(stack, home)
        expect(0)
        time.sleep(0.8)  # until it knows which game this is
        press(Y)
        switch.stays_open()
        switch.leave(game=False)
        time.sleep(0.8)
        press(X)
        print("A game used its own controls, another window the ones for all games.")

        # Coming back stops the game's input at once, even with B held, and
        # going away again must not replay it.
        switch.leave()
        time.sleep(0.8)
        step()
        expect(Y)
        back()
        expect(0)
        switch.leave()
        time.sleep(0.5)
        expect(0)
        step()
        press(Y)
        # Leave again before the relay could confirm the pause.
        barrier = home / "delay-pause"
        barrier.touch()
        switch.restore("taskbar")
        until("neutral report sent before Pause reply", (home / "paused").exists)
        expect(0)
        switch.leave()
        barrier.unlink()
        if not WINDOWS:
            assert not switch.messages(switch.active), "Late Pause took focus"
        time.sleep(0.5)
        press(Y)
        # Quick visits in a row end in the right place.
        for _ in range(6):
            switch.restore("taskbar")
            time.sleep(0.06)
            switch.leave()
            time.sleep(0.06)
        time.sleep(0.6)
        press(Y)
        for how in ("launcher", "tray") if WINDOWS else ("launcher",):
            back(how)
            step()
            time.sleep(0.2)
            expect(0)
            step()
            switch.leave()
            time.sleep(0.5)
            press(Y)
        print("Every way back paused the game. Leaving resumed it without replaying a held button.")

        # If another program edits the controls, don't overwrite its work and
        # don't pretend to play. The change on screen stays.
        back()
        ours = file.read_bytes()
        theirs = ours + b"\n"
        file.write_bytes(theirs)
        choose(1066, 252)  # A
        switch.leave()
        until("the game's notice", switch.popup)
        assert file.read_bytes() == theirs
        file.write_bytes(ours)
        back()
        until("the kept change to save", lambda: saved_b() == "a")
        switch.leave(game=False)
        time.sleep(0.8)
        press(A)
        if WINDOWS:
            # A locked file: games get the last controls that were saved.
            back()
            file.chmod(stat.S_IREAD)
            choose(1307, 252)  # Y
            time.sleep(1)
            editor.park()
            editor.frame("not-saved")
            assert saved_b() == "a"
            switch.leave(game=False)
            time.sleep(0.8)
            press(A)
            file.chmod(stat.S_IREAD | stat.S_IWRITE)
            back()
            until("the retry to save", lambda: saved_b() == "y")
            switch.leave(game=False)
            time.sleep(0.8)
            press(Y)
        print("Failed saves kept the change on screen, left the file alone and tried again.")

        # Steam needs the controller while its setup page is open.
        back()
        editor.settings(2, 3)
        switch.leave()
        ready = home / "watch-ready"
        ready.unlink(missing_ok=True)
        time.sleep(0.6)
        until("previous notice to clear", lambda: not switch.popup())
        step()
        until("the Steam setup notice", switch.popup)
        expect(0)
        step()
        back()
        editor.click(400, 350)  # Steam Input
        time.sleep(1.2)
        editor.park()
        steam = editor.frame("steam-input")
        editor.click(400, 234)  # PadRelay
        time.sleep(1.2)
        editor.park()
        assert editor.frame("direct-again") != steam
        editor.open("controls")
        switch.leave()
        time.sleep(0.8)
        expect = output_reader(stack, home, reconnects(home))
        press(Y)
        print("The Steam page paused the game and gave the controller back.")

        # Off means off: nothing reaches the game, also not after a visit.
        back()
        editor.click(1281, 30)
        time.sleep(1)
        editor.park()
        editor.frame("off")
        switch.leave()
        time.sleep(0.8)
        before = reconnects(home)
        step()
        time.sleep(0.4)
        step()
        assert reconnects(home) == before, "Off still showed games a controller"
        back()
        editor.click(1281, 30)
        time.sleep(1)
        switch.leave()
        until("a controller for the game", lambda: reconnects(home) > before or not WINDOWS)
        time.sleep(0.8)
        expect = output_reader(stack, home, reconnects(home))
        press(Y)
        print("Off kept the controller away from the game until On.")


def reconnects(home):
    """The newest connection of Pad 1, for output_reader."""
    if not WINDOWS:
        return 0
    return sum(name == b"1-1" for _, name in rows(home / "attached")) - 1


def one_game(exe, home, output):
    """Changing one game's controls leaves the others alone."""
    home.mkdir()
    profiles = settings(home, False)
    (home / "panel").touch()
    env = dict(os.environ, APPDATA=str(home), LOCALAPPDATA=str(home), XDG_CONFIG_HOME=str(home), HOME=str(home))
    subprocess.run([exe, "map", "b", "y"], env=env, cwd=home, check=True, timeout=12)
    file = profiles / "preferences.json"
    library = json.loads(file.read_bytes())
    library["games"] = [
        {
            "name": name,
            "executables": [str(home / "Library" / (name + ".exe"))],
            "profile": library["default"],
        }
        for name in ("Harbor", "Circuit")
    ]
    saved = json.dumps(library).encode()
    file.write_bytes(saved)
    with ExitStack() as stack:
        app = SwitchSession(exe, home, 1)
        stack.callback(app.finish)
        editor = Editor(app, SimpleNamespace(scale=1, output=output))
        if WINDOWS:
            switch = WindowsSwitch(app, stack)
        app.start(handoff=("--edit-profile", "1"))
        editor.size(1360, 810)
        if not WINDOWS:
            switch = LinuxSwitch(app, stack)
        time.sleep(1.6)
        editor.click(880, 470)  # L4
        editor.park()
        page = editor.frame("one-game")
        assert file.read_bytes() == saved
        # A second launch brings the same page back.
        switch.leave()
        time.sleep(0.4)
        switch.restore("launcher")
        time.sleep(0.6)
        editor.park()
        again = editor.frame("one-game-again")
        for area in [(20, 120, 420, 44), (1024, 110, 330, 60)]:
            assert editor.region(page, *area) == editor.region(again, *area), (
                "Opening PadRelay again left the game or the button"
            )
        editor.click(1226, 252)  # X
        until("the game to save", lambda: file.read_bytes() != saved)
        changed = json.loads(file.read_bytes())
        assert changed["default"] == library["default"]
        assert changed["games"][1] == library["games"][1]
        assert changed["games"][0]["profile"]["base"]["l4"] == {"output": "x", "mode": "held"}
        print("Only the game on screen changed, also after a second launch.")


def launch_sources(exe, home, output):
    """A shortcut must not make Steam sticky for future desktop launches."""
    home.mkdir()
    settings(home, False)
    info = home / "virtualgamepadinfo.txt"
    info.write_bytes(b"")
    # Expose both types at the same time. Only the selected reader can claim
    # an SDL handle, so the controller card identifies the actual connection.
    (home / "script").write_text(
        "poll 1000000000\n"
        "add 11 0x28de 0x1302\nstate 11 path direct\n"
        "add 12 0x28de 0x1302\nstate 12 path shortcut\nstate 12 steam 9001\nend\n",
        encoding="ascii",
    )

    def launch(label, game_id=False, metadata=False):
        class Launch(SwitchSession):
            def _session_environment(self):
                return dict(
                    super()._session_environment(),
                    SteamGameId="4294967612" if game_id else "0",
                    SteamVirtualGamepadInfo=str(info) if metadata else "",
                )

        with ExitStack() as stack:
            app = Launch(exe, home, 1)
            stack.callback(app.finish)
            editor = Editor(app, SimpleNamespace(scale=1, output=output))
            if WINDOWS:
                switch = WindowsSwitch(app, stack)
            app.start(timeout=12)
            editor.size(1360, 810)
            if not WINDOWS:
                switch = LinuxSwitch(app, stack)
            time.sleep(0.5)
            editor.settings(2, 3)  # Use Steam's controls instead
            editor.park()
            time.sleep(1.2)
            view = editor.frame("launch-" + label)
            assert not editor.file.exists(), "Controller source leaked into the profile"
            if label in ("ordinary", "steam"):
                # Only PadRelay's own controls leave the controller to Steam here.
                before = len(pads())
                switch.leave()
                if label == "steam":
                    until("a controller for the game", lambda: len(pads()) > before)
                else:
                    time.sleep(1)
                    assert len(pads()) == before, "Steam setup did not get the controller"
            return editor.region(view, 146, 190, 520, 260)

    def pads():
        file = home / ("attached" if WINDOWS else "pad-0")
        return file.read_bytes() if file.exists() else b""

    direct = launch("ordinary")
    assert launch("metadata", metadata=True) == direct
    assert launch("game-id", game_id=True) == direct
    steam = launch("steam", game_id=True, metadata=True)
    assert steam != direct, "Steam never took over the controller"
    assert launch("after-steam") == direct
    assert info.read_bytes() == b""
    print(
        "Five launches in one profile passed. The desktop always used PadRelay input."
    )


def stalled_startup(exe, home, _output):
    """A helper that hangs at sign-in is replaced without any click."""
    home.mkdir()
    settings(home, False)
    (home / "panel").touch()
    (home / "script").write_text(
        "poll 1000000000\nadd 11 0x28de 0x1302\nend\n"
        "poll 2000000000\nbutton 11 1 1 2000000000\nend\n",
        encoding="ascii",
    )
    marker = home / "stall"

    class Stalled(SwitchSession):
        def _launch(self, arguments, options):
            return super()._launch(
                arguments, dict(options, PADRELAY_SDL_STALL_ONCE=str(marker))
            )

    with ExitStack() as stack:
        app = Stalled(exe, home, 1)
        stack.callback(app.finish)
        if WINDOWS:
            switch = WindowsSwitch(app, stack)
        else:
            app.env["PADRELAY_SDL_STALL_ONCE"] = str(marker)
        start = time.monotonic()
        if WINDOWS:
            child = app._spawn(("--play",))
            app.proc, app.pid, app.h = child.proc, child.pid, None
            until("sign-in tray icon", (home / "tray").exists)
        else:
            app.start(handoff=("--play",), timeout=20)
            switch = LinuxSwitch(app, stack)
        switch.leave()
        until("the notice about the stall", switch.popup, timeout=20)
        assert time.monotonic() - start > 9 and marker.exists()
        if WINDOWS:
            assert not app.find(), "A failed start covered the game"
            until("a controller for the game", lambda: reconnects(home) >= 0, timeout=25)
        else:
            until("a controller for the game", (home / "pad-0").exists, timeout=25)
        expect = output_reader(stack, home)
        expect(0)
        advance_cursor(home, 1)
        expect(B)
        assert not (home / "PadRelay-Next/preferences.json").exists()
        print("A stalled helper gave a notice and was replaced by itself.")


if __name__ == "__main__":
    import argparse

    CASES = dict(launch=launch_game, connect=connect_in_game, switch=run, game=one_game, stall=stalled_startup, sources=launch_sources)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--only", choices=CASES, action="append")
    options = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="padrelay-switch-") as directory:
        root = Path(directory)
        exe = build(root, delay_pause_reply)
        for name in options.only or CASES:
            CASES[name](exe, root / ("case-" + name), options.output)

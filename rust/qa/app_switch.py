"""Switch between a running Slint editor and a second app on a private desktop."""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path
from types import SimpleNamespace

from locator import ROOT, WINDOWS, Editor, Session, settings, stage
from windows_session import Xbox, advance_cursor, stage_sources, until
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

    def popup(self, *, resume=False):
        from Xlib import X
        from Xlib.ext import shape

        assert self.desktop.get_input_focus().focus.id == self.other.id, "Focus stolen"
        for window in self.app.root.query_tree().children:
            attrs = window.get_attributes()
            if attrs.map_state == X.IsViewable and attrs.override_redirect:
                box = window.get_geometry()
                if 100 < box.width < 700 and 25 < box.height < 240:
                    region = shape.get_rectangles(window, shape.SK.Input)
                    assert bool(region.rectangles) == resume, "Wrong popup input region"
                    return window
        return None

    def click_resume(self):
        window = self.popup(resume=True)
        box = window.get_geometry()
        self.app.drag(box.x + 20, box.y + 20, "press")
        self.app.drag(box.x - 10, box.y - 10, "release")
        assert self.popup(resume=True), "Dragging outside activated the reminder"
        self.app.click(box.x + box.width // 2, box.y + box.height // 2)

    def stays_open(self):
        assert not self.messages(self.change), "A protected panel started Play"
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
        until("Windows auto-minimize", lambda: self.iconic(self.app.h))

    def focus_message(self, active):
        # Reproduce activation ordering on the private test window without
        # changing global input focus. WM_SETFOCUS / WM_KILLFOCUS.
        self.app.check_target()
        self.w.require(self.w.post(self.app.h, 0x0007 if active else 0x0008, 0, 0))

    def restore_behind_game(self):
        self.show(self.app.h, 4)  # SW_SHOWNOACTIVATE
        until("editor restored behind game", lambda: not self.iconic(self.app.h))

    def popup(self, *, resume=False):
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
            if resume:
                assert not style & 0x20, "Test reminder still passes clicks to the game"
            else:
                assert style & 0x20, "Passive notification blocked game input"
        return windows[0] if windows else None

    def click_resume(self):
        w = self.w
        popup = self.popup(resume=True)
        rect = w.RECT()
        w.require(w.outer_rect(popup, w.c.byref(rect)))
        send = w.func(w.u, "SendMessageW", w.LPARAM, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
        point = ((rect.left + 20) & 0xffff) | ((rect.top + 20) << 16)
        assert send(popup, 0x84, 0, point) == 1, "Reminder is not a hit target"
        assert send(popup, 0x21, popup, 1 | (0x201 << 16)) == 3, "Popup activated"
        local = 20 | (20 << 16)
        w.require(w.post(popup, 0x202, 0, local))  # A stray release is not a click.
        w.require(w.post(popup, 0x201, 1, local))
        w.require(w.post(popup, 0x202, 0, 0xffff))  # Release at x = -1.
        time.sleep(0.15)
        assert self.popup(resume=True), "A stray release or drag activated the reminder"
        w.require(w.post(popup, 0x201, 1, local))
        w.require(w.post(popup, 0x202, 0, local))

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
        elif how in ("tray", "players"):
            tray = int((self.app.home / "tray").read_text())
            pid = w.DWORD()
            w.require(w.getpid(tray, w.c.byref(pid)))
            assert pid.value == self.app.pid
            w.require(w.post(tray, 0x8001, 1, 0x7B if how == "players" else 0x400))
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


def has_return_button(editor, frame):
    # Only the button that restores PadRelay input fills this area in coral.
    area = editor.region(frame, 600, 376, 207, 90)
    return area.count(bytes.fromhex("ff7767")) > 1800


def input_description(editor, frame):
    # A prior Play session adds a per-pad status below the instructions.
    # Compare the heading and instructions relative to their first text row.
    for y in range(295, 385):
        if max(editor.region(frame, 608, y, 205, 1)) > 180:
            return editor.region(frame, 604, y, 585, 62)
    raise AssertionError("Missing controller input heading")


def output_reader(stack, home):
    """Read PadRelay button masks through USB/IP reports or mock uinput."""
    if WINDOWS:
        pad = Xbox(stack, home, 1)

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
        editor.size(1020, 640)
        time.sleep(0.8)
        editor.click(55, 610)
        editor.click(218, 369)
        editor.click(661, 89)
        app.hover(12, 55)
        editor.frame("game-options")
        editor.click(91, 415)  # Cancel the chooser
        app.hover(12, 55)
        cancelled = editor.frame("game-cancel")
        assert not receipt.exists()
        (home / "selection").write_text(str(game), encoding="utf8")
        editor.click(91, 415)
        app.hover(12, 55)
        picked = editor.frame("game-picked")
        area = (190, 389, 170, 62)
        assert editor.region(picked, *area).count(bytes.fromhex("ff7767")) > 1400
        assert bytes.fromhex("ff7767") not in editor.region(cancelled, *area)
        assert not receipt.exists(), "Picking a file ran it before Play & launch"
        editor.click(249, 415)
        expect = output_reader(stack, home)
        expect(0)
        until("protected game launch", receipt.exists)
        assert not (home / "PadRelay-Next/preferences.json").exists()
        wrapper(True)
        print("Cancel, choose, Play & launch, both game filters and working directory passed.")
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
    # Discard an edit, check that it is gone on return, then save a fresh edit.
    for button in (5, 5, 1, 5, 5, 1, 5, 5, 1, 5, 1, 5, 5, 1):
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

        def open_settings(index):
            switch.leave()
            step(index)
            switch.restore("controller")
            step(index + 1)
            editor.size(1360, 810)
            app.hover(149, 16)
            editor.frame(f"editor-{index}")

        def edit_b(index):
            open_settings(index)
            editor.click(611, 275)  # B
            app.hover(149, 16)
            editor.frame(f"change-{index}")
            editor.click(1225, 385)  # Xbox X
            app.hover(149, 16)
            editor.frame(f"draft-{index}")
            step(index + 2)
            step(index + 3)
            prompt = editor.frame(f"prompt-{index}")
            assert editor.region(prompt, 398, 364, 160, 42).count(bytes.fromhex("ff7767")) > 850, "No save prompt"
            assert saved.read_bytes() == before

        def play_b(index, expected):
            switch.minimize()
            step(index)
            expect(expected)
            step(index + 1)
            expect(0)

        edit_b(17)
        editor.size(800, 400)
        small = editor.frame("save-small")
        assert editor.region(small, 120, 160, 150, 40).count(bytes.fromhex("ff7767")) > 800
        editor.click(200, 296)  # Discard & play…
        time.sleep(0.25)
        editor.frame("discard-small")
        editor.click(600, 266)  # Confirm
        play_b(21, 4)  # Stock B
        open_settings(23)
        # A clean editor returns directly to play without another prompt.
        step(25)
        step(26)
        play_b(27, 4)
        assert saved.read_bytes() == before

        edit_b(29)
        if WINDOWS:
            switch.focus_message(False)
            editor.frame()
        app.key("Right")  # Move from Cancel to Save & play
        if WINDOWS:
            switch.focus_message(True)
        editor.frame("prompt-save-key")
        app.key("Return")
        until("Save & play to commit draft", lambda: saved.read_bytes() != before)
        play_b(33, 8)  # New X
        assert json.loads(saved.read_bytes())["default"]["base"]["b"]["output"] == "x"
        print("Confirmed discard left no draft or disk change. Save & play committed Xbox X.")

        # Let activation succeed, then switch back before the helper can
        # acknowledge Pause. This game has no profile and cannot auto-play.
        barrier = home / "delay-pause"
        barrier.touch()
        switch.leave()
        step(35)
        switch.restore("controller")
        until("Pause after confirmed activation", (home / "paused").exists)
        switch.leave()
        barrier.unlink()
        step(36)
        play_b(37, 8)
        if not WINDOWS:
            assert not switch.messages(switch.active), "Late Pause reclaimed the game"

        # Another press during a denied activation cancels the request.
        switch.leave()
        step(39)
        if WINDOWS:
            until("pending editor", lambda: not switch.iconic(app.h))
        else:
            until("pending activation", lambda: switch.messages(switch.active))
        step(40)
        step(41)
        step(42)
        play_b(43, 8)
        print("A late Pause reply and a cancelled activation both left the game playable.")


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
    # B, Steam (open/return), prompt choices, a second return and Test.
    for button in (1, 1, 1, 5, 5, 5, 5, 1, 5, 5, 1, 1, 1, 1, 1):
        commands.extend(f"button 11 {button} {value}" for value in (1, 0))
    script = ""
    for index, command in enumerate(commands):
        clock = 1_000_000_000 + index * 100_000_000
        stamp = f" {clock}" if index else ""
        script += f"poll {clock}\n{command}{stamp}\nend\n"
    (home / "script").write_text(script, encoding="ascii")

    def step(index):
        advance_cursor(home, index)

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
        editor.click(611, 275)  # B
        time.sleep(0.32)
        editor.click(1225, 385)  # Xbox X
        time.sleep(0.32)
        editor.click(1312, 541)  # More
        app.hover(149, 16)
        time.sleep(0.42)
        draft = editor.frame("draft")
        assert file.read_bytes() == saved

        def verify_draft(name):
            app.hover(149, 16)
            time.sleep(0.42)
            restored = editor.frame(name)
            area = (1020, 173, 320, 536)
            assert editor.region(draft, *area) == editor.region(restored, *area), (
                f"{name} reset or changed the binding inspector"
            )
            assert file.read_bytes() == saved, (
                "Switching windows wrote an unsaved change"
            )

        # The game process is running throughout. Selecting a different app
        # must not start Play, even if a game was recently used or is visible.
        switch.leave(game=False)
        time.sleep(0.75)
        switch.stays_open()
        assert file.read_bytes() == saved
        switch.restore("taskbar")
        verify_draft("ordinary-app")
        print("An unrelated window left Edit open while the saved game was running.")
        switch.leave(game=False)
        time.sleep(0.5)
        switch.stays_open()
        switch.leave()
        switch.minimize()
        expect = output_reader(stack, home)
        expect(0)
        step(1)
        expect(1 << 4)  # Xbox Y, never the draft X.
        until("first input corner hint", switch.popup)
        step(2)
        expect(0)
        until("corner hint to disappear", lambda: not switch.popup())
        step(3)
        expect(1 << 4)
        assert not switch.popup(), "Repeated hint on second press"
        # Return while still holding B, then switch away *before* Pause
        # replies. A late focus request used to yank the editor forward.
        barrier = home / "delay-pause"
        barrier.touch()
        switch.restore("taskbar")
        until("neutral report sent before Pause reply", (home / "paused").exists)
        expect(0)
        switch.leave()
        barrier.unlink()
        switch.minimize()
        if not WINDOWS:
            assert not switch.messages(switch.active), "Late Pause took focus"
        expect(0)
        step(4)
        switch.restore("taskbar")
        verify_draft("taskbar")
        switch.leave()
        switch.minimize()
        step(5)
        expect(1 << 4)
        if WINDOWS:
            # The player switcher is the one tray action designed to stay
            # live. It must not count as returning to the binding inspector.
            switch.restore("players")
            time.sleep(0.5)
            expect(1 << 4)
            editor.click(1155, 108)
            switch.minimize()
            switch.leave()
        step(6)
        expect(0)
        step(7)  # Open editor with the controller's Steam button.
        switch.restore("controller")
        step(8)
        verify_draft("controller")
        # The controller's return binding must ask rather than save by
        # accident. Exercise dismissal with the mouse and keyboard, then
        # resume with the actual prior mapping and recover the same draft.
        def prompt(index, name=None):
            step(index)
            step(index + 1)
            app.hover(149, 16)
            time.sleep(0.4)
            dialog = editor.frame(name)
            button = editor.region(dialog, 398, 364, 160, 42)
            assert button.count(bytes.fromhex("ff7767")) > 850, "No save prompt"
            assert file.read_bytes() == saved
            expect(0)

        prompt(9, "save-prompt")
        editor.click(480, 500)  # Discard & play asks before clearing the draft.
        app.hover(149, 16)
        time.sleep(0.25)
        confirmation = editor.frame("discard-confirm")
        assert editor.region(confirmation, 802, 450, 135, 43).count(bytes.fromhex("ff7767")) > 800
        app.key("Return")  # Back has initial focus, including after a pointer click.
        time.sleep(0.25)
        editor.click(929, 305)  # Cancel
        verify_draft("cancelled")
        prompt(11)
        editor.click(110, 160)  # The dimmed background can take keyboard focus.
        app.key("Tab")  # Return to Cancel without committing any changes.
        app.key("Left")  # Wrap from Cancel to Discard & play.
        app.key("Return")
        confirmation = editor.frame("discard-keyboard")
        assert editor.region(confirmation, 802, 450, 135, 43).count(bytes.fromhex("ff7767")) > 800, (
            "Tab did not restore prompt navigation after clicking the background"
        )
        editor.click(715, 410)  # Confirmation text, outside both buttons.
        app.key("Left")  # Return to Back without choosing Discard.
        # Only Back and Discard are available in the confirmation.
        app.key("Right")
        app.key("Right")
        app.key("Return")
        dialog = editor.frame()
        assert editor.region(dialog, 398, 364, 160, 42).count(bytes.fromhex("ff7767")) > 850
        print("Tab and arrows recovered Cancel and Back after clicks outside the buttons.")
        app.key("Escape")
        verify_draft("escaped")
        prompt(13)
        editor.click(470, 442)  # Keep draft & play
        switch.minimize()
        step(15)
        expect(1 << 4)  # Previous Y, not draft X.
        step(16)
        expect(0)
        # A delayed minimize from Keep draft & play must not reopen
        # the prompt when the controller brings back the same draft.
        switch.leave()
        step(17)
        switch.restore("controller")
        step(18)
        verify_draft("unsaved-return")
        prompt(19)
        app.key("Return")  # Cancel has initial keyboard focus.
        verify_draft("enter-cancelled")
        print("Controller return kept the draft open. Enter cancelled the next prompt.")
        print(
            "Cancel and Escape kept the draft. Keep draft & play used Y "
            "and restored the same inspector with X."
        )
        switch.leave()
        switch.minimize()
        switch.restore("launcher")
        verify_draft("launcher")
        if WINDOWS:
            switch.leave()
            switch.minimize()
            switch.restore("tray")
            verify_draft("tray")
        # If another program edits the stored layout, reject the changed
        # file and keep the game focused. The draft must remain recoverable.
        changed = saved + b"\n"
        file.write_bytes(changed)
        switch.leave()
        time.sleep(0.55)
        switch.stays_open()
        until("paused input warning", switch.popup)
        assert file.read_bytes() == changed
        file.write_bytes(saved)
        switch.restore("taskbar")
        verify_draft("conflict")
        editor.click(1201, 772)  # Save
        until("Save to commit Xbox X", lambda: file.read_bytes() != saved)
        assert json.loads(file.read_bytes())["default"]["base"]["b"]["output"] == "x"
        editor.click(338, 30)  # Test
        time.sleep(0.45)
        switch.leave()
        time.sleep(0.4)
        switch.stays_open()
        until("previous hint to clear", lambda: not switch.popup())
        ready = home / "watch-ready"
        until("first Test watch", ready.exists)
        ready.unlink()
        step(21)
        until("paused Test corner hint", lambda: switch.popup(resume=True))
        expect(0)
        until("Test hint to expire", lambda: not switch.popup(resume=True))
        until("next Test watch", ready.exists)
        time.sleep(0.4)
        assert not switch.popup(), "A held button repeated the Test reminder"
        step(22)
        assert not switch.popup(), "A release repeated the Test reminder"
        step(23)
        until("Test reminder after a new press", lambda: switch.popup(resume=True))
        expect(0)
        step(24)
        switch.click_resume()
        switch.minimize()
        assert not switch.popup(), "Reminder stayed visible after Play"
        step(25)
        expect(1 << 4)  # The foreground game uses Y.
        step(26)
        expect(0)
        print("Test resumed on a popup click without stealing focus or repeating on hold.")
        switch.restore("taskbar")
        time.sleep(0.3)
        editor.click(245, 36)  # Edit
        time.sleep(0.3)
        editor.click(54, 774)  # Tools
        time.sleep(0.3)
        editor.click(272, 434)  # Controller input
        app.hover(149, 16)
        time.sleep(0.45)
        page = editor.frame("input")
        switch.leave()
        switch.minimize()
        step(27)
        expect(1 << 4)  # The saved game still uses Y, even after saving X in Default.
        step(28)
        expect(0)
        switch.restore("taskbar")
        time.sleep(0.5)
        now = editor.frame("input-back")
        body = (604, 316, 589, 208)
        assert editor.region(page, *body) == editor.region(now, *body)

        # Following the instructions in a second app pauses the demonstration.
        # No game output or edits are allowed to escape from this screen.
        before = file.read_bytes()
        editor.click(1036, 108)  # Advanced
        advanced = editor.frame("advanced")
        switch.leave()
        time.sleep(0.45)
        switch.stays_open()
        switch.restore("taskbar")
        time.sleep(0.35)
        editor.click(1093, 164)  # Watch setup
        app.hover(149, 16)
        time.sleep(0.5)
        switch.leave()
        time.sleep(0.45)
        switch.stays_open()
        switch.restore("taskbar")
        time.sleep(0.38)
        paused = editor.frame("tutorial-paused")
        assert editor.region(paused, *body) != editor.region(advanced, *body)
        time.sleep(1.35)
        assert editor.frame() == paused, "Lost focus but the lesson kept running"
        expect(0)
        editor.click(1261, 765)  # Back to input
        previous = editor.frame("tutorial-back")
        source = (158, 191, 470, 363)
        assert editor.region(previous, *source) == editor.region(advanced, *source)
        editor.click(1160, 108)  # Back to the normal controller page
        assert editor.region(editor.frame(), *body) == editor.region(page, *body)
        assert file.read_bytes() == before
        print(
            "Following Advanced setup paused the lesson and left input and profiles alone."
        )

        # The checked box also moves with the session status.
        checked = [
            y for y in range(446, 502)
            if editor.region(page, 608, y, 18, 1).count(bytes.fromhex("ff7767")) >= 7
        ]
        assert len(checked) >= 10, "Missing checked game switch preference"
        editor.click(617, checked[len(checked) // 2])
        display = profiles / "padrelay-next-display.json"
        until("app switching preference", display.exists)
        assert json.loads(display.read_bytes())["play_on_switch"] is False
        ready.unlink(missing_ok=True)
        switch.leave()
        until("manual play watch", ready.exists)
        time.sleep(0.4)
        switch.stays_open()
        until("previous hint to clear", lambda: not switch.popup())
        step(29)
        until("manual play hint", switch.popup)
        expect(0)
        step(30)
        switch.stays_open()
        switch.restore("taskbar")
        time.sleep(0.35)
        # Changing who reads the controller must keep the editor reachable,
        # even when Steam isn't running and there is no Steam virtual pad.
        # Keep hover out of the comparison and check the card status as well.
        app.hover(149, 16)
        time.sleep(0.25)
        baseline = editor.frame("manual")
        assert not has_return_button(editor, baseline)
        link_status = (172, 570, 376, 74)
        for y, name in [(363, "steam"), (475, "released")]:
            editor.click(1036, 108)  # Advanced
            time.sleep(0.35)
            editor.click(275, y)
            time.sleep(0.85)
            editor.click(1160, 108)  # Back
            app.hover(149, 16)
            waiting = editor.frame(name)
            assert editor.region(waiting, *body) != editor.region(baseline, *body)
            assert has_return_button(editor, waiting), f"No way back from {name}"
            editor.click(700, 423)  # Use PadRelay input on the first page
            app.hover(149, 16)
            time.sleep(0.85)
            restored = editor.frame("direct-after-" + name)
            # Returning from an Advanced screen clears keyboard focus on the
            # checkbox. Compare the mode, connection and saved toggle instead.
            assert input_description(editor, restored) == input_description(editor, baseline)
            assert editor.region(restored, *link_status) == editor.region(
                baseline, *link_status
            )
        assert json.loads(display.read_bytes())["play_on_switch"] is False
        assert json.loads(file.read_bytes())["default"]["base"]["b"]["output"] == "x"
        print(
            "Saved Xbox Y reached Play. Taskbar, controller, and second launch preserved draft X."
        )
        print(
            "Test waited for a click. Manual mode stayed paused. Switched back from Steam Input."
        )
        return input_description(editor, page)


def game_draft(exe, home, output, preferences):
    """The editor may be working on a different game from the one in Play."""
    home.mkdir()
    profiles = settings(home, False)
    (home / "panel").touch()
    library = json.loads(preferences.read_bytes())
    original = library["default"]
    library["games"] = [
        {
            "name": "Harbor racing",
            "executables": [str(home / "Library" / "Harbor.exe")],
            "profile": original,
        },
        library["games"][0],
    ]
    file = profiles / "preferences.json"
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
        # View > Use as a set shortcut > Edit buttons > L4 > Xbox X > Rapid.
        for point in [
            (252, 217),
            (1185, 237),
            (1242, 609),
            (1064, 678),
            (1225, 385),
            (1227, 542),
        ]:
            editor.click(*point)
            time.sleep(0.24)
        app.hover(149, 16)
        draft = editor.frame("game-draft")
        assert file.read_bytes() == saved
        switch.leave()
        switch.minimize()
        if WINDOWS:
            pad = Xbox(stack, home, 1)
            pad.expect(0)
        switch.restore("launcher")
        time.sleep(0.7)
        app.hover(149, 16)
        restored = editor.frame("game-restored")
        for area in [(26, 70, 705, 76), (1020, 173, 320, 536)]:
            assert editor.region(draft, *area) == editor.region(restored, *area), (
                "Opening PadRelay reset the game, set or Rapid settings"
            )
        assert file.read_bytes() == saved
        editor.click(1201, 772)
        until("game draft saved", lambda: file.read_bytes() != saved)
        changed = json.loads(file.read_bytes())
        assert changed["default"] == original
        (layer,) = changed["games"][0]["profile"]["sets"]
        assert layer["hold"] == "back"
        assert layer["changes"]["l4"] == {
            "output": "x",
            "mode": "rapid-held",
            "rate": 10,
        }
        print(
            "Reopening kept the other game's draft and set. Save changed only that game."
        )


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
        class Launch(Session):
            def _session_environment(self):
                return dict(
                    super()._session_environment(),
                    SteamGameId="4294967612" if game_id else "0",
                    SteamVirtualGamepadInfo=str(info) if metadata else "",
                )

        app = Launch(exe, home, 1)
        try:
            editor = Editor(app, SimpleNamespace(scale=1, output=output))
            app.start(timeout=12)
            editor.size(1360, 810)
            time.sleep(0.5)
            editor.click(54, 774)
            time.sleep(0.4)
            editor.click(272, 434)
            app.hover(149, 16)
            time.sleep(1.2)
            view = editor.frame("launch-" + label)
            assert has_return_button(editor, view) == (game_id and metadata), label
            assert not editor.file.exists(), "Controller source leaked into the profile"
            return (
                editor.region(view, 173, 573, 360, 71),
                editor.region(view, 594, 280, 553, 237),
            )
        finally:
            app.finish()

    direct = launch("ordinary")
    assert launch("metadata", metadata=True) == direct
    assert launch("game-id", game_id=True) == direct
    steam = launch("steam", game_id=True, metadata=True)
    assert steam[0] != direct[0], "Steam never took over the controller"
    assert launch("after-steam") == direct
    assert info.read_bytes() == b""
    print(
        "Five launches in one profile passed. The desktop always used PadRelay input."
    )


def stalled_startup(exe, home, output, expected):
    home.mkdir()
    settings(home, False)
    (home / "panel").touch()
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
            WindowsSwitch(app, stack)
        else:
            app.env["PADRELAY_SDL_STALL_ONCE"] = str(marker)
        editor = Editor(app, SimpleNamespace(scale=1, output=output))
        start = time.monotonic()
        app.start(handoff=("--play", "--steam-input"), timeout=20)
        assert 9 < time.monotonic() - start < 20 and marker.exists()
        editor.size(1360, 810)
        editor.click(54, 774)
        time.sleep(0.45)
        editor.click(272, 434)
        time.sleep(0.45)
        # The stalled helper has up to five seconds to exit. Do not click
        # while it is still closing and both input sources are unavailable.
        until(
            "Use PadRelay input after a stall",
            lambda: has_return_button(editor, editor.frame()),
            timeout=9,
        )
        waiting = editor.frame("service-timeout")
        editor.click(700, 423)  # Use PadRelay input
        app.hover(149, 16)
        time.sleep(1.2)
        direct = editor.frame("service-recovered")
        area = (604, 320, 550, 104)
        assert editor.region(waiting, *area) != editor.region(direct, *area)
        assert input_description(editor, direct) == expected
        assert not editor.file.exists()
        print(
            "A stalled sign-in helper timed out, exposed the editor and allowed PadRelay input."
        )


if __name__ == "__main__":
    import argparse

    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path)
    options = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="padrelay-switch-") as directory:
        root = Path(directory)
        exe = build(root, delay_pause_reply)
        launch_game(exe, root / "game-launch", options.output)
        connect_in_game(exe, root / "connect", options.output)
        expected = run(exe, root / "home", options.output)
        game_draft(
            exe,
            root / "game",
            options.output,
            root / "home/PadRelay-Next/preferences.json",
        )
        stalled_startup(exe, root / "stall", options.output, expected)
        launch_sources(exe, root / "launches", options.output)

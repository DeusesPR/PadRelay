"""Test couch startup with real Windows dialogs on a private desktop.

Only a disposable copy of the source sees the test registry, power and session
adapters. Use the existing mock SDL, input driver and private tray from QA.
"""
import ctypes as c
import json
import shutil
import subprocess
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path
from types import SimpleNamespace

import desktop_windows as win
import windows_session as ws
from editor_ui import Editor


def prepare(stage):
    def replace(file, old, new, end=None):
        path = stage / "src" / file
        text = path.read_text(encoding="utf8")
        assert text.count(old) == 1, old
        if end:
            start = text.index(old)
            old = text[start:text.index(end, start)]
        path.write_text(text.replace(old, new), encoding="utf8")

    replace("tray/startup.rs", "    impl Hkcu {", '''
    impl Hkcu {
        fn file(&self) -> std::path::PathBuf {
            std::path::PathBuf::from(std::env::var_os("PADRELAY_QA_DIR").unwrap())
                .join(if self.0 == WINDOWS_RUN_KEY { "startup" } else { "selection" })
        }
    }
    impl RunRegistry for Hkcu {
        fn get_string(&self, _: &str) -> Result<Option<String>, String> {
            Ok(std::fs::read_to_string(self.file()).ok())
        }
        fn set_string(&mut self, _: &str, value: &str) -> Result<(), String> {
            if self.0 == WINDOWS_RUN_KEY && self.file().with_file_name("fail").exists() {
                return Err("Startup disabled by test policy.".into())
            }
            std::fs::write(self.file(), value).map_err(|e|e.to_string())
        }
        fn delete_value(&mut self, _: &str) -> Result<(), String> {
            std::fs::remove_file(self.file()).map_err(|e|e.to_string())
        }
    }
''', "    pub(super) fn startup_enabled()")
    flag = 'std::path::PathBuf::from(std::env::var_os("PADRELAY_QA_DIR").unwrap()).join'
    replace("tray/couch.rs", "manage::elevation() != Some(false)", flag + '("admin").exists()')
    replace("signin/session.rs", "pub(crate) fn owns_unlocked_console() -> bool {",
            'pub(crate) fn owns_unlocked_console() -> bool { !' + flag + '("locked").exists()',
            "\n}")
    replace("tray/windows.rs", "WTSRegisterSessionNotification(hwnd, 0) != 0",
            '!' + flag + '("no-wts").exists()')
    replace("tray/windows.rs", "WTSUnRegisterSessionNotification(hwnd);", "")
    replace("wake.rs", "fn with_devices<T>", r'''
fn with_devices<T>(action: impl FnOnce(&Devices) -> T) -> Result<T, String> {
    let present: BTreeSet<String> = [r"USB\VID_28DE&PID_1304".into()].into();
    let armed = if ''' + flag + '''("wake").exists() { present.clone() } else { BTreeSet::new() };
    Ok(action(&Devices { programmable: present.clone(), present, armed }))
}
''', "pub(crate) fn scan")
    replace("wake.rs", "fn enable() ->", '''
fn enable() -> Result<(), String> { Err("Test only".into()) }
pub fn enable_from_ui(_: isize) -> Result<(), String> {
    std::fs::write(''' + flag + '''("wake"), b"").map_err(|e|e.to_string())
}
''', "pub(crate) fn cli")
    replace("signin.rs", "pub fn status() -> Status {",
            "pub fn status() -> Status { return Status::Enabled;")
    replace("editor/version.rs", "if self.offline || !cfg!(windows) {", "if true {")


def dialog(app, title):
    found = []

    @win.winproc
    def examine(h, _):
        pid = win.DWORD()
        if win.getpid(h, c.byref(pid)) and pid.value == app.pid and win.visible(h):
            name = c.create_unicode_buffer(128)
            win.title(h, name, len(name))
            if name.value == title:
                found.append(h)
        return True

    win.enum(app.desktop, examine, 0)
    return found[0] if found else None


def pick_file(app, path, title):
    picker = ws.until("picker", lambda: dialog(app, title))
    children = win.func(win.u, "EnumChildWindows", win.BOOL, win.HWND, win.winproc, win.LPARAM)
    parent = win.func(win.u, "GetParent", win.HWND, win.HWND)
    control_id = win.func(win.u, "GetDlgCtrlID", c.c_int, win.HWND)
    send = win.func(win.u, "SendMessageW", win.LPARAM, win.HWND, c.c_uint, win.WPARAM, win.LPARAM)

    def filename():
        found = []

        @win.winproc
        def examine(h, _):
            name = c.create_unicode_buffer(64)
            win.window_class(h, name, len(name))
            if name.value == "Edit" and control_id(parent(h)) == 1148:
                found.append(h)
            return True

        children(picker, examine, 0)
        return found[0] if found else None

    field = ws.until("file name", filename)
    value = c.create_unicode_buffer(str(path))
    win.require(send(field, 0xC, 0, c.addressof(value)))
    win.require(win.post(picker, 0x111, 1, 0))


def choose(editor, path, x=1130, y=510, confirmation="Confirm startup app"):
    editor.click(x, y)
    pick_file(editor.app, path, "Choose an app or shortcut")
    confirm = ws.until("confirmation", lambda: dialog(editor.app, confirmation))
    win.require(win.post(confirm, 0x111, 6, 0))
    time.sleep(0.5)


def create_apps(root):
    folder = root / "My Game Library"
    folder.mkdir()
    source = root / "fake.rs"
    source.write_text("""#![windows_subsystem = "windows"]
use std::io::Write;
fn main() {
    let name = std::env::current_exe().unwrap();
    let base = name.file_name().unwrap().to_str().unwrap();
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let root = name.parent().unwrap();
    let here = std::env::current_dir().unwrap();
    let direct = base.starts_with("Couch");
    if direct {
        assert!(args.is_empty());
        assert_eq!(here, root);
    } else {
        assert_eq!(args, ["--profile", "Living room", "--fullscreen"]);
        assert_eq!(here, root.join("custom folder"));
    }
    let mut runs = std::fs::OpenOptions::new().append(true).create(true)
        .open(root.join("runs.txt")).unwrap();
    writeln!(runs, "{base}").unwrap();
    if direct { std::thread::sleep(std::time::Duration::from_secs(3)); }
}""")
    target = folder / "Personal setup.exe"
    subprocess.run(["rustc", "--edition", "2024", source, "-o", target], check=True)
    shutil.copyfile(target, folder / "Couch.bin.exe")
    (folder / "custom folder").mkdir()
    subprocess.run(["pwsh.exe", "-NoProfile", "-Command", """
        $ErrorActionPreference = "Stop"
        $shell = New-Object -ComObject WScript.Shell
        $lnk = $shell.CreateShortcut((Join-Path $pwd "My TV setup.lnk"))
        $lnk.TargetPath = Join-Path $pwd "Personal setup.exe"
        $lnk.Arguments = '--profile "Living room" --fullscreen'
        $lnk.WorkingDirectory = Join-Path $pwd "custom folder"
        $lnk.Save()
    """], cwd=folder, check=True)
    return folder / "My TV setup.lnk"


def verify_quick_setup(exe, root, output):
    home = root / "quick"
    home.mkdir()
    game = home / "Rally.exe"
    game.write_bytes(b"test game")
    app = win.Window(exe, home, 1)
    try:
        app.start(timeout=30)
        ed = Editor(app, SimpleNamespace(scale=1, output=output))
        ed.size(1360, 810)
        ed.park()
        ed.frame("controls-quick")
        ed.click(1115, 210)
        time.sleep(0.3)
        ed.click(1115, 252)
        ed.expect("guide", output="open-editor")
        ed.open("games")
        ed.park()
        ed.frame("games-first")
        ed.click(310, 325)
        time.sleep(0.5)
        ed.click(1110, 151)
        pick_file(app, game, "Choose the file that stays open while you play")
        time.sleep(0.6)
        ed.click(1150, 755)
        ws.until("game profile", lambda: len(ed.saved().get("games", [])) == 1)
        assert ed.binding("guide", game=0)["output"] == "open-editor"
        ed.click(257, 357)
        time.sleep(0.3)
        ed.click(1115, 310)
        ws.until("per-game overlay", lambda: ed.binding("guide", game=0)["output"] == "key-9")
        assert ed.binding("guide")["output"] == "open-editor"
        print("OK Quick setup and separate game controls", flush=True)
    finally:
        app.finish()


def verify_buttons(exe, root, output, target):
    direct = target.suffix == ".exe"
    home = root / ("direct" if direct else "buttons")
    home.mkdir()
    (home / "script").write_text("""poll 1000000000
add 11 0x28de 0x1302
end
poll 1100000000
button 11 5 1 1100000000
end
poll 1200000000
button 11 5 0 1200000000
end
poll 1300000000
button 11 5 1 1300000000
end
""")
    (home / "cursor").write_text("0")
    runs = target.parent / "runs.txt"
    before = len(ws.rows(runs))
    app = ws.startup(exe, home, ())
    try:
        app.sign_in()
        ws.until("editor", app.find)
        time.sleep(0.7)
        ed = Editor(app, SimpleNamespace(scale=1, output=output))
        ed.size(1360, 810)
        ed.click(257, 357)
        ed.park()
        ed.frame("steam-actions")
        if not direct:
            ed.click(1115, 310)
            ed.expect("guide", output="key-9", also="key-160", mode="held")
            ed.click(1115, 357)
            ed.expect("guide", output="key-71", also="key-91", mode="held")
            ed.park()
            ed.frame("game-bar")  # Let the action panel finish relayout after the save.
            ed.click(1115, 495)  # Xbox Guide must drop the overlay modifier.
            ed.expect("guide", output="guide")
            assert not ed.binding("guide").get("also")
            ed.click(743, 142)
            ed.expect("guide", output="key-71", also="key-91")
        choose(ed, target, 1115, 403, "Assign app to button")
        ed.expect("guide", output="open-app")
        ed.park()
        ed.frame("button-exe" if direct else "button-app")
        ed.click(1304, 143)  # Reset only this button, then recover the app with Undo.
        ed.expect("guide", output="guide")
        ed.click(743, 142)
        ed.expect("guide", output="open-app")
        assert not (home / "startup").exists() and not (home / "selection").exists()
        assert len(ws.rows(runs)) == before
        app.minimize()
        with ExitStack() as stack:
            pad = ws.Xbox(stack, home, 1)
            pad.expect()
            ws.advance_cursor(home, 1)
            ws.until("app on press", lambda: len(ws.rows(runs)) == before + 1)
            time.sleep(1.5)
            assert len(ws.rows(runs)) == before + 1
            ws.advance_cursor(home, 2)
            ws.advance_cursor(home, 3)
            if direct:
                # The test executable keeps running without a window for three seconds.
                time.sleep(0.8)
                assert len(ws.rows(runs)) == before + 1
            else:
                ws.until("shortcut after release", lambda: len(ws.rows(runs)) == before + 2)
        print(f"OK Steam, overlay presets, {target.suffix} presses and startup unchanged", flush=True)
    finally:
        app.finish()


def verify(exe, root, output):
    link = create_apps(root)
    runs = link.parent / "runs.txt"

    def count():
        return len(ws.rows(runs))

    def start(name, args):
        home = root / name
        home.mkdir()
        (home / "script").write_text("poll 1000000000\nend\n")
        (home / "cursor").write_text("0")
        return home, ws.startup(exe, home, args)

    def post(msg, arg):
        win.require(win.post(app.tray_handle(), msg, arg, 0))
        time.sleep(0.35)

    home, app = start("editor", ())
    selection = home / "selection"
    startup = home / "startup"

    def selected():
        if selection.exists() and selection.stat().st_size:
            return json.loads(selection.read_bytes())

    try:
        app.sign_in()
        ws.until("editor", app.find)
        time.sleep(0.7)
        ed = Editor(app, SimpleNamespace(scale=1, output=output))
        ed.size(1360, 810)
        ed.settings(3)
        ed.park()
        ed.frame("choose")
        (home / "fail").touch()
        choose(ed, link)
        assert not selection.exists() and not startup.exists()
        ed.frame("startup-failed")
        (home / "fail").unlink()
        choose(ed, link)
        ws.until("saved shortcut", selected)
        assert Path(selected()["source"]) == link and startup.exists()
        assert b"fullscreen" not in selection.read_bytes()
        assert count() == 0
        ed.park()
        ed.frame("active")
        ed.click(960, 510)  # Open now
        ws.until("shortcut launch with arguments and Start in", lambda: count() == 1)
        time.sleep(0.4)
        ed.click(1168, 554)
        ws.until("sign-in only", lambda: selected()["sign_in_only"])
        post(0x2B1, 7)
        post(0x2B1, 8)
        assert count() == 1
        ed.click(1168, 554)
        ws.until("unlock enabled", lambda: not selected()["sign_in_only"])
        print("OK picker, failed setup rollback, launch options and sign-in-only setting", flush=True)

        # The screen may stay locked briefly after the unlock event.
        locked = home / "locked"
        locked.touch()
        post(0x218, 4)   # suspend
        post(0x218, 18)  # maintenance
        post(0x218, 7)   # user resume
        post(0x2B1, 7)   # lock
        post(0x2B1, 8)   # unlock
        assert count() == 1
        locked.unlink()
        ws.until("unlock retry", lambda: count() == 2)
        post(0x2B1, 8)
        post(0x218, 7)
        time.sleep(1.1)
        assert count() == 2
        post(0x218, 4)
        post(0x218, 18)
        time.sleep(1.1)
        assert count() == 2
        post(0x218, 7)
        ws.until("interactive wake", lambda: count() == 3)
        (home / "admin").touch()
        post(0x218, 4)
        post(0x218, 7)
        time.sleep(1.2)
        assert count() == 3
        (home / "admin").unlink()
        print("OK lock, retry, duplicate events, interactive and maintenance wake, elevation", flush=True)
        ed.click(1134, 320)
        ws.until("simulated wake", lambda: (home / "wake").exists())
        time.sleep(0.5)
        # Clear the simulated elevation warning and leave a normal setup visible.
        ed.click(1168, 537)
        ws.until("switch off", lambda: selected()["sign_in_only"])
        ed.click(1168, 537)
        ws.until("switch on", lambda: not selected()["sign_in_only"])
        ed.size(800, 470)
        app.hover(540, 320)
        app.scroll(12)
        time.sleep(0.4)
        ed.park()
        ed.frame("compact")
        ed.size(1360, 810)
        time.sleep(0.4)
        ed.frame("after-wake")
        saved = json.loads(selection.read_bytes())
        saved["sign_in_only"] = True
        startup_value = startup.read_bytes()
        ed.click(1150, 510)
        ws.until("forget app", lambda: not selection.exists())
        assert startup.read_bytes() == startup_value
        choose(ed, link.parent / "Couch.bin.exe", y=493)
        ed.click(960, 493)
        ws.until("direct executable", lambda: count() == 4)
        time.sleep(0.4)
        ed.click(960, 493)
        time.sleep(0.6)
        assert count() == 4
        ed.park()
        ed.frame("already-running")
    finally:
        app.finish()

    home, app = start("login", ("--play",))
    (home / "selection").write_text(json.dumps(saved))
    (home / "locked").touch()
    (home / "no-wts").touch()
    (home / "startup").write_bytes(startup_value)
    try:
        app.sign_in()
        (home / "no-wts").unlink()
        time.sleep(5.5)
        assert count() == 4
        (home / "locked").unlink()
        # Windows sometimes starts apps before the desktop is available
        # without sending a matching unlock notification at sign-in.
        ws.until("delayed Windows startup", lambda: count() == 5)
        post(0x2B1, 8)
        time.sleep(0.5)
        assert count() == 5
        print("OK sign-in with a saved shortcut, no duplicate at unlock", flush=True)
    finally:
        app.finish()

    home, app = start("paused", ())
    (home / "selection").write_text(json.dumps(saved))
    try:
        app.sign_in()
        ws.until("editor", app.find)
        time.sleep(0.7)
        ed = Editor(app, SimpleNamespace(scale=1, output=output))
        ed.size(1360, 810)
        ed.settings(3)
        ed.park()
        ed.frame("paused")
        ed.click(960, 510)
        ws.until("Open now while paused", lambda: count() == 6)
        assert not (home / "startup").exists()
        print("OK Open now while paused leaves startup disabled", flush=True)
    finally:
        app.finish()

    verify_buttons(exe, root, output, link)
    verify_buttons(exe, root, output, link.parent / "Couch.bin.exe")
    verify_quick_setup(exe, root, output)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Tests require Python assertions.")
    with tempfile.TemporaryDirectory() as raw:
        root = Path(raw)
        verify(ws.build(root, prepare, mock_startup=False), root, None)

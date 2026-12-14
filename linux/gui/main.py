"""PadRelay desktop. Only the native relay sends input to games."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading

import gi
gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gtk, Gdk, GdkPixbuf, GLib

from controller import ControllerView
from games import GameLibrary

from widgets import box, put, button, label, short, clear, combo, slider, question, style
from profile_model import Draft, atomic, read, dump, parse, name
from inspector import Inspector
from tools_dialog import settings, output_ready

ROOT = Path(__file__).resolve().parent.parent
BINARY = ROOT / "bin/padrelay"
ART = ROOT / "art"
ICON = ART / "icon.png"
if not BINARY.exists():
    BINARY = ROOT.parent / "dist/linux/build/padrelay"
    ART = ROOT.parent / "standalone/art"
    ICON = ROOT.parent / "assets/logo/padrelay-256.png"
CONFIG = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config") / "padrelay"


class Editor(Gtk.ApplicationWindow, Inspector):
    def __init__(self, app):
        super().__init__(application=app, title="PadRelay")
        monitor = self.get_display().get_primary_monitor() or self.get_display().get_monitor(0)
        space = monitor.get_workarea()
        self.set_default_size(min(1250, space.width - 30), min(790, space.height - 70))
        self.set_position(Gtk.WindowPosition.CENTER)
        self.temp = tempfile.TemporaryDirectory(prefix="padrelay-")
        self.snapshot = Path(self.temp.name) / "controls.conf"
        self.defaults = read(BINARY, self.snapshot)
        self.library = GameLibrary(CONFIG)
        self.game = self.selected = ""
        self.draft = Draft(read(BINARY, self.path()), self.defaults)
        self.mode = "both"
        self.setting = self.listening = self.testing = self.playing = False
        self.child = None
        self.watch = self.reload_id = 0
        self.held = set()
        self.state = {}
        self.set_icon_from_file(str(ICON))
        header = Gtk.HeaderBar(show_close_button=True)
        self.set_titlebar(header)
        nav = box(gap=6)
        header.pack_start(nav)
        put(nav, Gtk.Image.new_from_pixbuf(GdkPixbuf.Pixbuf.new_from_file_at_scale(str(ICON), 32, 32, True)))
        put(nav, label("PadRelay    ", "brand"))
        self.edit_tab = put(nav, button("Edit", lambda: self.test(False), "nav"))
        self.test_tab = put(nav, button("Test", lambda: self.test(True), "nav"))
        self.share = put(nav, button("Layouts & sharing", self.layouts, "nav"))
        put(nav, button("Guide", self.guide, "nav"))
        put(nav, button("Settings", lambda: settings(self, CONFIG), "nav"))
        self.status = short("Connecting…", 23, "signal")
        header.pack_end(self.status)
        body = box(True, 0)
        self.add(body)
        self.bar = put(body, box(gap=16, margin=14))
        put(body, Gtk.Separator())
        area = put(body, box(gap=0, css="canvas"), True)
        self.view = put(area, ControllerView(str(ART), self.pick), True)
        self.scroll = put(area, style(Gtk.ScrolledWindow(), "panel"))
        self.scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.scroll.set_size_request(328, -1)
        self.side = box(True, 12, 18, "panel")
        self.scroll.add(self.side)
        put(body, Gtk.Separator())
        foot = put(body, box(margin=12))
        self.actions = put(foot, box())
        put(self.actions, button("Vibration", self.rumble))
        self.listen = put(self.actions, button("Press to edit", self.arm))
        self.undo_btn = put(self.actions, button("Undo", lambda: self.undo(-1), "flat"))
        self.redo_btn = put(self.actions, button("Redo", lambda: self.undo(1), "flat"))
        self.hint = put(foot, short("", 42, "dim-label"), True)
        self.save_btn = put(foot, button("Save", self.save))
        self.play_btn = put(foot, button("Save & play", self.play, "suggested-action"))
        self.toolbar()
        self.connect("delete-event", lambda *_: not self.confirm())
        self.connect("destroy", self.shutdown)
        self.connect("window-state-event", self.window_state)
        self.show_all()
        self.done()
        self.preview()

    def info(self, title, text):
        question(self, title, text, "OK", None)

    def guide(self):
        if not question(self, "Welcome to PadRelay",
                        "Connect your Steam Controller by USB-C, puck or Bluetooth. You can also edit and test offline.\n\n"
                        "Click a control to change it. Choose Switch sets to give a button a second layout while held.\n\n"
                        "Test shows what the game would receive. Save & play minimizes PadRelay and starts game input. Restore the window to pause and edit.",
                        "Customize controls", "Open Test"):
            self.test(True)
        else:
            self.test(False)
        atomic(CONFIG / "welcome-seen", "1\n")

    def path(self):
        return self.library.path(self.game) if self.game else CONFIG / "profile.conf"

    def toolbar(self):
        clear(self.bar)
        def group(title):
            col = put(self.bar, box(True, 5))
            put(col, label(title, "small dim-label"))
            return put(col, box(gap=5))
        games = group("Game profile")
        put(games, combo({"": "Default profile", **self.library.profiles()}, self.game, self.choose, 16))
        put(games, button("+ Add game", self.add_game))
        sets = group("Editing set")
        put(sets, combo({"": "Base controls", **{s: s.title() for s in self.draft.layers()}},
                        self.draft.layer, self.select_layer, 14))
        put(sets, button("+ New set", self.set_editor))
        if self.draft.layer:
            layer = self.draft.layer
            put(sets, button("Shortcut", lambda: self.set_editor(self.draft.data["set."+layer]["trigger"], layer)))
        put(self.bar, box(), True)
        views = group("Controller view")
        for mode in ("both", "front", "back"):
            put(views, button(mode.title(), lambda m=mode: self.set_view(m),
                              "chosen" if mode == self.mode else "flat"))
        put(views, button("Gyro", lambda: self.pick("gyro"), "flat"))
        self.bar.show_all()

    def set_view(self, mode):
        self.mode = mode
        self.view.set_view(mode)
        self.toolbar()

    def select_layer(self, layer):
        self.draft.layer = layer
        self.done()
        self.toolbar()

    def confirm(self):
        return not self.draft.dirty or question(self, "Discard unsaved changes?",
            "Choose Cancel to go back and save your controls.", "Discard")

    def add_game(self):
        if self.confirm():
            game = self.library.choose(self)
            if game:
                self.choose(game, True)

    def choose(self, game, confirmed=False):
        if not confirmed and not self.confirm():
            self.toolbar()
            return
        old = self.game
        self.game = game
        try:
            path = self.path()
            new = bool(game and not path.exists())
            draft = Draft(read(BINARY, CONFIG / "profile.conf" if new else path), self.defaults)
            if new:
                draft.saved = ""
        except (ValueError, OSError) as exc:
            self.game = old
            self.info("Could not open profile", str(exc))
            self.toolbar()
            return
        self.draft = draft
        self.select_layer("")
        self.changed()
        if new:
            self.hint.set_text("Copied from Default profile. Save to activate.")

    def layouts(self):
        from sharing import choose_layout
        text = choose_layout(self, dump(self.draft.data), self.defaults)
        if text:
            try:
                data = parse(self.validate(text))
            except (ValueError, OSError) as exc:
                return self.info("Cannot import layout", str(exc))
            self.draft.data = data
            self.select_layer("")
            self.changed()

    def validate(self, text):
        path = self.snapshot.with_name("check.conf")
        atomic(path, text)
        return read(BINARY, path)

    def save(self):
        try:
            text = dump(self.draft.data)
            self.validate(text)
            atomic(self.path(), text)
        except (OSError, ValueError) as exc:
            self.info("Could not save controls", str(exc))
            return False
        self.draft.saved = text
        self.refresh()
        return True

    def measure(self, key, slider):
        if not self.state.get("players"):
            return self.info("Connect a controller", "Choose a connected pad in Test before measuring drift.")
        if not question(self, "Rest your controller on a flat surface",
                        "Leave the stick centered for three seconds. PadRelay will suggest a deadzone for this profile.", "Measure"):
            return
        index = 0 if key == "left-stick" else 2
        dialog = Gtk.Dialog(title="Measuring stick drift", transient_for=self, modal=True)
        bar = put(dialog.get_content_area(), Gtk.ProgressBar(show_text=True, text="Keep the stick centered"))
        bar.set_size_request(320, 48)
        dialog.add_button("Cancel", Gtk.ResponseType.CANCEL)
        dialog.show_all()
        samples = []
        def sample():
            x, y = self.state["axes"][index:index+2]
            samples.append((x*x + y*y)**0.5 * 100 / 32767)
            bar.set_fraction(len(samples)/90)
            if len(samples) >= 90 or not self.state["players"]:
                dialog.response(Gtk.ResponseType.OK)
            return True
        timer = GLib.timeout_add(33, sample)
        result = dialog.run()
        GLib.source_remove(timer)
        dialog.destroy()
        if result == Gtk.ResponseType.OK:
            if not self.state["players"] or max(samples) > 30:
                return self.info("Measurement interrupted", "Reconnect the controller or let go of the stick and try again.")
            suggested = int(max(samples)) + 2
            if question(self, f"Set deadzone to {suggested}%?",
                        f"Maximum movement at rest was {max(samples):.1f}%. Test the new setting before saving.", "Apply"):
                slider.set_value(suggested)

    def arm(self):
        self.listening = not self.listening
        self.refresh()

    def rumble(self):
        self.done()
        self.panel("Vibration")
        general = self.draft.data["general"]
        def adjust(value):
            general["rumble_scale"] = value
            self.changed()
        slider(self.side, "Game vibration", general["rumble_scale"], 0, 100, adjust)
        put(self.side, label("Adjust the strength of vibration from games. Choose 0% to turn it off.", "dim-label", True))
        self.side.show_all()

    def undo(self, delta):
        self.draft.undo(delta)
        self.done()
        self.toolbar()
        self.changed()

    def changed(self):
        self.draft.record()
        self.refresh()
        if self.reload_id:
            GLib.source_remove(self.reload_id)
        self.reload_id = GLib.timeout_add(120, self.reload_preview)

    def reload_preview(self):
        self.reload_id = 0
        if not self.playing:
            atomic(self.snapshot, dump(self.draft.data))
            self.send("reload")

    def refresh(self):
        self.labels, self.marked = self.draft.labels()
        self.draw_state()
        self.bar.set_sensitive(not (self.testing or self.setting))
        self.actions.set_sensitive(not (self.testing or self.setting))
        self.share.set_sensitive(not (self.testing or self.setting))
        self.save_btn.set_sensitive(self.draft.dirty and not self.setting)
        self.play_btn.set_sensitive(not self.setting)
        self.play_btn.set_label("Save & play" if self.draft.dirty else "Minimize to play")
        self.undo_btn.set_sensitive(self.draft.index > 0)
        self.redo_btn.set_sensitive(self.draft.index < len(self.draft.history)-1)
        self.listen.set_label("Listening…" if self.listening else "Press to edit")
        self.hint.set_text("Test only · Game input paused" if self.testing else
                           "Choose a shortcut" if self.setting else "Press a controller button" if self.listening else
                           "Unsaved changes" if self.draft.dirty else "Click a control to edit")
        for tab, active in [(self.edit_tab, not self.testing), (self.test_tab, self.testing)]:
            ctx = tab.get_style_context()
            (ctx.add_class if active else ctx.remove_class)("chosen")

    def draw_state(self):
        self.view.update_state(self.labels, self.marked, self.selected, set(self.state.get("pressed", [])))


    def test(self, enabled):
        self.release_all()
        self.testing = False
        self.done()
        if not enabled:
            return
        self.testing = True
        if self.reload_id:
            GLib.source_remove(self.reload_id)
            self.reload_preview()
        self.panel("Test controls")
        put(self.side, combo({str(i): "Pad " + str(i) for i in range(1, 5)}, str(self.state.get("player", 1)),
                             lambda i: self.send("player " + i)))
        put(self.side, label("Click controls to hold them. Click again to release. Try your set shortcut first.", "dim-label", True))
        self.values = []
        for title in ("Active set", "Controller input", "Game receives"):
            put(self.side, label(title, "dim-label"))
            self.values.append(put(self.side, label("—", "accent" if len(self.values) == 2 else "", True)))
        self.repeat = put(self.side, label("", "signal"))
        self.axes = []
        for title in ("Left stick", "Right stick", "L2", "R2"):
            bar = put(self.side, Gtk.ProgressBar(show_text=True, text=title))
            self.axes.append(bar)
        put(self.side, button("Release simulated controls", self.release_all))
        put(self.side, button("Back to editing", self.done))
        self.side.show_all()
        self.refresh()
        self.show_sample()

    def show_sample(self):
        s = self.state
        outputs = s.get("outputs", [])
        rapid = s.get("rapid", 0)
        if outputs or not rapid:
            self.values[2].set_text(" + ".join(outputs) or "—")
        self.values[0].set_text(s.get("set") or "Base controls")
        self.values[1].set_text(" + ".join(map(name, s.get("pressed", []))) or "—")
        self.repeat.set_text(f"Rapid · {rapid}/s     Presses  {s['count']}" if rapid else "")
        x, y, u, v, lt, rt = s.get("axes", [0]*6)
        for bar, level in zip(self.axes, ((x*x+y*y)**0.5, (u*u+v*v)**0.5, lt, rt)):
            bar.set_fraction(max(0, min(1, level / 32767)))

    def send(self, line):
        if self.child and self.child.stdin:
            try:
                self.child.stdin.write((line + "\n").encode())
                self.child.stdin.flush()
            except BrokenPipeError:
                pass

    def simulate(self, key):
        self.send(("up " if key in self.held else "down ") + key)
        self.held.symmetric_difference_update({key})

    def release_all(self):
        for key in list(self.held):
            self.simulate(key)

    def preview(self):
        atomic(self.snapshot, dump(self.draft.data))
        self.state = {}
        self.buffer = b""
        self.child = subprocess.Popen([BINARY, "preview", "--profile", self.snapshot],
                                      stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.watch = GLib.io_add_watch(self.child.stdout, GLib.PRIORITY_DEFAULT,
                                      GLib.IO_IN | GLib.IO_HUP, self.receive)

    def receive(self, pipe, condition):
        chunk = os.read(pipe.fileno(), 65536)
        if not chunk:
            self.status.set_text("Preview stopped")
            self.watch = 0
            return False
        *lines, self.buffer = (self.buffer + chunk).split(b"\n")
        for line in lines:
            s = json.loads(line)
            was = set(self.state.get("pressed", []))
            buttons = set(s["pressed"])
            self.state = s
            status = f"{s['players']} connected" if s["players"] else "Offline"
            if s["battery"] >= 0:
                status += f"  ·  {s['battery']}%"
            if status != self.status.get_text():
                self.status.set_text(status)
            if self.testing:
                self.show_sample()
            elif (self.setting or self.listening) and buttons - was:
                self.listening = False
                self.pick(sorted(buttons - was)[0])
            if buttons != was:
                self.draw_state()
        return True

    def stop(self):
        if self.watch:
            GLib.source_remove(self.watch)
            self.watch = 0
        child, self.child = self.child, None
        if child:
            child.terminate()
            try:
                child.wait(timeout=1)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
            if child.stdin:
                child.stdin.close()
                child.stdout.close()

    def shutdown(self, *_):
        self.playing = False
        if self.reload_id:
            GLib.source_remove(self.reload_id)
        self.stop()
        self.temp.cleanup()

    def play(self):
        if self.draft.dirty and not self.save():
            return
        if not output_ready():
            return self.info("Game output needs permission",
                "Install the PadRelay desktop package, restart Linux and reconnect the controller. "
                "You can still edit and test without access to /dev/uinput.")
        self.test(False)
        self.stop()
        self.playing = True
        self.active = None
        self.generation = object()
        self.iconify()
        self.connect_restore = self.connect("focus-in-event", lambda *_: self.resume())
        self.check_game()

    def check_game(self):
        if not self.playing:
            return
        token = self.generation
        def detect():
            try:
                game = self.library.running()
                path = self.library.path(game) if game else CONFIG / "profile.conf"
                if not path.is_file():
                    path = CONFIG / "profile.conf"
                text = read(BINARY, path) if path != self.active else None
                GLib.idle_add(self.run_game, token, path, text)
            except (OSError, ValueError, subprocess.SubprocessError) as exc:
                GLib.idle_add(self.run_game, token, None, str(exc))
        threading.Thread(target=detect, daemon=True).start()

    def run_game(self, token, path, text):
        if not self.playing or token is not self.generation:
            return
        if path is None or (self.child and self.child.poll() is not None):
            self.present()
            self.resume()
            self.info("Game output stopped", text if path is None else "Reconnect the controller and check Linux input permissions.")
            return
        if text is not None:
            atomic(self.snapshot, text)
            self.active = path
        if not self.child:
            self.child = subprocess.Popen([BINARY, "run", "--profile", self.snapshot])
        self.watch = GLib.timeout_add_seconds(2, self.next_check)

    def next_check(self):
        self.watch = 0
        self.check_game()

    def resume(self):
        if self.playing:
            self.disconnect(self.connect_restore)
            self.playing = False
            self.stop()
            self.preview()

    def window_state(self, widget, event):
        if event.changed_mask & Gdk.WindowState.ICONIFIED and not event.new_window_state & Gdk.WindowState.ICONIFIED:
            self.resume()


def activate(app):
    win = app.get_active_window()
    if win:
        win.present()
        if isinstance(win, Editor):
            win.resume()
        return
    Gtk.Settings.get_default().set_property("gtk-application-prefer-dark-theme", True)
    css = Gtk.CssProvider()
    css.load_from_path(str(ROOT / "gui/theme.css"))
    Gtk.StyleContext.add_provider_for_screen(Gdk.Screen.get_default(), css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
    try:
        win = Editor(app)
    except (ValueError, OSError, subprocess.SubprocessError) as exc:
        question(None, "PadRelay could not open your profile", str(exc), "Close", None)
        app.quit()
        return
    if not (CONFIG / "welcome-seen").exists():
        win.guide()
    elif "--play" in sys.argv:
        GLib.timeout_add(400, win.play)


if __name__ == "__main__":
    app = Gtk.Application(application_id="io.github.deusespr.padrelay")
    app.connect("activate", activate)
    raise SystemExit(app.run([sys.argv[0]]))

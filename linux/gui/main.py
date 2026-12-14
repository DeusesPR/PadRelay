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
import backups
import players
from feedback import Feedback
from games import GameLibrary

from widgets import box, put, button, label, short, clear, combo, slider, question, style
from profile_model import Draft, atomic, read, dump, parse, name
from inspector import Inspector
from navigation import Navigation, icon_button
from tools_dialog import settings, output_ready, Desktop

ROOT = Path(__file__).resolve().parent.parent
BINARY = ROOT / "bin/padrelay"
ART = ROOT / "art"
ICON = ART / "icon.png"
if not BINARY.exists():
    BINARY = ROOT.parent / "dist/linux/build/padrelay"
    ART = ROOT.parent / "standalone/art"
    ICON = ROOT.parent / "assets/logo/padrelay-256.png"
CONFIG = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config") / "padrelay"


class Editor(Gtk.ApplicationWindow, Inspector, Navigation):
    def __init__(self, app):
        super().__init__(application=app, title="PadRelay")
        monitor = self.get_display().get_primary_monitor() or self.get_display().get_monitor(0)
        space = monitor.get_workarea()
        self.set_default_size(min(1360, space.width - 30), min(845, space.height - 70))
        self.set_position(Gtk.WindowPosition.CENTER)
        self.temp = tempfile.TemporaryDirectory(prefix="padrelay-")
        self.snapshot = Path(self.temp.name) / "controls.conf"
        self.defaults = read(BINARY, self.snapshot)
        self.library = GameLibrary(CONFIG)
        self.game = self.selected = ""
        self.pins = [None]*4
        self.events = self.return_player = 0
        self.return_ready = False
        self.feedback = Feedback(self, CONFIG, ICON, self.rumble_cue)
        try:
            text = read(BINARY, self.path())
        except (ValueError, OSError):
            text = backups.restore(self, self.path(), self.validate)
            if not text:
                raise
            backups.save(self.path(), text, self.validate)
        self.draft = Draft(text, self.defaults)
        self.mode = "both"
        self.setting = self.listening = self.testing = self.playing = False
        self.child = None
        self.watch = self.reload_id = 0
        self.held = set()
        self.shortcut_held = []
        self.release_timer = 0
        self.example = ""
        self.state = {}
        self.set_icon_from_file(str(ICON))
        header = Gtk.HeaderBar(show_close_button=True)
        self.set_titlebar(header)
        nav = box(gap=6)
        header.pack_start(nav)
        put(nav, Gtk.Image.new_from_pixbuf(GdkPixbuf.Pixbuf.new_from_file_at_scale(str(ICON), 32, 32, True)))
        put(nav, label("PadRelay    ", "brand"))
        self.edit_tab = put(nav, icon_button("Edit", "input-gaming-symbolic", lambda: self.test(False), "nav"))
        self.test_tab = put(nav, icon_button("Test", "utilities-system-monitor-symbolic", lambda: self.test(True), "nav"))
        self.share = put(nav, icon_button("Layouts & sharing", "view-grid-symbolic", self.layouts, "nav"))
        self.tools = put(nav, icon_button("Tools", "emblem-system-symbolic", lambda: self.tools_menu(self.tools), "nav"))
        self.status = short("Connecting…", 25, "signal")
        header.pack_end(self.status)
        self.slot = combo({str(i): "Pad " + str(i) for i in range(1, 5)}, "1", self.change_player, 5)
        self.slot.set_no_show_all(True)
        header.pack_end(self.slot)
        self.connect("key-press-event", self.shortcut_key)
        body = box(True, 0)
        self.add(body)
        self.bar = put(body, box(gap=16, margin=14))
        put(body, Gtk.Separator())
        area = put(body, box(gap=0, css="canvas"), True)
        self.mouse_key = ""
        self.view = put(area, ControllerView(str(ART), self.diagram_press), True)
        for canvas in (self.view.front_canvas, self.view.back_canvas):
            canvas.add_events(Gdk.EventMask.BUTTON_RELEASE_MASK)
            canvas.connect("button-release-event", self.diagram_release)
            canvas.connect("grab-broken-event", self.diagram_release)
        self.scroll = put(area, style(Gtk.ScrolledWindow(), "panel"))
        self.scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.scroll.set_size_request(328, -1)
        self.side = box(True, 12, 18, "panel")
        self.scroll.add(self.side)
        put(body, Gtk.Separator())
        foot = put(body, box(margin=12))
        self.actions = put(foot, box())
        self.alerts = put(self.actions, icon_button("Vibration & alerts", "preferences-system-symbolic", self.rumble))
        put(self.actions, icon_button("Updates", "view-refresh-symbolic", lambda: settings(self, CONFIG)))
        self.listen = put(self.actions, icon_button("Press to edit", "input-mouse-symbolic", self.arm))
        self.hint = put(foot, short("", 42, "dim-label"), True)
        self.play_btn = put(foot, button("Minimize to play", lambda: self.save() if self.draft.dirty else self.play()))
        self.save_btn = put(foot, button("Save changes", self.play, "suggested-action"))
        self.toolbar()
        self.connect("delete-event", lambda *_: not self.confirm())
        self.connect("destroy", self.shutdown)
        self.connect("window-state-event", self.window_state)
        self.show_all()
        self.done()
        self.desktop = Desktop(self, CONFIG)
        self.preview()

    def info(self, title, text):
        question(self, title, text, "OK", None)

    def guide(self):
        if not question(self, "Welcome to PadRelay",
                        "Connect your Steam Controller by USB-C, puck or Bluetooth. You can also edit and test offline.\n\n"
                        "Click a control to change it. Choose Switch sets to give a button a second layout while held.\n\n"
                        "Test shows what the game would receive. Save & play minimizes PadRelay and starts game input. Restore the window to pause and edit.",
                        "Customize controls", "Open Test", close_accepts=True):
            self.test(True)
        else:
            self.test(False)
        atomic(CONFIG / "welcome-seen", "1\n")

    def path(self):
        return self.library.path(self.game) if self.game else CONFIG / "profile.conf"

    def check_setup(self):
        status = self.status.get_text()
        output = "Available" if output_ready() else "Install the PadRelay package and restart Linux."
        self.info("Check setup", f"Controller · {status}\nXbox output · {output}\n\nIf controls appear twice, close any other controller relay or Steam Input session.")

    def change_player(self, player):
        self.send("player " + player)
        self.return_ready = False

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
        testing = self.testing
        self.draft = draft
        self.select_layer("")
        if testing:
            self.test(True)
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
            if any(part.startswith(("key-", "mouse-", "wheel-")) or part in ("mouse", "open-editor")
                   for section in data.values() for value in section.values()
                   for part in value.split(",")[0].split("+")):
                if not question(self, "This layout can control your desktop",
                                "Keyboard, mouse or app actions can affect other windows while playing. Only use layouts you trust. Review the controls in Test before saving.", "Review in editor"):
                    return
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
            backups.save(self.path(), text, self.validate)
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

    def rumble_cue(self, player, low, high, ms):
        self.send(f"rumble {player} {low} {high} {ms}")

    def rumble(self):
        self.feedback.configure(self.game, self.draft.layers())

    def calibrate(self):
        import calibration
        self.test(False)
        self.send("calibrate on")
        try:
            calibration.show(self, CONFIG)
        finally:
            self.send("calibrate off")
        players.sync_calibration(CONFIG, self.snapshot.parent)
        self.send("reload")

    def restore(self):
        text = backups.restore(self, self.path(), self.validate)
        if text:
            self.test(False)
            self.draft.data = parse(text)
            self.select_layer("")
            self.changed()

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
        self.bar.set_sensitive(not self.setting)
        self.actions.set_sensitive(not self.setting)
        self.listen.set_visible(not self.testing)
        self.share.set_sensitive(not (self.testing or self.setting))
        self.save_btn.set_sensitive(self.draft.dirty and not self.setting)
        self.play_btn.set_sensitive(not self.setting)
        self.play_btn.set_label("Save" if self.draft.dirty else "Minimize to play")
        self.save_btn.set_label("Save & play" if self.draft.dirty else "Save changes")
        self.listen.set_label("Listening…" if self.listening else "Press to edit")
        self.hint.set_text("Testing only. Nothing goes to the game." if self.testing else
                           "Choose a shortcut" if self.setting else "Press a controller button" if self.listening else
                           "Unsaved changes" if self.draft.dirty else "Click a control to edit")
        for tab, active in [(self.edit_tab, not self.testing), (self.test_tab, self.testing)]:
            ctx = tab.get_style_context()
            (ctx.add_class if active else ctx.remove_class)("chosen")

    def draw_state(self):
        self.view.update_state(self.labels, self.marked, self.selected, set(self.state.get("pressed", [])))


    def test(self, enabled):
        self.feedback.reset()
        self.release_all()
        self.testing = False
        self.done()
        self.toolbar()
        if not enabled:
            return
        self.testing = True
        self.example = self.draft.layer
        self.toolbar()
        if self.reload_id:
            GLib.source_remove(self.reload_id)
            self.reload_preview()
        self.panel("Test controls")
        self.tips = put(self.side, label("Choose Hold shortcut above to test a set, then click and hold a control." if self.example else "Click and hold a control on the picture to test it.", "dim-label", True))
        self.values = [None]*3
        self.input_title = put(self.side, label("Simulated input", "dim-label"))
        self.values[1] = put(self.side, label("—", "title", True))
        put(self.side, label("Mapped action", "dim-label"))
        self.values[2] = put(self.side, label("—", "title signal", True))
        self.repeat = put(self.side, label("", "signal"))
        row = put(self.side, box())
        put(row, label("Active set", "dim-label"), True)
        self.values[0] = put(row, short("Base controls", 20, "signal"))
        put(self.side, Gtk.Separator())
        put(self.side, label("Input timing in PadRelay", "title"))
        self.timing = put(self.side, label("", "small dim-label", True))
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
        if s:
            self.feedback.update(s["player"], self.game, s["set"], s["battery"], testing=True)
        self.input_title.set_text("Simulated input" if self.held or not s.get("connected") else "Controller input")
        self.timing.set_text(f"Mapping time  ·  {s['mapping_us']:.1f} µs" if "mapping_us" in s else "Connect a controller to measure mapping time.")
        for bar in self.axes:
            bar.set_visible(bool(s.get("connected")))
        outputs = s.get("outputs", [])
        rapid = s.get("rapid", 0)
        if outputs or not rapid:
            self.values[2].set_text(" + ".join(outputs) or "—")
        self.values[0].set_text((s.get("set") or "Base controls").capitalize())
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
        self.diagram_release()
        self.release_shortcut()
        for key in list(self.held):
            self.simulate(key)

    def preview(self):
        players.sync_calibration(CONFIG, self.snapshot.parent)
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
            self.slot.set_visible(s["players"] > 1 or s["player"] != 1)
            if self.slot.get_active_id() != str(s["player"]):
                self.slot.set_active_id(str(s["player"]))
            status = f"{s['players']} connected" if s["players"] else "Offline"
            if s["battery"] >= 0:
                status += f"  ·  {s['battery']}%"
            if s.get("rssi"):
                status += f"  ·  {s['rssi']} dBm"
            if self.return_player == s["player"] and not self.testing:
                keys = self.draft.return_keys()
                if not buttons & keys:
                    self.return_ready = True
                elif self.return_ready and (buttons-was) & keys and not self.setting and not self.listening:
                    self.return_ready = False
                    if not self.draft.dirty and self.is_active() and not Gtk.grab_get_current():
                        GLib.idle_add(self.play)
                    elif self.draft.dirty:
                        self.hint.set_text("Save or undo changes before returning to the game.")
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
        self.feedback.reset()
        self.return_player = 0
        if self.events:
            GLib.source_remove(self.events)
            self.events = 0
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
        if self.release_timer:
            GLib.source_remove(self.release_timer)
        self.desktop.close()
        self.feedback.close()
        self.temp.cleanup()

    def play(self):
        if self.playing or self.setting:
            return
        if self.draft.dirty and not self.save():
            return
        if not output_ready():
            return self.info("Game output needs permission",
                "Install the PadRelay desktop package, restart Linux and reconnect the controller. "
                "You can still edit and test without access to /dev/uinput.")
        self.test(False)
        self.stop()
        self.playing = True
        self.active = [None]*4
        self.generation = object()
        self.iconify()
        self.connect_restore = self.connect("focus-in-event", lambda *_: self.resume())
        self.check_game()

    def check_game(self):
        if not self.playing:
            return
        token = self.generation
        pid, pins, active = players.foreground_pid(), self.pins[:], self.active[:]
        def detect():
            try:
                result = players.resolve(self.library, CONFIG, pins, pid, active, lambda p: read(BINARY, p))
                GLib.idle_add(self.run_game, token, result, None, pid)
            except (OSError, ValueError, subprocess.SubprocessError) as exc:
                GLib.idle_add(self.run_game, token, None, str(exc))
        threading.Thread(target=detect, daemon=True).start()

    def run_game(self, token, result, error, pid=None):
        if not self.playing or token is not self.generation:
            return
        if error or (self.child and self.child.poll() is not None):
            self.resume()
            self.present()
            self.info("Game output stopped", error or "Reconnect the controller and check Linux input permissions.")
            return
        runtime = self.snapshot.with_name("runtime.conf")
        for i, (key, text) in enumerate(result):
            if text is not None:
                atomic(runtime.with_name(f"player{i+1}.conf"), text)
                self.active[i] = key
        if not self.child:
            atomic(runtime, self.defaults)
            self.child = subprocess.Popen([BINARY, "run", "--profile", runtime],
                                          stdin=subprocess.PIPE, stdout=subprocess.PIPE)
            self.buffer = b""
            self.events = GLib.io_add_watch(self.child.stdout, GLib.PRIORITY_DEFAULT,
                                            GLib.IO_IN | GLib.IO_HUP, self.game_events)
        self.watch = GLib.timeout_add(550 if pid else 2000, self.next_check)

    def game_events(self, pipe, condition):
        chunk = os.read(pipe.fileno(), 65536)
        if not chunk:
            self.events = 0
            return False
        *lines, self.buffer = (self.buffer + chunk).split(b"\n")
        for line in lines:
            if not line.startswith(b"{"):
                continue
            try:
                s = json.loads(line)
                player = s["player"]
                if not 1 <= player <= 4:
                    continue
            except (ValueError, TypeError, KeyError):
                continue
            game = self.active[player-1] or ""
            if s.get("open"):
                self.events = 0
                self.resume()
                if game != self.game:
                    self.choose(game, True)
                self.send(f"player {player}")
                self.return_player = player
                self.return_ready = False
                self.present()
                return False
            self.feedback.update(player, game, s.get("set") or "Base controls", s.get("battery", -1))
        return True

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

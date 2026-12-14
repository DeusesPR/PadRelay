"""Shared names and navigation order follow the Windows controller editor."""
from gi.repository import Gtk, Gdk, GLib
from profile_model import name
from widgets import put, label, box, button, combo, style
import players


def icon_button(text, icon, action, css=""):
    b = button(text, action, css)
    b.set_image(Gtk.Image.new_from_icon_name(icon, Gtk.IconSize.MENU))
    b.set_always_show_image(True)
    return b


class Navigation:
    def tools_menu(self, widget):
        menu = Gtk.Menu()
        self.popup = menu
        for title, action, enabled in [
            ("Getting started", self.guide, True),
            ("Calibration & diagnostics", self.calibrate, True),
            ("Check setup", self.check_setup, True),
            ("Player profiles", lambda: players.choose(self), True),
            ("Undo    Ctrl+Z", lambda: self.undo(-1), self.draft.index > 0),
            ("Redo    Ctrl+Y", lambda: self.undo(1), self.draft.index+1 < len(self.draft.history)),
            ("Restore a backup…", self.restore, True),
        ]:
            item = Gtk.MenuItem(label=title)
            item.set_sensitive(enabled and not self.setting)
            item.connect("activate", lambda _, fn=action: fn())
            menu.append(item)
        menu.show_all()
        menu.popup_at_widget(widget, Gdk.Gravity.SOUTH_WEST, Gdk.Gravity.NORTH_WEST, None)

    def shortcut_key(self, _, event):
        if self.setting or self.testing or isinstance(self.get_focus(), Gtk.Entry):
            return False
        if event.state & Gdk.ModifierType.CONTROL_MASK and event.keyval in (Gdk.KEY_z, Gdk.KEY_y):
            self.undo(-1 if event.keyval == Gdk.KEY_z else 1)
            return True
        return False

    def diagram_press(self, key):
        if not self.testing:
            return self.pick(key)
        self.diagram_release()
        if key not in self.held:
            self.mouse_key = key
            self.simulate(key)

    def diagram_release(self, *_):
        if self.mouse_key and self.mouse_key in self.held:
            self.simulate(self.mouse_key)
        self.mouse_key = ""

    def set_test_layer(self, key):
        self.release_all()
        self.example = key
        self.toolbar()

    def try_shortcut(self):
        entry = self.draft.data["set." + self.example]
        if self.shortcut_held:
            self.release_shortcut()
            return
        keys = [k for k in (entry.get("trigger"), entry.get("second")) if k]
        for key in keys:
            if key not in self.held:
                self.simulate(key)
        self.shortcut_held = keys
        self.tips.set_text("Holding " + " + ".join(name(k) for k in keys) + ". Choose Release shortcut to let go.")
        self.toolbar()
        if entry.get("toggle") == "true":
            self.release_timer = GLib.timeout_add(int(entry.get("hold_ms", "0"))+90, self.release_shortcut)

    def release_shortcut(self):
        if self.release_timer:
            GLib.source_remove(self.release_timer)
            self.release_timer = 0
        for key in self.shortcut_held:
            if key in self.held:
                self.simulate(key)
        self.shortcut_held = []
        if self.testing:
            self.tips.set_text("Click and hold a control on the picture to test it.")
            self.toolbar()

    def toolbar(self):
        for child in self.bar.get_children():
            child.destroy()

        def group(title):
            col = put(self.bar, box(True, 5))
            put(col, label(title, "small dim-label"))
            return put(col, box(gap=0, css="linked"))

        games = group("Game profile")
        put(games, combo({"": "Default profile", **self.library.profiles()}, self.game, self.choose, 17))
        if not self.testing:
            put(games, button("+ Add game", self.add_game, "secondary"))
        put(self.bar, box(), True)
        sets = group("Set to test" if self.testing else "Editing set")
        options = {"": "Base controls", **{s: s.title() for s in self.draft.layers()}}
        if self.testing:
            put(sets, combo(options, self.example, self.set_test_layer, 15))
            if self.example:
                toggle = self.draft.data["set."+self.example].get("toggle") == "true"
                text = "Toggle shortcut" if toggle else "Release shortcut" if self.shortcut_held else "Hold shortcut"
                put(sets, button(text, self.try_shortcut, "secondary"))
        else:
            put(sets, combo(options, self.draft.layer, self.select_layer, 15))
            put(sets, button("+ New set", self.set_editor, "secondary"))
            if self.draft.layer:
                layer = self.draft.layer
                put(sets, button("Shortcut", lambda: self.set_editor(self.draft.data["set."+layer]["trigger"], layer)))
        put(self.bar, box(), True)
        views = group("Controller view")
        for mode in ("both", "front", "back"):
            put(views, button(mode.title(), lambda m=mode: self.set_view(m),
                              "view active" if mode == self.mode else "view"))
        gyro = put(self.bar, icon_button("Gyro", "object-rotate-right-symbolic", lambda: self.pick("gyro"), "flat"))
        gyro.set_valign(Gtk.Align.END)
        self.bar.show_all()

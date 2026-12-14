"""Control-specific editing. Changes remain in the current draft until Save."""
import re
from gi.repository import Gtk
from profile_model import OUTPUTS, name, output
from widgets import box, put, button, label, short, clear, combo, slider, question


class Inspector:
    def pick(self, key):
        if self.testing:
            self.simulate(key)
        elif self.setting:
            if key.endswith("-trigger"):
                key = key[0] + "t"
            if key in self.draft.data["buttons"]:
                self.switch_key.set_active_id(key)
            else:
                self.hint.set_text("Choose a button, paddle or trigger as the shortcut.")
        else:
            self.selected = key
            self.inspect()

    def panel(self, title):
        clear(self.side)
        self.scroll.show()
        row = put(self.side, box())
        put(row, short(title, 19, "title"), True)
        put(row, button("×", self.done, "flat", "Back to map"))
        self.scroll.get_vadjustment().set_value(0)

    def done(self):
        if self.testing:
            self.test(False)
            return
        self.setting = self.listening = False
        self.selected = ""
        self.scroll.hide()
        self.refresh()

    def change(self, key, value, rebuild=True):
        self.draft.assign(key, value)
        if value is None and key in ("lt", "rt"):
            self.draft.assign("left-trigger" if key == "lt" else "right-trigger", None)
        if key in ("lt", "rt") and value and value != "none":
            # The analog signal would otherwise mask digital releases.
            axis = "left-trigger" if key == "lt" else "right-trigger"
            self.draft.assign(axis, dict(self.draft.value(axis), target="off"))
        self.changed()
        if rebuild:
            self.inspect()

    def inspect(self):
        key = self.selected
        if not key:
            return self.done()
        self.panel(name(key))
        value = self.draft.value(key)
        if isinstance(value, dict):
            self.axis_panel(key, value)
        else:
            self.button_panel(key, value)
        put(self.side, Gtk.Separator())
        put(self.side, button("Use base mapping" if self.draft.layer else "Reset mapping",
                              lambda: self.change(key, None), "flat"))
        put(self.side, button("Back to map", self.done))
        self.side.show_all()
        self.refresh()

    def button_panel(self, key, value):
        d = self.draft
        bound = next((s for s in d.layers() if d.data["set." + s]["trigger"] == key), None)
        if bound:
            put(self.side, label("This shortcut switches to " + bound + ".", "accent", True))
            put(self.side, button("Edit switch shortcut", lambda: self.set_editor(key, bound)))
            if not d.layer:
                put(self.side, button("Edit buttons in " + bound, lambda: self.select_layer(bound)))
                return
        else:
            put(self.side, button("Switch sets  ·  Hold or toggle", lambda: self.set_editor(key)))
        target, mode, rate = (value.split(",") + ["held", "10"])[:3]
        if mode != "rapid":
            rate = "10"
        put(self.side, label("Game receives", "dim-label"))
        put(self.side, label(output(target), "title"))

        def bind(dest, behavior=mode, speed=rate, rebuild=True):
            val = dest
            if dest != "none" and behavior != "held":
                val += "," + behavior
                if behavior == "rapid":
                    val += "," + speed
            self.change(key, val, rebuild)

        grid = put(self.side, Gtk.Grid(column_spacing=5, row_spacing=5, column_homogeneous=True))
        for i, dest in enumerate(OUTPUTS):
            title = {"none": "Off", "left": "←", "right": "→", "up": "↑", "down": "↓"}.get(
                dest, dest.upper() if len(dest) < 3 else dest.title())
            tile = button(title, lambda k=dest: bind(k), "tile chosen" if dest == target else "tile",
                          output(dest))
            grid.attach(tile, i % 4, i // 4, 1, 1)
        if target != "none":
            put(self.side, label("Press style", "dim-label"))
            put(self.side, combo({"held": "Normal press", "toggle": "Toggle on / off", "rapid": "Rapid"},
                                 mode, lambda m: bind(target, m)))
            if mode == "rapid":
                slider(self.side, "Presses per second", rate, 1, 25,
                       lambda n: bind(target, mode, n, False), "")
        if key in ("lt", "rt"):
            axis = "left-trigger" if key == "lt" else "right-trigger"
            put(self.side, label("Assigning a button turns off analog travel. Restore it from the trigger settings.", "dim-label", True))
            put(self.side, button("Trigger settings", lambda: self.pick(axis)))

    def axis_panel(self, key, value):
        trigger = key.endswith("trigger")
        pad = key.endswith("pad")
        options = {"left-stick": "Xbox left stick", "right-stick": "Xbox right stick"}
        if trigger:
            options = {"left-trigger": "Xbox LT", "right-trigger": "Xbox RT"}
        elif key != "gyro":
            options["d-pad"] = "D-pad"
            if pad:
                options["click-d-pad"] = "D-pad while clicked"
        options["off"] = "Off"
        def field(k, v, rebuild=False):
            if trigger and k == "target" and v != "off":
                self.draft.assign(key[0] + "t", "none")
            self.change(key, dict(self.draft.value(key), **{k: v}), rebuild)

        put(self.side, label("Analog output" if trigger else "Game receives", "dim-label"))
        put(self.side, combo(options, value["target"], lambda v: field("target", v, True)))
        if trigger:
            source = key[0] + "t"
            dest = self.draft.value(source).split(",")[0]
            put(self.side, button("Full pull  ·  " + output(dest), lambda: self.pick(source)))
        if key.endswith("stick"):
            put(self.side, button("Edit stick click", lambda: self.pick(key[0] + "s")))
        if pad:
            prefix = key[0] + "pad-"
            row = put(self.side, box())
            for k in ["click", "touch"]:
                put(row, button(k.title(), lambda k=k: self.pick(prefix + k)), True)
            if value["target"].endswith("d-pad"):
                row = put(self.side, box())
                for k, glyph in zip(("left", "up", "down", "right"), "←↑↓→"):
                    put(row, button(glyph, lambda k=k: self.pick(prefix + k), "tile"), True)
        if key == "gyro":
            put(self.side, label("Activate while holding", "dim-label"))
            keys = {"always": "Always on", **{k: name(k) for k in self.draft.data["buttons"]}}
            put(self.side, combo(keys, value.get("activation", "always"), lambda v: field("activation", v)))
        if value["target"] != "off":
            deadzone = slider(self.side, "Deadzone", value["deadzone"], 0, 50, lambda v: field("deadzone", v))
            if key.endswith("stick"):
                put(self.side, button("Measure stick drift", lambda: self.measure(key, deadzone)))
            slider(self.side, "Sensitivity", value["sensitivity"], 25, 300, lambda v: field("sensitivity", v))
            put(self.side, combo({"linear": "Linear", "precision": "Precision", "aggressive": "Aggressive"},
                                 value["curve"], lambda v: field("curve", v)))
            if not trigger:
                row = put(self.side, box())
                for axis in ("x", "y"):
                    flag = "invert_" + axis
                    check = put(row, Gtk.CheckButton.new_with_label("Invert " + axis.upper()), True)
                    check.set_active(value[flag] == "true")
                    check.connect("toggled", lambda c, k=flag: field(k, str(c.get_active()).lower()))
        if trigger or value["target"].endswith("d-pad"):
            slider(self.side, "Activation point", value["threshold"], 10, 95, lambda v: field("threshold", v))

    def set_editor(self, key="", old=""):
        d = self.draft
        if not old and len(d.layers()) >= 8:
            self.info("Eight action sets already exist", "Edit or remove a set before adding another.")
            return
        self.setting = True
        self.listening = False
        self.panel("Edit set" if old else "New action set")
        put(self.side, label("Set name", "dim-label"))
        entry = put(self.side, Gtk.Entry(max_length=32))
        entry.set_text(old or "Custom")
        entry.select_region(0, -1)
        put(self.side, label("Click a control on the diagram or press it on your controller.", "dim-label", True))
        self.switch_key = put(self.side, combo({"": "Choose a shortcut", **{k: name(k) for k in d.data["buttons"]}}, key))
        put(self.side, label("How to switch", "dim-label"))
        behavior = put(self.side, combo({"false": "Only while held", "true": "Toggle on / off"},
                                        d.data.get("set." + old, {}).get("toggle", "false")))
        put(self.side, label("Your shortcut replaces its normal press. Other buttons keep their base actions until you change them.", "dim-label", True))
        def finish(remove=False):
            title = entry.get_text().strip().lower()
            source = self.switch_key.get_active_id()
            if remove:
                if not question(self, "Remove this set?", "The base controls stay unchanged.", "Remove"):
                    return
            else:
                if not re.fullmatch(r"[\w -]{1,32}", title) or not source:
                    return self.info("Choose a shortcut and a name", "Use letters, numbers, spaces, underscores or hyphens.")
                for s in d.layers():
                    if s != old and (s == title or d.data["set." + s]["trigger"] == source):
                        return self.info("That name or shortcut is in use", "Choose a different set name or shortcut.")
            if old:
                for k in list(d.data):
                    if k == "set." + old or k.startswith("set." + old + ".axis."):
                        section = d.data.pop(k)
                        if not remove:
                            d.data["set." + title + k[len(old)+4:]] = section
            if not remove:
                d.data.setdefault("set." + title, {}).update(trigger=source, toggle=behavior.get_active_id())
            d.layer = "" if remove else title
            self.changed()
            self.done()
            self.toolbar()
        put(self.side, button("Edit buttons", finish, "suggested-action"))
        put(self.side, button("Cancel", self.done, "flat"))
        if old:
            put(self.side, button("Remove set", lambda: finish(True), "flat"))
        self.side.show_all()
        self.refresh()
        entry.grab_focus()

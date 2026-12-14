"""Control-specific editing. Changes remain in the current draft until Save."""
from __future__ import annotations

import re
from gi.repository import Gdk, Gtk

from profile_model import (
    AXIS_TARGETS,
    AXIS_TARGET_LABELS,
    BUTTON_MODES,
    BUTTON_MODE_HELP,
    CAN_ACTIVATE_SOURCES,
    CAN_ACTIVATE_SET,
    DEFAULT_DELAY_MS,
    DEFAULT_RAPID_RATE,
    DELAY_LABELS,
    DISCRETE_BUTTON_SET,
    KEYBOARD_KEY_NAMES,
    KEYBOARD_OUTPUTS,
    KEYBOARD_VK_TO_ID,
    MAX_DEADZONE,
    MAX_DELAY_MS,
    MAX_HOLD_MS,
    MAX_RAPID_RATE,
    MAX_SENSITIVITY,
    MAX_THRESHOLD,
    MIN_DEADZONE,
    MIN_DELAY_MS,
    MIN_HOLD_MS,
    MIN_RAPID_RATE,
    MIN_SENSITIVITY,
    MIN_THRESHOLD,
    MOUSE_OUTPUTS,
    OUTPUTS,
    RAPID_MODES,
    TIMED_MODES,
    action_family,
    canonical_source,
    clamp,
    describe_binding,
    effective_soft_threshold,
    format_binding,
    name,
    output,
    parse_binding,
    parse_int,
    sends_matching_trigger,
)
from widgets import box, button, clear, combo, label, put, question, short, slider, style


# ---------------------------------------------------------------------------
# GDK Keyval -> Windows VK mapping for live "Press a key..." capture
# ---------------------------------------------------------------------------

def _build_gdk_vk_map() -> dict[int, int]:
    mapping: dict[int, int] = {}

    def _reg(vk: int, *names: str) -> None:
        for key_name in names:
            kv = getattr(Gdk, f"KEY_{key_name}", None)
            if isinstance(kv, int):
                mapping[kv] = vk

    _reg(0x20, "space")
    _reg(0x0D, "Return", "KP_Enter", "ISO_Enter")
    _reg(0x09, "Tab", "ISO_Left_Tab")
    _reg(0x08, "BackSpace")
    _reg(0xA0, "Shift_L")
    _reg(0xA1, "Shift_R")
    _reg(0xA2, "Control_L")
    _reg(0xA3, "Control_R")
    _reg(0xA4, "Alt_L", "Meta_L")
    _reg(0xA5, "Alt_R", "Meta_R", "ISO_Level3_Shift")
    _reg(0x26, "Up")
    _reg(0x28, "Down")
    _reg(0x25, "Left")
    _reg(0x27, "Right")
    _reg(0x2D, "Insert")
    _reg(0x2E, "Delete")
    _reg(0x24, "Home")
    _reg(0x23, "End")
    _reg(0x21, "Page_Up")
    _reg(0x22, "Page_Down")

    for ch in range(ord("A"), ord("Z") + 1):
        upper = chr(ch)
        _reg(ch, upper, upper.lower())
    for ch in range(ord("0"), ord("9") + 1):
        _reg(ch, chr(ch))
    for fn in range(1, 25):
        _reg(0x6F + fn, f"F{fn}")

    kp_nav = (
        (96, ("KP_0", "KP_Insert")),
        (97, ("KP_1", "KP_End")),
        (98, ("KP_2", "KP_Down")),
        (99, ("KP_3", "KP_Page_Down")),
        (100, ("KP_4", "KP_Left")),
        (101, ("KP_5", "KP_Begin")),
        (102, ("KP_6", "KP_Right")),
        (103, ("KP_7", "KP_Home")),
        (104, ("KP_8", "KP_Up")),
        (105, ("KP_9", "KP_Page_Up")),
        (106, ("KP_Multiply",)),
        (107, ("KP_Add",)),
        (108, ("KP_Separator",)),
        (109, ("KP_Subtract",)),
        (110, ("KP_Decimal", "KP_Delete")),
        (111, ("KP_Divide",)),
    )
    for vk, names in kp_nav:
        _reg(vk, *names)

    _reg(20, "Caps_Lock")
    _reg(19, "Pause")
    _reg(144, "Num_Lock")
    _reg(145, "Scroll_Lock")
    _reg(93, "Menu")
    _reg(186, "semicolon", "colon")
    _reg(187, "equal", "plus")
    _reg(188, "comma", "less")
    _reg(189, "minus", "underscore")
    _reg(190, "period", "greater")
    _reg(191, "slash", "question")
    _reg(192, "grave", "asciitilde")
    _reg(219, "bracketleft", "braceleft")
    _reg(220, "backslash", "bar")
    _reg(221, "bracketright", "braceright")
    _reg(222, "apostrophe", "quotedbl")
    return mapping


_GDK_TO_VK: dict[int, int] = _build_gdk_vk_map()
_GDK_ESCAPES: frozenset[int] = frozenset(
    kv for kv in (getattr(Gdk, "KEY_Escape", 0xFF1B),) if isinstance(kv, int)
)

XBOX_TILES: tuple[tuple[str, str], ...] = (
    ("a", "A"), ("b", "B"), ("x", "X"), ("y", "Y"),
    ("lb", "LB"), ("rb", "RB"), ("lt", "LT"), ("rt", "RT"),
    ("left", "←"), ("up", "↑"), ("down", "↓"), ("right", "→"),
    ("ls", "LS"), ("rs", "RS"), ("back", "Back"), ("start", "Start"),
    ("guide", "Guide"), ("none", "Off"),
)

ACTION_FAMILIES: tuple[tuple[str, str], ...] = (
    ("xbox", "Xbox"),
    ("key", "Keyboard"),
    ("mouse", "Mouse"),
    ("app", "PadRelay"),
)


def _fresh_set_name(existing_layers: list[str]) -> str:
    lower_used = {s.lower() for s in existing_layers}
    if "custom" not in lower_used:
        return "Custom"
    n = 2
    while f"custom {n}" in lower_used or f"custom-{n}" in lower_used:
        n += 1
    return f"Custom {n}"


def _normalize_shortcut_pick(key: str) -> str:
    if key.endswith("-trigger"):
        return key[0] + "t"
    if key.endswith("-stick"):
        return key[0] + "s"
    if key.endswith("-pad"):
        return key[0] + "pad-click"
    return canonical_source(key)


def _part_pages(key: str) -> tuple[tuple[tuple[str, str], ...], str, str]:
    """Return ((page_id, tab_title), ..., dir_prefix, parent_axis) for multi-page controls."""
    if key in ("left-trigger", "lt-soft", "lt"):
        return (
            (("left-trigger", "Analog"), ("lt-soft", "Soft pull"), ("lt", "Full pull")),
            "",
            "left-trigger",
        )
    if key in ("right-trigger", "rt-soft", "rt"):
        return (
            (("right-trigger", "Analog"), ("rt-soft", "Soft pull"), ("rt", "Full pull")),
            "",
            "right-trigger",
        )
    if key == "left-pad" or key.startswith("lpad-"):
        return (
            (("left-pad", "Move"), ("lpad-click", "Click"), ("lpad-touch", "Touch")),
            "lpad-",
            "left-pad",
        )
    if key == "right-pad" or key.startswith("rpad-"):
        return (
            (("right-pad", "Move"), ("rpad-click", "Click"), ("rpad-touch", "Touch")),
            "rpad-",
            "right-pad",
        )
    if key in ("left-stick", "ls", "ls-touch", "ls-up", "ls-down", "ls-left", "ls-right"):
        return (
            (("left-stick", "Move"), ("ls", "Click"), ("ls-touch", "Touch")),
            "ls-",
            "left-stick",
        )
    if key in ("right-stick", "rs", "rs-touch", "rs-up", "rs-down", "rs-left", "rs-right"):
        return (
            (("right-stick", "Move"), ("rs", "Click"), ("rs-touch", "Touch")),
            "rs-",
            "right-stick",
        )
    if key in ("l5", "lg-touch"):
        return ((("l5", "Paddle"), ("lg-touch", "Grip touch")), "", "")
    if key in ("r5", "rg-touch"):
        return ((("r5", "Paddle"), ("rg-touch", "Grip touch")), "", "")
    return ((), "", "")


def _ms_control(parent: Gtk.Box, title: str, value: int, low: int, high: int, step: int, on_change) -> Gtk.SpinButton:
    """Synchronized horizontal Scale + SpinButton for millisecond timings within 328px sidebar."""
    put(parent, label(f"{title} (ms)", "dim-label"))
    row = put(parent, box(gap=8))
    adj = Gtk.Adjustment(value=float(value), lower=float(low), upper=float(high),
                         step_increment=float(step), page_increment=float(step * 4), page_size=0.0)
    scale = Gtk.Scale(orientation=Gtk.Orientation.HORIZONTAL, adjustment=adj)
    scale.set_draw_value(False)
    put(row, scale, True)

    spin = Gtk.SpinButton(adjustment=adj, climb_rate=1.0, digits=0)
    spin.set_numeric(True)
    spin.set_width_chars(4)
    put(row, spin)

    guard = [False]

    def _changed(_widget) -> None:
        if guard[0]:
            return
        guard[0] = True
        try:
            on_change(clamp(int(round(adj.get_value())), low, high))
        finally:
            guard[0] = False

    adj.connect("value-changed", _changed)
    return spin


class Inspector:
    def _stop_key_capture(self) -> None:
        self._capturing_key = False
        btn = getattr(self, "_capture_btn", None)
        if btn is not None and btn.get_visible():
            btn.set_label("Press a key…")
            btn.get_style_context().remove_class("chosen")

    def pick(self, key: str):
        if self.testing:
            self.simulate(key)
        elif self.setting:
            norm = _normalize_shortcut_pick(key)
            if norm in CAN_ACTIVATE_SET:
                slot = getattr(self, "_shortcut_slot", 0)
                target = getattr(self, "second_key", None) if slot == 1 else getattr(self, "switch_key", None)
                if target is not None:
                    target.set_active_id(norm)
            else:
                self.hint.set_text("Choose a button, paddle, trigger or touch sensor as the shortcut.")
        else:
            self._stop_key_capture()
            if getattr(self, "selected", "") != key:
                self._browse_group = ""
            self.selected = key
            self.inspect()

    def panel(self, title: str):
        self._stop_key_capture()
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
        self._stop_key_capture()
        self._browse_group = ""
        self._shortcut_slot = 0
        self.setting = self.listening = False
        self.selected = ""
        self.scroll.hide()
        self.refresh()

    def _trigger_siblings(self, key: str) -> tuple[str, str, str] | None:
        if key in ("lt", "lt-soft"):
            return ("left-trigger", "lt-soft", "lt")
        if key in ("rt", "rt-soft"):
            return ("right-trigger", "rt-soft", "rt")
        return None

    def change(self, key: str, value, rebuild: bool = True):
        trig = self._trigger_siblings(key)
        was_unassigned = False
        if trig is not None:
            _, soft_k, full_k = trig
            was_unassigned = (
                parse_binding(self.draft.value(soft_k)).output == "none"
                and parse_binding(self.draft.value(full_k)).output == "none"
            )

        self.draft.assign(key, value)

        if trig is not None:
            axis_k, soft_k, full_k = trig
            if value is None:
                now_unassigned = (
                    parse_binding(self.draft.value(soft_k)).output == "none"
                    and parse_binding(self.draft.value(full_k)).output == "none"
                )
                if now_unassigned and self.draft.value(axis_k).get("target") == "off":
                    orig_axis = self.draft.original(axis_k)
                    cur_axis = dict(self.draft.value(axis_k), target=orig_axis.get("target", axis_k))
                    if cur_axis == orig_axis:
                        self.draft.assign(axis_k, None)
                    else:
                        self.draft.assign(axis_k, cur_axis)
            elif isinstance(value, str) and parse_binding(value).output != "none":
                axis_cfg = self.draft.value(axis_k)
                axis_target = axis_cfg.get("target", "off")
                # Keep analog travel when repeating/sending the matching trigger itself;
                # otherwise disable default analog travel when assigning a first non-trigger button action.
                if was_unassigned and axis_target != "off" and not sends_matching_trigger(value, axis_target):
                    self.draft.assign(axis_k, dict(axis_cfg, target="off"))

        self.changed()
        if rebuild:
            self.inspect()

    def _render_subtabs(self, key: str) -> None:
        pages, dir_prefix, parent_axis = _part_pages(key)
        if not pages:
            return
        row = put(self.side, box(gap=4))
        for page_id, tab_title in pages:
            css = "tile chosen" if page_id == key else "tile"
            put(row, button(tab_title, lambda pid=page_id: self.pick(pid), css), True)
        if dir_prefix and parent_axis:
            axis_target = self.draft.value(parent_axis).get("target", "off")
            is_dir_key = key.startswith(dir_prefix) and key[len(dir_prefix):] in ("up", "down", "left", "right")
            if axis_target in ("d-pad", "click-d-pad") or is_dir_key:
                drow = put(self.side, box(gap=4))
                for dkey, glyph in zip(("left", "up", "down", "right"), "←↑↓→"):
                    full_id = dir_prefix + dkey
                    css = "tile chosen" if full_id == key else "tile"
                    put(drow, button(glyph, lambda pid=full_id: self.pick(pid), css, name(full_id)), True)

    def inspect(self):
        key = self.selected
        if not key:
            return self.done()
        self.panel(name(key))
        self._render_subtabs(key)
        value = self.draft.value(key)
        if isinstance(value, dict):
            self.axis_panel(key, value)
        else:
            self.button_panel(key, value)
        put(self.side, Gtk.Separator())
        put(self.side, button("Use base mapping" if self.draft.layer else "Reset mapping",
                              lambda: self._reset_current(key), "flat"))
        put(self.side, button("Back to map", self.done))
        self.side.show_all()
        self.refresh()

    def _reset_current(self, key: str) -> None:
        self._browse_group = ""
        self.change(key, None)

    def button_panel(self, key: str, value: str):
        d = self.draft
        consumed = d.consumed_switches()

        # Find action sets using this source as primary trigger or second chord button
        matching_sets: list[tuple[str, dict[str, object]]] = []
        for s in d.layers():
            info = d.set_info(s)
            if key in (info["trigger"], info["second"]):
                matching_sets.append((s, info))

        reserved_set = next(
            (s for s, info in matching_sets
             if info["trigger"] == key and not info["second"] and int(info["hold_ms"]) == 0 and key in consumed),
            None,
        )

        if reserved_set:
            info = d.set_info(reserved_set)
            verb = "Press" if info["toggle"] else "Hold"
            desc = (
                f"{verb} {name(key)} to toggle {reserved_set} on or off."
                if info["toggle"]
                else f"This shortcut switches to {reserved_set} while held."
            )
            put(self.side, label(desc, "accent", True))
            put(self.side, button("Edit switch shortcut", lambda: self.set_editor(key, reserved_set)))
            if not d.layer:
                put(self.side, button("Edit buttons in " + reserved_set, lambda: self.select_layer(reserved_set)))
                put(self.side, label(
                    "To also assign a tap action, choose Edit switch shortcut and add a hold delay.",
                    "small dim-label", True,
                ))
                return
        elif matching_sets:
            s_name, info = matching_sets[0]
            trig = str(info["trigger"])
            sec = str(info["second"])
            hold_ms = int(info["hold_ms"])
            if sec:
                partner = sec if trig == key else trig
                note = f"Chord with {name(partner)} switches to {s_name}."
            else:
                note = f"Short tap uses this action · Hold {hold_ms} ms for {s_name}."
            put(self.side, label(note, "accent", True))
            put(self.side, button("Edit switch shortcut", lambda s=s_name, t=trig: self.set_editor(t, s)))
            if not d.layer:
                put(self.side, button("Edit buttons in " + s_name, lambda s=s_name: self.select_layer(s)))
        elif key in CAN_ACTIVATE_SET:
            put(self.side, button("Switch sets  ·  Hold or toggle", lambda: self.set_editor(key)))

        spec = parse_binding(value)
        trig = self._trigger_siblings(key)
        active_group = getattr(self, "_browse_group", "") or action_family(spec.output)

        put(self.side, label("Game receives", "dim-label"))
        put(self.side, label(describe_binding(value), "title", True))

        def bind(
            dest: str,
            behavior: str = spec.mode,
            speed: int | str = spec.rate,
            *,
            also: str = spec.also,
            delay: int | str = spec.delay,
            rebuild: bool = True,
        ) -> None:
            new_val = format_binding(dest, behavior, speed, also=also, delay=delay)
            if rebuild:
                self._browse_group = action_family(dest) if dest != "none" else active_group
            self.change(key, new_val, rebuild)

        def switch_family(fam: str) -> None:
            self._stop_key_capture()
            self._browse_group = fam
            self.inspect()

        # Action family selector (2x2 compact grid — browsing never mutates draft)
        fam_grid = put(self.side, Gtk.Grid(column_spacing=5, row_spacing=5, column_homogeneous=True))
        for idx, (fam_id, fam_title) in enumerate(ACTION_FAMILIES):
            css = "tile chosen" if fam_id == active_group else "tile"
            fam_grid.attach(button(fam_title, lambda f=fam_id: switch_family(f), css), idx % 2, idx // 2, 1, 1)

        if active_group == "xbox":
            grid = put(self.side, Gtk.Grid(column_spacing=5, row_spacing=5, column_homogeneous=True))
            for i, (dest, caption) in enumerate(XBOX_TILES):
                css = "tile chosen" if dest == spec.output else "tile"
                tile = button(caption, lambda k=dest: bind(k), css, output(dest))
                grid.attach(tile, i % 4, i // 4, 1, 1)

        elif active_group == "key":
            cap_btn = style(Gtk.Button.new_with_label("Press a key…"), "tile")
            cap_btn.set_can_focus(True)
            self._capture_btn = cap_btn
            self._capturing_key = False

            def _toggle_capture(*_) -> None:
                if getattr(self, "_capturing_key", False):
                    self._stop_key_capture()
                    return
                self._capturing_key = True
                cap_btn.set_label("Press key · Esc cancels")
                cap_btn.get_style_context().add_class("chosen")
                cap_btn.grab_focus()

            def _on_key_press(_widget, event) -> bool:
                if not getattr(self, "_capturing_key", False):
                    return False
                kv = int(event.keyval)
                if kv in _GDK_ESCAPES:
                    self._stop_key_capture()
                    return True
                vk = _GDK_TO_VK.get(kv)
                if vk is None:
                    lower_kv = Gdk.keyval_to_lower(kv)
                    vk = _GDK_TO_VK.get(int(lower_kv))
                action_id = KEYBOARD_VK_TO_ID.get(vk, "") if vk is not None else ""
                if action_id:
                    self._capturing_key = False
                    bind(action_id)
                else:
                    cap_btn.set_label("Try another key")
                return True

            def _on_focus_out(*_) -> bool:
                if getattr(self, "_capturing_key", False):
                    self._stop_key_capture()
                return False

            cap_btn.connect("clicked", _toggle_capture)
            cap_btn.connect("key-press-event", _on_key_press)
            cap_btn.connect("focus-out-event", _on_focus_out)
            put(self.side, cap_btn)

            put(self.side, label("Or choose a key", "dim-label"))
            key_items = {"": "Choose a key…", **KEYBOARD_KEY_NAMES}
            current_key = spec.output if spec.output in KEYBOARD_KEY_NAMES else ""

            def _pick_key(chosen: str) -> None:
                if chosen:
                    bind(chosen)
                elif current_key:
                    key_combo.set_active_id(current_key)

            key_combo = put(self.side, combo(key_items, current_key, _pick_key, 18))
            if spec.output != "none":
                put(self.side, button("Clear action", lambda: bind("none"), "flat"))

        elif active_group == "mouse":
            mgrid = put(self.side, Gtk.Grid(column_spacing=5, row_spacing=5, column_homogeneous=True))
            mouse_tiles = [*((mid, short_lbl) for mid, _, short_lbl in MOUSE_OUTPUTS), ("none", "Off")]
            for i, (dest, caption) in enumerate(mouse_tiles):
                css = "tile chosen" if dest == spec.output else "tile"
                tile = button(caption, lambda k=dest: bind(k), css, output(dest))
                mgrid.attach(tile, i % 2, i // 2, 1, 1)

        elif active_group == "app":
            is_ed = spec.output == "open-editor"
            put(self.side, button(
                "Open PadRelay editor",
                lambda: bind("open-editor", "held", DEFAULT_RAPID_RATE, also="", delay=DEFAULT_DELAY_MS),
                "tile chosen" if is_ed else "tile",
                "Open or restore PadRelay while playing",
            ))
            if spec.output != "none":
                put(self.side, button("Clear action", lambda: bind("none"), "flat"))
            if not is_ed and spec.output == "none":
                put(self.side, label(
                    "Choose Open PadRelay editor above to open it while playing.",
                    "small dim-label", True,
                ))

        # Dual action ("Also press") and all 10 Windows button modes
        if spec.output == "open-editor":
            help_txt = (
                "Press to open the editor. Press again to return to your game."
                if key in DISCRETE_BUTTON_SET
                else "Opens or restores the PadRelay editor."
            )
            put(self.side, label(help_txt, "small dim-label", True))
        elif spec.output != "none":
            also_options: dict[str, str] = {"": "None"}
            for xout in OUTPUTS:
                if xout not in ("none", spec.output):
                    also_options[xout] = output(xout)
            for mid, mlabel, _ in MOUSE_OUTPUTS:
                if mid != spec.output:
                    also_options[mid] = mlabel
            for kid, _, klabel in KEYBOARD_OUTPUTS:
                if kid != spec.output:
                    also_options[kid] = "Keyboard " + klabel

            put(self.side, label("Also press", "dim-label"))
            put(self.side, combo(also_options, spec.also, lambda a: bind(spec.output, also=a), 18))

            put(self.side, label("Press style", "dim-label"))
            put(self.side, combo(BUTTON_MODES, spec.mode, lambda m: bind(spec.output, m), 18))

            if spec.mode in RAPID_MODES:
                slider(self.side, "Presses per second", spec.rate, MIN_RAPID_RATE, MAX_RAPID_RATE,
                       lambda n: bind(spec.output, spec.mode, n, rebuild=False), "")
            elif spec.mode in TIMED_MODES:
                _ms_control(
                    self.side,
                    DELAY_LABELS[spec.mode],
                    spec.delay,
                    MIN_DELAY_MS,
                    MAX_DELAY_MS,
                    25,
                    lambda ms: bind(spec.output, spec.mode, delay=ms, rebuild=False),
                )

            put(self.side, label(BUTTON_MODE_HELP.get(spec.mode, ""), "small dim-label", True))
        elif trig is not None:
            axis_k, _, _ = trig
            trig_target = d.value(axis_k).get("target", axis_k)
            auto_out = "rt" if trig_target == "right-trigger" or (trig_target == "off" and key.startswith("rt")) else "lt"
            put(self.side, label("Press style", "dim-label"))
            put(self.side, combo(
                BUTTON_MODES,
                "held",
                lambda m: bind(auto_out, m) if m != "held" else None,
                18,
            ))

        # Dual-stage trigger analog travel mix & threshold quick access
        if trig is not None:
            axis_k, _, _ = trig
            axis_cfg = d.value(axis_k)
            cur_target = axis_cfg.get("target", "off")
            default_trig_target = d.original(axis_k).get("target", axis_k)
            if default_trig_target == "off":
                default_trig_target = axis_k

            def _toggle_analog() -> None:
                next_target = "off" if cur_target != "off" else default_trig_target
                self.change(axis_k, dict(d.value(axis_k), target=next_target), False)
                self.inspect()

            mix_title = (
                f"Analog {AXIS_TARGET_LABELS.get(cur_target, cur_target)} on  ·  Turn off"
                if cur_target != "off"
                else "Analog off  ·  Turn on"
            )
            put(self.side, button(mix_title, _toggle_analog))
            soft_pct = effective_soft_threshold(axis_cfg)
            full_pct = clamp(parse_int(axis_cfg.get("threshold", 65), 65), MIN_THRESHOLD, MAX_THRESHOLD)
            put(self.side, label(
                f"Stages: Soft pull {soft_pct}% · Full pull {full_pct}%.",
                "small dim-label", True,
            ))
            put(self.side, button("Trigger settings", lambda: self.pick(axis_k)))

    def axis_panel(self, key: str, value: dict[str, str]):
        trigger = key.endswith("trigger")
        pad = key.endswith("pad")
        stick = key.endswith("stick")
        options = dict(AXIS_TARGETS.get(key, {"off": "Off"}))

        def field(k: str, v: str, rebuild: bool = False) -> None:
            self.change(key, dict(self.draft.value(key), **{k: v}), rebuild)

        put(self.side, label("Analog output" if trigger else "Game receives", "dim-label"))
        cur_target = value.get("target", "off")
        if cur_target not in options:
            cur_target = "off"
        put(self.side, combo(options, cur_target, lambda v: field("target", v, True), 18))

        if trigger:
            side = key[0]
            soft_src = side + "t-soft"
            full_src = side + "t"
            put(self.side, button(
                "Soft pull  ·  " + describe_binding(self.draft.value(soft_src), compact=True),
                lambda: self.pick(soft_src),
            ))
            put(self.side, button(
                "Full pull  ·  " + describe_binding(self.draft.value(full_src), compact=True),
                lambda: self.pick(full_src),
            ))

        if stick:
            put(self.side, button("Edit stick click", lambda: self.pick(key[0] + "s")))

        if key == "gyro":
            put(self.side, label("Activate while holding", "dim-label"))
            act_items = {"always": "Always on", **{k: name(k) for k in self.draft.all_button_sources()}}
            cur_act = value.get("activation", "") or "always"
            if cur_act not in act_items:
                cur_act = "always"
            put(self.side, combo(act_items, cur_act, lambda v: field("activation", v), 18))

        if cur_target != "off":
            dz_val = clamp(parse_int(value.get("deadzone", 10), 10), MIN_DEADZONE, MAX_DEADZONE)
            deadzone = slider(self.side, "Deadzone", dz_val, MIN_DEADZONE, MAX_DEADZONE,
                              lambda v: field("deadzone", v))
            if stick:
                put(self.side, button("Measure stick drift", lambda: self.measure(key, deadzone)))
            sens_val = clamp(parse_int(value.get("sensitivity", 100), 100), MIN_SENSITIVITY, MAX_SENSITIVITY)
            slider(self.side, "Sensitivity", sens_val, MIN_SENSITIVITY, MAX_SENSITIVITY,
                   lambda v: field("sensitivity", v))
            cur_curve = value.get("curve", "linear")
            if cur_curve not in ("linear", "precision", "aggressive"):
                cur_curve = "linear"
            put(self.side, combo(
                {"linear": "Linear", "precision": "Precision", "aggressive": "Aggressive"},
                cur_curve,
                lambda v: field("curve", v),
                18,
            ))
            if not trigger:
                row = put(self.side, box())
                for axis in ("x", "y"):
                    flag = "invert_" + axis
                    check = put(row, Gtk.CheckButton.new_with_label("Invert " + axis.upper()), True)
                    check.set_active(str(value.get(flag, "false")).lower() == "true")
                    check.connect("toggled", lambda c, k=flag: field(k, str(c.get_active()).lower()))

        if trigger:
            full_val = clamp(parse_int(value.get("threshold", 65), 65), 2, MAX_THRESHOLD)
            soft_val = clamp(effective_soft_threshold(dict(value, threshold=str(full_val))), 1, full_val - 1)
            syncing = [False]

            def _on_soft(raw_s: str) -> None:
                if syncing[0]:
                    return
                syncing[0] = True
                try:
                    s_num = clamp(parse_int(raw_s, soft_val), 1, 99)
                    cur = dict(self.draft.value(key))
                    f_num = clamp(parse_int(cur.get("threshold", full_val), full_val), 2, MAX_THRESHOLD)
                    if s_num >= f_num:
                        f_num = min(MAX_THRESHOLD, s_num + 1)
                        s_num = min(s_num, f_num - 1)
                        full_scale.set_value(f_num)
                    cur["soft_threshold"] = str(s_num)
                    cur["threshold"] = str(f_num)
                    self.change(key, cur, False)
                finally:
                    syncing[0] = False

            def _on_full(raw_f: str) -> None:
                if syncing[0]:
                    return
                syncing[0] = True
                try:
                    f_num = clamp(parse_int(raw_f, full_val), 2, MAX_THRESHOLD)
                    cur = dict(self.draft.value(key))
                    s_num = clamp(effective_soft_threshold(cur), 1, 99)
                    if f_num <= s_num:
                        s_num = max(1, f_num - 1)
                        soft_scale.set_value(s_num)
                        cur["soft_threshold"] = str(s_num)
                    cur["threshold"] = str(f_num)
                    self.change(key, cur, False)
                finally:
                    syncing[0] = False

            soft_scale = slider(self.side, "Soft pull", soft_val, 1, 99, _on_soft)
            full_scale = slider(self.side, "Full pull", full_val, 2, MAX_THRESHOLD, _on_full)
        elif cur_target.endswith("d-pad"):
            th_val = clamp(parse_int(value.get("threshold", 60), 60), 10, 95)
            slider(self.side, "Activation point", th_val, 10, 95, lambda v: field("threshold", v))

    def set_editor(self, key: str = "", old: str = ""):
        d = self.draft
        if not old and len(d.layers()) >= 8:
            self.info("Eight action sets already exist", "Edit or remove a set before adding another.")
            return
        self.setting = True
        self.listening = False
        self._shortcut_slot = 0
        self.panel("Edit set" if old else "New action set")

        info = d.set_info(old) if old else {"trigger": "", "second": "", "toggle": False, "hold_ms": 0}
        initial_first = _normalize_shortcut_pick(key) if key else str(info["trigger"])
        if initial_first not in CAN_ACTIVATE_SET:
            initial_first = str(info["trigger"]) if str(info["trigger"]) in CAN_ACTIVATE_SET else ""
        initial_second = str(info["second"]) if str(info["second"]) in CAN_ACTIVATE_SET else ""
        initial_toggle = "true" if info["toggle"] else "false"
        initial_hold_ms = int(info["hold_ms"])

        put(self.side, label("Set name", "dim-label"))
        entry = put(self.side, Gtk.Entry(max_length=32))
        entry.set_text(old or _fresh_set_name(d.layers()))
        entry.select_region(0, -1)

        put(self.side, label("Click a control on the diagram or press it on your controller.", "dim-label", True))
        act_choices = {k: name(k) for k in CAN_ACTIVATE_SOURCES}

        slot_btns: list[Gtk.Button] = []

        def _select_slot(slot_idx: int) -> None:
            self._shortcut_slot = slot_idx
            for idx, b in enumerate(slot_btns):
                ctx = b.get_style_context()
                (ctx.add_class if idx == slot_idx else ctx.remove_class)("chosen")

        slot_row = put(self.side, box(gap=5))
        first_pick_btn = put(slot_row, button("First button", lambda: _select_slot(0), "tile chosen"), True)
        second_pick_btn = put(slot_row, button("Second (chord)", lambda: _select_slot(1), "tile"), True)
        slot_btns.extend((first_pick_btn, second_pick_btn))

        self.switch_key = put(self.side, combo({"": "Choose a shortcut", **act_choices}, initial_first, width=18))
        put(self.side, label("Second button (optional)", "dim-label"))
        self.second_key = put(self.side, combo({"": "None (single button)", **act_choices}, initial_second, width=18))

        put(self.side, label("How to switch", "dim-label"))
        behavior = put(self.side, combo(
            {"false": "Only while held", "true": "Toggle on / off"},
            initial_toggle,
            width=18,
        ))

        hold_state = [initial_hold_ms]
        summary_lbl = label("", "small dim-label", True)

        def _update_summary(*_) -> None:
            first_id = self.switch_key.get_active_id() or ""
            second_id = self.second_key.get_active_id() or ""
            is_latch = behavior.get_active_id() == "true"
            ms = hold_state[0]
            if not first_id:
                summary_lbl.set_text("Choose a shortcut button above or click a control on the diagram.")
                return
            combo_name = name(first_id) + (f" + {name(second_id)}" if second_id and second_id != first_id else "")
            if is_latch:
                lead = f"Hold {combo_name} for {ms} ms" if ms > 0 else f"Press {combo_name}"
                tail = "to toggle this set on or off."
            else:
                lead = f"Hold {combo_name} for {ms} ms" if ms > 0 else f"Hold {combo_name}"
                tail = "while active · Release to return."
            tap_note = (
                " Single presses keep their normal actions."
                if (second_id and second_id != first_id)
                else " A shorter tap keeps its normal action."
                if ms > 0
                else " Replaces its normal press."
            )
            summary_lbl.set_text(f"{lead} {tail}{tap_note}")

        def _on_hold_ms(ms: int) -> None:
            hold_state[0] = ms
            _update_summary()

        _ms_control(self.side, "Hold delay", initial_hold_ms, MIN_HOLD_MS, MAX_HOLD_MS, 50, _on_hold_ms)
        put(self.side, summary_lbl)

        self.switch_key.connect("changed", _update_summary)
        self.second_key.connect("changed", _update_summary)
        behavior.connect("changed", _update_summary)
        _update_summary()

        def finish(remove: bool = False) -> None:
            title = entry.get_text().strip().lower()
            source = self.switch_key.get_active_id() or ""
            second = self.second_key.get_active_id() or ""
            delay_ms = clamp(hold_state[0], MIN_HOLD_MS, MAX_HOLD_MS)

            if remove:
                if not question(self, "Remove this set?", "The base controls stay unchanged.", "Remove"):
                    return
            else:
                if not re.fullmatch(r"[\w -]{1,32}", title) or title == "base" or not source:
                    return self.info(
                        "Choose a shortcut and a name",
                        "Use letters, numbers, spaces, underscores or hyphens (other than Base).",
                    )
                if second and second == source:
                    return self.info(
                        "Choose two different buttons",
                        "Pick a different second button for the chord, or choose None.",
                    )
                proposed_chord = frozenset({source, second} if second else {source})
                for s in d.layers():
                    if s == old:
                        continue
                    s_info = d.set_info(s)
                    s_trig = str(s_info["trigger"])
                    s_sec = str(s_info["second"])
                    existing_chord = frozenset({s_trig, s_sec} if s_sec else {s_trig})
                    if s.lower() == title or existing_chord == proposed_chord:
                        return self.info(
                            "That name or shortcut is in use",
                            "Choose a different set name or button combination.",
                        )

            if old:
                for k in list(d.data):
                    if k == "set." + old or k.startswith("set." + old + ".axis."):
                        section = d.data.pop(k)
                        if not remove:
                            d.data["set." + title + k[len(old) + 4:]] = section
            if not remove:
                sec_dict = d.data.setdefault("set." + title, {})
                sec_dict["trigger"] = source
                if second:
                    sec_dict["second"] = second
                else:
                    sec_dict.pop("second", None)
                sec_dict["toggle"] = behavior.get_active_id() or "false"
                if delay_ms > 0:
                    sec_dict["hold_ms"] = str(delay_ms)
                else:
                    sec_dict.pop("hold_ms", None)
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

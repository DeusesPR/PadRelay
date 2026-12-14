"""Drafts use the exact profile format read by the native Linux mapper."""
from __future__ import annotations

import configparser
from dataclasses import dataclass
import io
import os
from pathlib import Path
import subprocess
import tempfile

# ---------------------------------------------------------------------------
# Controller sources (all 48 Windows + Linux Steam Controller sources)
# ---------------------------------------------------------------------------

DISCRETE_BUTTONS: tuple[str, ...] = (
    "a", "b", "x", "y",
    "lb", "rb", "ls", "rs",
    "back", "start", "guide",
    "up", "down", "left", "right",
    "r4", "l4", "r5", "l5",
    "quick", "rpad-click", "lpad-click",
)
DISCRETE_BUTTON_SET: frozenset[str] = frozenset(DISCRETE_BUTTONS)

SYNTHETIC_BUTTONS: tuple[str, ...] = (
    "lt", "rt", "lt-soft", "rt-soft",
    "lpad-touch", "rpad-touch",
    "ls-touch", "rs-touch",
    "lg-touch", "rg-touch",
    "lpad-up", "lpad-down", "lpad-left", "lpad-right",
    "rpad-up", "rpad-down", "rpad-left", "rpad-right",
    "ls-up", "ls-down", "ls-left", "ls-right",
    "rs-up", "rs-down", "rs-left", "rs-right",
)

ALL_BUTTON_SOURCES: tuple[str, ...] = DISCRETE_BUTTONS + SYNTHETIC_BUTTONS
ALL_BUTTON_SOURCE_SET: frozenset[str] = frozenset(ALL_BUTTON_SOURCES)

SOURCE_ALIASES: dict[str, str] = {
    "view": "back",
    "menu": "start",
    "steam": "guide",
    "qam": "quick",
}

# Matches Windows `canActivate`: discrete buttons, trigger pulls, and touch sensors
CAN_ACTIVATE_SOURCES: tuple[str, ...] = tuple(
    s for s in ALL_BUTTON_SOURCES
    if s in DISCRETE_BUTTON_SET or s in ("lt", "rt", "lt-soft", "rt-soft") or s.endswith("-touch")
)
CAN_ACTIVATE_SET: frozenset[str] = frozenset(CAN_ACTIVATE_SOURCES)

AXIS_SOURCES: tuple[str, ...] = (
    "left-stick", "right-stick",
    "left-trigger", "right-trigger",
    "left-pad", "right-pad",
    "gyro",
)
AXIS_SOURCE_SET: frozenset[str] = frozenset(AXIS_SOURCES)

AXIS_TARGETS: dict[str, dict[str, str]] = {
    "left-stick": {
        "left-stick": "Xbox left stick",
        "right-stick": "Xbox right stick",
        "d-pad": "D-pad",
        "mouse": "Mouse movement",
        "off": "Off",
    },
    "right-stick": {
        "right-stick": "Xbox right stick",
        "left-stick": "Xbox left stick",
        "d-pad": "D-pad",
        "mouse": "Mouse movement",
        "off": "Off",
    },
    "left-trigger": {
        "left-trigger": "Xbox LT",
        "right-trigger": "Xbox RT",
        "off": "Off",
    },
    "right-trigger": {
        "right-trigger": "Xbox RT",
        "left-trigger": "Xbox LT",
        "off": "Off",
    },
    "left-pad": {
        "left-stick": "Xbox left stick",
        "right-stick": "Xbox right stick",
        "mouse": "Mouse movement",
        "d-pad": "D-pad",
        "click-d-pad": "D-pad while clicked",
        "off": "Off",
    },
    "right-pad": {
        "left-stick": "Xbox left stick",
        "right-stick": "Xbox right stick",
        "mouse": "Mouse movement",
        "d-pad": "D-pad",
        "click-d-pad": "D-pad while clicked",
        "off": "Off",
    },
    "gyro": {
        "left-stick": "Xbox left stick",
        "right-stick": "Xbox right stick",
        "mouse": "Mouse movement",
        "off": "Off",
    },
}

AXIS_TARGET_LABELS: dict[str, str] = {
    "off": "Off",
    "left-stick": "Xbox left stick",
    "right-stick": "Xbox right stick",
    "left-trigger": "Xbox LT",
    "right-trigger": "Xbox RT",
    "d-pad": "D-pad",
    "click-d-pad": "D-pad while clicked",
    "mouse": "Mouse movement",
}

NAMES: dict[str, str] = {
    "back": "View",
    "start": "Menu",
    "guide": "Steam",
    "quick": "Quick",
    "lt": "L2 full pull",
    "rt": "R2 full pull",
    "lt-soft": "L2 soft pull",
    "rt-soft": "R2 soft pull",
    "ls": "Left stick click",
    "rs": "Right stick click",
    "ls-touch": "Left stick touch",
    "rs-touch": "Right stick touch",
    "lg-touch": "Left grip touch",
    "rg-touch": "Right grip touch",
    "ls-up": "Left stick up",
    "ls-down": "Left stick down",
    "ls-left": "Left stick left",
    "ls-right": "Left stick right",
    "rs-up": "Right stick up",
    "rs-down": "Right stick down",
    "rs-left": "Right stick left",
    "rs-right": "Right stick right",
    "lpad-click": "Left pad click",
    "rpad-click": "Right pad click",
    "lpad-touch": "Left pad touch",
    "rpad-touch": "Right pad touch",
    "lpad-up": "Left pad up",
    "lpad-down": "Left pad down",
    "lpad-left": "Left pad left",
    "lpad-right": "Left pad right",
    "rpad-up": "Right pad up",
    "rpad-down": "Right pad down",
    "rpad-left": "Right pad left",
    "rpad-right": "Right pad right",
    "lb": "L1",
    "rb": "R1",
    "left": "D-pad left",
    "right": "D-pad right",
    "up": "D-pad up",
    "down": "D-pad down",
    "mouse": "Mouse movement",
    "d-pad": "D-pad",
    "click-d-pad": "D-pad while clicked",
    "off": "Off",
}

SHORT_SOURCE_NAMES: dict[str, str] = {
    "back": "View",
    "start": "Menu",
    "guide": "Steam",
    "quick": "Quick",
    "lb": "L1",
    "rb": "R1",
    "lt": "L2",
    "rt": "R2",
    "lt-soft": "L2 soft",
    "rt-soft": "R2 soft",
    "ls": "LS",
    "rs": "RS",
    "ls-touch": "LS touch",
    "rs-touch": "RS touch",
    "lg-touch": "LG touch",
    "rg-touch": "RG touch",
    "lpad-click": "L-pad",
    "rpad-click": "R-pad",
    "lpad-touch": "L-pad touch",
    "rpad-touch": "R-pad touch",
    "up": "Up",
    "down": "Down",
    "left": "Left",
    "right": "Right",
}

# ---------------------------------------------------------------------------
# Outputs: Xbox, Mouse, Keyboard (Windows VK canonical IDs), and open-editor
# ---------------------------------------------------------------------------

OUTPUTS: list[str] = "a b x y lb rb lt rt ls rs back start guide up down left right none".split()

MOUSE_OUTPUTS: tuple[tuple[str, str, str], ...] = (
    ("mouse-left", "Mouse left button", "Left click"),
    ("mouse-right", "Mouse right button", "Right click"),
    ("mouse-middle", "Mouse middle button", "Middle click"),
    ("wheel-up", "Mouse wheel up", "Scroll up"),
    ("wheel-down", "Mouse wheel down", "Scroll down"),
    ("mouse-back", "Mouse back button", "Back"),
    ("mouse-forward", "Mouse forward button", "Forward"),
)
MOUSE_OUTPUT_LABELS: dict[str, str] = {k: full for k, full, _ in MOUSE_OUTPUTS}

def _build_keyboard_outputs() -> list[tuple[str, int, str]]:
    """Build keyboard actions in exact Windows standalone/controls.go order."""
    special: list[tuple[str, int]] = [
        ("Space", 0x20), ("Enter", 0x0D), ("Escape", 0x1B), ("Tab", 0x09), ("Backspace", 0x08),
        ("Left Shift", 0xA0), ("Right Shift", 0xA1), ("Left Ctrl", 0xA2), ("Right Ctrl", 0xA3),
        ("Left Alt", 0xA4), ("Right Alt", 0xA5), ("Up", 0x26), ("Down", 0x28), ("Left", 0x25),
        ("Right", 0x27), ("Insert", 0x2D), ("Delete", 0x2E), ("Home", 0x24), ("End", 0x23),
        ("Page Up", 0x21), ("Page Down", 0x22),
    ]
    for ch in range(ord("A"), ord("Z") + 1):
        special.append((chr(ch), ch))
    for ch in range(ord("0"), ord("9") + 1):
        special.append((chr(ch), ch))
    for fn in range(1, 25):
        special.append((f"F{fn}", 0x6F + fn))

    numpad_names = ("0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "*", "+", "Separator", "-", ".", "/")
    items: list[tuple[str, int, str]] = [
        (f"key-{96 + idx}", 96 + idx, f"Numpad {label}")
        for idx, label in enumerate(numpad_names)
    ]

    extra: list[tuple[str, int]] = [
        ("Caps Lock", 20), ("Pause", 19), ("Num Lock", 144), ("Scroll Lock", 145), ("Menu", 93),
        (";", 186), ("=", 187), (",", 188), ("-", 189), (".", 190), ("/", 191),
        ("Grave", 192), ("[", 219), ("\\", 220), ("]", 221), ("'", 222),
    ]
    for label, vk in special + extra:
        items.append((f"key-{vk}", vk, label))
    return items


KEYBOARD_OUTPUTS: tuple[tuple[str, int, str], ...] = tuple(_build_keyboard_outputs())
KEYBOARD_KEY_NAMES: dict[str, str] = {kid: kname for kid, _, kname in KEYBOARD_OUTPUTS}
KEYBOARD_VK_TO_ID: dict[int, str] = {vk: kid for kid, vk, _ in KEYBOARD_OUTPUTS}

OUTPUT_ALIASES: dict[str, str] = {
    "": "none",
    "off": "none",
    "unassigned": "none",
    "view": "back",
    "menu": "start",
}

ALL_VALID_OUTPUTS: frozenset[str] = (
    frozenset(OUTPUTS)
    | frozenset(MOUSE_OUTPUT_LABELS)
    | frozenset(KEYBOARD_KEY_NAMES)
    | {"open-editor"}
)

# ---------------------------------------------------------------------------
# Button modes & timing bounds (exact Windows + Core agent contract)
# ---------------------------------------------------------------------------

MIN_RAPID_RATE = 1
MAX_RAPID_RATE = 25
DEFAULT_RAPID_RATE = 10

MIN_DELAY_MS = 50
MAX_DELAY_MS = 3000
DEFAULT_DELAY_MS = 250

MIN_HOLD_MS = 0
MAX_HOLD_MS = 3000

MIN_DEADZONE = 0
MAX_DEADZONE = 95

MIN_SENSITIVITY = 1
MAX_SENSITIVITY = 300

MIN_THRESHOLD = 1
MAX_THRESHOLD = 100

BUTTON_MODES: dict[str, str] = {
    "held": "Normal press",
    "toggle": "Toggle on / off",
    "rapid": "Rapid (while held)",
    "rapid-toggle": "Rapid (toggle)",
    "tap": "Tap",
    "long": "Long press",
    "double": "Double press",
    "press": "On press",
    "release": "On release",
    "press-release": "On press and release",
}

MODE_ALIASES: dict[str, str] = {
    "hold": "held",
    "normal": "held",
    "rapid-held": "rapid",
    "turbo": "rapid",
}

RAPID_MODES: frozenset[str] = frozenset({"rapid", "rapid-toggle"})
TIMED_MODES: frozenset[str] = frozenset({"tap", "long", "double"})
EDGE_MODES: frozenset[str] = frozenset({"press", "release", "press-release"})

BUTTON_MODE_HELP: dict[str, str] = {
    "held": "Active while you hold the button.",
    "toggle": "Press once to hold. Press again to release.",
    "rapid": "Hold to repeat. Release to stop.",
    "rapid-toggle": "Press once to repeat. Press again to stop.",
    "tap": "Let go within the tap time. Longer holds do nothing.",
    "long": "The action starts after the hold time.",
    "double": "One press sends two. Set the time between them.",
    "press": "Activates once, even if you keep holding.",
    "release": "Activates when you let go.",
    "press-release": "Activates once on press and again on release.",
}

DELAY_LABELS: dict[str, str] = {
    "tap": "Maximum tap time",
    "long": "Hold time",
    "double": "Press interval",
}

SET_META_KEYS: frozenset[str] = frozenset({"trigger", "hold", "second", "toggle", "hold_ms", "hold-ms"})


def clamp(val: int, low: int, high: int) -> int:
    return max(low, min(high, val))


def parse_int(raw: object, fallback: int) -> int:
    try:
        return int(str(raw).strip())
    except (ValueError, TypeError):
        return fallback


def canonical_source(raw: str) -> str:
    lower = (raw or "").strip().lower()
    return SOURCE_ALIASES.get(lower, lower)


def canonical_output(raw: str) -> str:
    lower = (raw or "").strip().lower()
    lower = OUTPUT_ALIASES.get(lower, lower)
    return lower if lower in ALL_VALID_OUTPUTS else "none"


def canonical_mode(raw: str) -> str:
    lower = (raw or "").strip().lower()
    lower = MODE_ALIASES.get(lower, lower)
    return lower if lower in BUTTON_MODES else "held"


def action_family(action_id: str) -> str:
    act = canonical_output(action_id)
    if act == "open-editor":
        return "app"
    if act in KEYBOARD_KEY_NAMES:
        return "key"
    if act in MOUSE_OUTPUT_LABELS:
        return "mouse"
    return "xbox"


def name(key: str) -> str:
    canon = canonical_source(key)
    if canon in NAMES:
        return NAMES[canon]
    if len(canon) <= 2:
        return canon.upper()
    return (
        canon.replace("lpad-", "left-pad-")
        .replace("rpad-", "right-pad-")
        .replace("-", " ")
        .capitalize()
    )


def short_source_name(key: str) -> str:
    canon = canonical_source(key)
    return SHORT_SOURCE_NAMES.get(canon, name(canon))


def output(key: str) -> str:
    act = canonical_output(key)
    if act == "none":
        return "Unassigned"
    if act == "open-editor":
        return "Open PadRelay editor"
    if act in MOUSE_OUTPUT_LABELS:
        return MOUSE_OUTPUT_LABELS[act]
    if act in KEYBOARD_KEY_NAMES:
        return "Keyboard " + KEYBOARD_KEY_NAMES[act]
    return "Xbox " + (
        name(act) if act in ("up", "down", "left", "right")
        else act.upper() if len(act) <= 2
        else act.capitalize()
    )


@dataclass
class BindingSpec:
    output: str = "none"
    also: str = ""
    mode: str = "held"
    rate: int = DEFAULT_RAPID_RATE
    delay: int = DEFAULT_DELAY_MS

    def normalized(self) -> "BindingSpec":
        out = canonical_output(self.output)
        if out == "none":
            return BindingSpec()
        if out == "open-editor":
            return BindingSpec(output="open-editor")
        sec = canonical_output(self.also) if self.also else "none"
        if sec in ("none", "open-editor", out):
            sec = ""
        m = canonical_mode(self.mode)
        r = clamp(parse_int(self.rate, DEFAULT_RAPID_RATE), MIN_RAPID_RATE, MAX_RAPID_RATE)
        d = clamp(parse_int(self.delay, DEFAULT_DELAY_MS), MIN_DELAY_MS, MAX_DELAY_MS)
        if m not in RAPID_MODES:
            r = DEFAULT_RAPID_RATE
        if m not in TIMED_MODES:
            d = DEFAULT_DELAY_MS
        return BindingSpec(output=out, also=sec, mode=m, rate=r, delay=d)

    def to_conf(self) -> str:
        b = self.normalized()
        if b.output == "none":
            return "none"
        if b.output == "open-editor":
            return "open-editor"
        head = f"{b.output}+{b.also}" if b.also else b.output
        if b.mode == "held":
            return head
        if b.mode in RAPID_MODES:
            return f"{head},{b.mode},{b.rate}"
        if b.mode in TIMED_MODES:
            return f"{head},{b.mode},{b.delay}"
        return f"{head},{b.mode}"


def parse_binding(raw: object) -> BindingSpec:
    if not isinstance(raw, str):
        return BindingSpec()
    parts = [p.strip() for p in raw.split(",")]
    if not parts or not parts[0]:
        return BindingSpec()
    actions = [a.strip() for a in parts[0].split("+", 1)]
    primary = canonical_output(actions[0])
    also = canonical_output(actions[1]) if len(actions) > 1 and actions[1] else ""
    mode = canonical_mode(parts[1]) if len(parts) >= 2 and parts[1] else "held"
    rate = DEFAULT_RAPID_RATE
    delay = DEFAULT_DELAY_MS
    if len(parts) >= 3 and parts[2]:
        param = parse_int(parts[2], DEFAULT_RAPID_RATE if mode in RAPID_MODES else DEFAULT_DELAY_MS)
        if mode in RAPID_MODES:
            rate = clamp(param, MIN_RAPID_RATE, MAX_RAPID_RATE)
        elif mode in TIMED_MODES:
            delay = clamp(param, MIN_DELAY_MS, MAX_DELAY_MS)
    return BindingSpec(output=primary, also=also, mode=mode, rate=rate, delay=delay).normalized()


def format_binding(
    primary: str,
    mode: str = "held",
    rate: int | str = DEFAULT_RAPID_RATE,
    *,
    also: str = "",
    delay: int | str = DEFAULT_DELAY_MS,
) -> str:
    return BindingSpec(
        output=primary,
        also=also,
        mode=mode,
        rate=parse_int(rate, DEFAULT_RAPID_RATE),
        delay=parse_int(delay, DEFAULT_DELAY_MS),
    ).to_conf()


def describe_binding(raw: str, compact: bool = False) -> str:
    b = parse_binding(raw)
    if b.output == "none":
        return "Unassigned"
    if b.output == "open-editor":
        return "Open PadRelay editor"

    def _act_text(act: str) -> str:
        txt = output(act)
        if compact:
            txt = txt.replace("Keyboard ", "Key ")
        return txt

    text = _act_text(b.output)
    if b.also:
        text += " + " + _act_text(b.also)
    if b.mode == "double":
        text += " ×2" if compact else f" · Double ({b.delay} ms)"
        return text
    if b.mode in RAPID_MODES:
        text += f" · {b.rate}/s" if compact else f" · Rapid {b.rate}/s"
        if b.mode == "rapid-toggle":
            text += " · Toggle"
        return text
    if b.mode == "toggle":
        return text + " · Toggle"
    if b.mode == "tap":
        return text + (" · Tap" if compact else f" · Tap ({b.delay} ms)")
    if b.mode == "long":
        return text + (" · Long press" if compact else f" · Long press ({b.delay} ms)")
    if b.mode == "press":
        return text + " · On press"
    if b.mode == "release":
        return text + " · On release"
    if b.mode == "press-release":
        return text + (" · Both edges" if compact else " · On press & release")
    return text


def _short_pull_text(raw: str) -> str:
    b = parse_binding(raw)
    if b.output == "none":
        return "Off"
    txt = describe_binding(raw, compact=True)
    return txt.replace("Xbox ", "").replace("Key ", "")


def sends_matching_trigger(raw: str, axis_target: str) -> bool:
    expected = "lt" if axis_target == "left-trigger" else "rt" if axis_target == "right-trigger" else ""
    if not expected:
        return False
    b = parse_binding(raw)
    return b.output == expected or b.also == expected


def effective_soft_threshold(axis_cfg: dict[str, str]) -> int:
    full = clamp(parse_int(axis_cfg.get("threshold", 65), 65), MIN_THRESHOLD, MAX_THRESHOLD)
    raw_soft = parse_int(axis_cfg.get("soft_threshold", axis_cfg.get("soft", 0)), 0)
    if raw_soft > 0:
        return min(raw_soft, max(0, full - 1))
    return max(0, min(15, full - 1))


def _default_button_for(key: str) -> str:
    if key in (
        "a", "b", "x", "y", "lb", "rb", "ls", "rs",
        "back", "start", "guide", "up", "down", "left", "right",
    ):
        return key
    for prefix in ("lpad-", "rpad-", "ls-", "rs-"):
        if key.startswith(prefix):
            direction = key[len(prefix):]
            if direction in ("up", "down", "left", "right"):
                return direction
    return "none"


def _default_axis_for(key: str) -> dict[str, str]:
    defaults: dict[str, dict[str, str]] = {
        "left-stick": dict(target="left-stick", deadzone="10", sensitivity="100", curve="linear", invert_x="false", invert_y="false", threshold="60"),
        "right-stick": dict(target="right-stick", deadzone="10", sensitivity="100", curve="linear", invert_x="false", invert_y="false", threshold="60"),
        "left-trigger": dict(target="left-trigger", deadzone="5", sensitivity="100", curve="linear", invert_x="false", invert_y="false", threshold="65"),
        "right-trigger": dict(target="right-trigger", deadzone="5", sensitivity="100", curve="linear", invert_x="false", invert_y="false", threshold="65"),
        "left-pad": dict(target="off", deadzone="20", sensitivity="100", curve="linear", invert_x="false", invert_y="false", threshold="35"),
        "right-pad": dict(target="off", deadzone="20", sensitivity="100", curve="linear", invert_x="false", invert_y="false", threshold="35"),
        "gyro": dict(target="off", deadzone="0", sensitivity="100", curve="linear", invert_x="false", invert_y="false", threshold="60", activation="lt"),
    }
    return dict(defaults.get(key, dict(target="off", deadzone="10", sensitivity="100", curve="linear", invert_x="false", invert_y="false", threshold="60")))


def _dormant_direction(axis_getter, key: str) -> bool:
    if key in ("ls-up", "ls-down", "ls-left", "ls-right"):
        return axis_getter("left-stick").get("target") != "d-pad"
    if key in ("rs-up", "rs-down", "rs-left", "rs-right"):
        return axis_getter("right-stick").get("target") != "d-pad"
    if key in ("lpad-up", "lpad-down", "lpad-left", "lpad-right"):
        return axis_getter("left-pad").get("target") not in ("d-pad", "click-d-pad")
    if key in ("rpad-up", "rpad-down", "rpad-left", "rpad-right"):
        return axis_getter("right-pad").get("target") not in ("d-pad", "click-d-pad")
    return False


def _diagram_parent_for(key: str) -> str:
    if key in ("lt", "lt-soft"):
        return "left-trigger"
    if key in ("rt", "rt-soft"):
        return "right-trigger"
    if key in ("ls", "ls-touch", "ls-up", "ls-down", "ls-left", "ls-right"):
        return "left-stick"
    if key in ("rs", "rs-touch", "rs-up", "rs-down", "rs-left", "rs-right"):
        return "right-stick"
    if key.startswith("lpad-"):
        return "left-pad"
    if key.startswith("rpad-"):
        return "right-pad"
    return key


# ---------------------------------------------------------------------------
# File & INI helpers
# ---------------------------------------------------------------------------

def atomic(path, content):
    path = Path(path)
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=path.parent)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as stream:
            stream.write(content)
        os.replace(tmp, path)
    finally:
        Path(tmp).unlink(missing_ok=True)


def read(binary, path):
    path = Path(path)
    if path.exists() and (not path.is_file() or path.stat().st_size > 1024 * 1024):
        raise ValueError("Please select a local PadRelay profile under 1 MB.")
    result = subprocess.run([binary, "show", "--profile", path], capture_output=True,
                            text=True, encoding="utf-8", timeout=5)
    if result.returncode or "[general]" not in result.stdout:
        raise ValueError(result.stderr.strip()[:300] or "Could not read this profile.")
    return result.stdout[result.stdout.index("[general]"):]


def parse(text):
    cfg = configparser.ConfigParser(interpolation=None)
    cfg.read_string(text)
    return {key: dict(cfg[key]) for key in cfg.sections()}


def dump(data):
    cfg = configparser.ConfigParser(interpolation=None)
    cfg.read_dict(data)
    buffer = io.StringIO()
    cfg.write(buffer)
    return buffer.getvalue()


# ---------------------------------------------------------------------------
# Profile Draft model
# ---------------------------------------------------------------------------

class Draft:
    def __init__(self, text, defaults):
        self.data = parse(text)
        self.base = parse(defaults)
        self.data.setdefault("buttons", {})
        self.base.setdefault("buttons", {})
        self.saved = dump(self.data)
        self.history = [self.saved]
        self.index = 0
        self.layer = ""

    def record(self):
        text = dump(self.data)
        if text != self.history[self.index]:
            self.history = (self.history[:self.index + 1] + [text])[-40:]
            self.index = len(self.history) - 1

    def undo(self, delta):
        if 0 <= self.index + delta < len(self.history):
            self.index += delta
            self.data = parse(self.history[self.index])
            self.data.setdefault("buttons", {})
            if self.layer not in self.layers():
                self.layer = ""

    @property
    def dirty(self):
        return self.saved != self.history[self.index]

    def layers(self):
        return [k[4:] for k in self.data if k.startswith("set.") and ".axis." not in k]

    def all_button_sources(self) -> tuple[str, ...]:
        seen = list(ALL_BUTTON_SOURCES)
        for k in self.data.get("buttons", {}):
            c = canonical_source(k)
            if c not in ALL_BUTTON_SOURCE_SET and c not in seen:
                seen.append(c)
        return tuple(seen)

    def _is_axis(self, key: str) -> bool:
        axis = "axis." + key
        return key in AXIS_SOURCE_SET or axis in self.data or axis in self.base

    def section(self, key: str) -> str:
        axis = "axis." + key
        is_axis = self._is_axis(key)
        if self.layer:
            return "set." + self.layer + ("." + axis if is_axis else "")
        return axis if is_axis else "buttons"

    def _base_button(self, key: str, root: dict[str, dict[str, str]]) -> str:
        buttons = root.get("buttons", {})
        if key in buttons:
            return buttons[key]
        base_buttons = self.base.get("buttons", {})
        if key in base_buttons:
            return base_buttons[key]
        return _default_button_for(key)

    def _base_axis(self, key: str, root: dict[str, dict[str, str]]) -> dict[str, str]:
        axis = "axis." + key
        if axis in root:
            return dict(root[axis])
        if axis in self.base:
            return dict(self.base[axis])
        return _default_axis_for(key)

    def value(self, key: str):
        if self._is_axis(key):
            sec = self.section(key)
            if sec in self.data:
                merged = self._base_axis(key, self.data)
                merged.update(self.data[sec])
                return merged
            return self._base_axis(key, self.data)
        sec = self.section(key)
        if self.layer:
            return self.data.get(sec, {}).get(key, self._base_button(key, self.data))
        return self._base_button(key, self.data)

    def original(self, key: str):
        root = self.data if self.layer else self.base
        if self._is_axis(key):
            return self._base_axis(key, root)
        return self._base_button(key, root)

    def assign(self, key: str, value):
        section = self.section(key)
        if self._is_axis(key):
            if self.layer and value is None:
                self.data.pop(section, None)
            else:
                self.data[section] = dict(value if value is not None else self.original(key))
        elif self.layer and value is None:
            self.data.setdefault(section, {}).pop(key, None)
        elif value is None:
            orig = self.original(key)
            buttons = self.data.setdefault("buttons", {})
            if key in self.base.get("buttons", {}) or orig != "none":
                buttons[key] = orig
            else:
                buttons.pop(key, None)
        else:
            self.data.setdefault(section, {})[key] = value or self.original(key)

    def set_info(self, layer: str) -> dict[str, object]:
        entry = self.data.get("set." + layer, {})
        trig = canonical_source(entry.get("trigger", entry.get("hold", "")))
        raw_sec = entry.get("second", "").strip().lower()
        sec = "" if raw_sec in ("", "none", "off") else canonical_source(raw_sec)
        if sec == trig:
            sec = ""
        toggle = str(entry.get("toggle", "false")).strip().lower() in ("true", "1", "yes", "on")
        hold_ms = clamp(parse_int(entry.get("hold_ms", entry.get("hold-ms", 0)), 0), MIN_HOLD_MS, MAX_HOLD_MS)
        return {"trigger": trig, "second": sec, "toggle": toggle, "hold_ms": hold_ms}

    def consumed_switches(self) -> set[str]:
        """Sources reserved by immediate single-button set shortcuts (HoldMS == 0, no Second),
        excluding any superseded by an overlapping delayed two-button chord."""
        infos = [self.set_info(s) for s in self.layers()]
        consumed: set[str] = set()
        for info in infos:
            trig = str(info["trigger"])
            sec = str(info["second"])
            hold_ms = int(info["hold_ms"])
            if not trig or sec or hold_ms > 0:
                continue
            superseded = any(
                bool(other["second"])
                and int(other["hold_ms"]) > 0
                and trig in (other["trigger"], other["second"])
                for other in infos
            )
            if not superseded:
                consumed.add(trig)
        return consumed

    def return_keys(self) -> set[str]:
        """Active discrete physical buttons bound to open-editor across base and action sets."""
        consumed = self.consumed_switches()
        keys: set[str] = set()

        for raw_key, raw_val in self.data.get("buttons", {}).items():
            src = canonical_source(raw_key)
            if src in DISCRETE_BUTTON_SET and src not in consumed:
                if parse_binding(raw_val).output == "open-editor":
                    keys.add(src)

        for layer in self.layers():
            entry = self.data.get("set." + layer, {})
            for raw_key, raw_val in entry.items():
                if raw_key.strip().lower() in SET_META_KEYS:
                    continue
                src = canonical_source(raw_key)
                if src in DISCRETE_BUTTON_SET and src not in consumed:
                    if parse_binding(raw_val).output == "open-editor":
                        keys.add(src)

        return keys

    def labels(self):
        labels: dict[str, str] = {}
        changed: set[str] = set()
        consumed = self.consumed_switches()

        all_buttons = list(dict.fromkeys([
            *self.data.get("buttons", {}).keys(),
            *ALL_BUTTON_SOURCES,
        ]))
        all_axes = list(dict.fromkeys([
            *(k[5:] for k in self.data if k.startswith("axis.")),
            *AXIS_SOURCES,
        ]))

        for key in all_axes:
            val = self.value(key)
            labels[key] = AXIS_TARGET_LABELS.get(val.get("target", "off"), name(val.get("target", "off")))
            if val != self.original(key):
                changed.add(key)

        for key in all_buttons:
            val = self.value(key)
            labels[key] = describe_binding(val, compact=True)
            if key in consumed or _dormant_direction(self.value, key):
                continue
            if parse_binding(val).to_conf() != parse_binding(self.original(key)).to_conf():
                changed.add(key)
                parent = _diagram_parent_for(key)
                if parent != key:
                    changed.add(parent)

        # Dual-stage trigger callout summaries on left-trigger / right-trigger
        for side, axis_key in (("l", "left-trigger"), ("r", "right-trigger")):
            soft_key, full_key = side + "t-soft", side + "t"
            soft_val = "none" if soft_key in consumed else self.value(soft_key)
            full_val = "none" if full_key in consumed else self.value(full_key)
            has_soft = parse_binding(soft_val).output != "none"
            has_full = parse_binding(full_val).output != "none"
            if has_soft and has_full:
                labels[axis_key] = f"Soft {_short_pull_text(soft_val)} · Full {_short_pull_text(full_val)}"
            elif has_soft:
                axis_target = self.value(axis_key).get("target", "off")
                prefix = AXIS_TARGET_LABELS.get(axis_target, "Off")
                labels[axis_key] = (
                    f"{prefix} + Soft {_short_pull_text(soft_val)}"
                    if axis_target != "off"
                    else f"Soft {_short_pull_text(soft_val)}"
                )
            elif has_full:
                axis_target = self.value(axis_key).get("target", "off")
                if axis_target == "off":
                    labels[axis_key] = describe_binding(full_val, compact=True)
                else:
                    labels[axis_key] = f"{AXIS_TARGET_LABELS.get(axis_target, axis_target)} + {_short_pull_text(full_val)}"

        labeled_switch: set[str] = set()
        for layer in self.layers():
            info = self.set_info(layer)
            trig = str(info["trigger"])
            sec = str(info["second"])
            toggle = bool(info["toggle"])
            hold_ms = int(info["hold_ms"])
            if not trig:
                continue
            changed.add(trig)
            parent = _diagram_parent_for(trig)
            if parent != trig:
                changed.add(parent)
            if sec:
                changed.add(sec)
                sec_parent = _diagram_parent_for(sec)
                if sec_parent != sec:
                    changed.add(sec_parent)
                labels[trig] = f"+ {short_source_name(sec)} · {layer}"
                labeled_switch.add(trig)
                if sec not in labeled_switch:
                    labels[sec] = f"+ {short_source_name(trig)} · {layer}"
                    labeled_switch.add(sec)
            else:
                verb = ("Toggle " if toggle else "Hold for ") + layer
                if hold_ms > 0 and parse_binding(self.value(trig)).output != "none":
                    labels[trig] = f"{_short_pull_text(self.value(trig))} · {verb}"
                else:
                    labels[trig] = verb
                labeled_switch.add(trig)

        return labels, changed
